//! Groups of pinned items: the pure edits of a Dock's pinned list and of its persisted
//! order. A group is a virtual folder of the applications Module: it holds pinned items, shows in
//! the list under its own key, and never nests.
//!
//! Nothing here reads the disk nor the shell: the key of an item comes from the caller (`key_of`),
//! which resolves shortcuts and repaired paths.

use crate::config::PinnedApp;

/// Key of an item, as the Dock lists it; `None` for an item that resolves to nothing.
pub(crate) type KeyOf<'a> = &'a dyn Fn(&PinnedApp) -> Option<String>;

const KEY_PREFIX: &str = "group:";

/// Key of the group `id` in the list and in the persisted order. No application key starts so.
pub(crate) fn group_key(id: &str) -> String {
    format!("{KEY_PREFIX}{id}")
}

pub(crate) fn is_group_key(key: &str) -> bool {
    key.starts_with(KEY_PREFIX)
}

/// The pinned applications themselves: top-level ones and those inside groups.
pub(crate) fn leaves(pins: &[PinnedApp]) -> impl Iterator<Item = &PinnedApp> {
    pins.iter().flat_map(|pin| match pin {
        PinnedApp::Group { items, .. } => items.iter().collect::<Vec<_>>(),
        other => vec![other],
    })
}

pub(crate) fn leaves_mut(pins: &mut [PinnedApp]) -> impl Iterator<Item = &mut PinnedApp> {
    pins.iter_mut().flat_map(|pin| match pin {
        PinnedApp::Group { items, .. } => items.iter_mut().collect::<Vec<_>>(),
        other => vec![other],
    })
}

/// An identifier no group of `pins` uses yet.
fn next_id(pins: &[PinnedApp]) -> String {
    let highest = pins
        .iter()
        .filter_map(|pin| match pin {
            PinnedApp::Group { group, .. } => group.parse::<u64>().ok(),
            _ => None,
        })
        .max()
        .unwrap_or(0);
    (highest + 1).to_string()
}

/// Takes the pinned application `key` out of the list, top-level or inside a group. A group left
/// empty goes with it, and so does its key in `order`.
pub(crate) fn take(
    pins: &mut Vec<PinnedApp>,
    order: &mut Vec<String>,
    key: &str,
    key_of: KeyOf,
) -> Option<PinnedApp> {
    if let Some(index) = pins.iter().position(|pin| {
        !matches!(pin, PinnedApp::Group { .. }) && key_of(pin).as_deref() == Some(key)
    }) {
        return Some(pins.remove(index));
    }
    let mut taken = None;
    let mut emptied = None;
    for pin in pins.iter_mut() {
        let PinnedApp::Group { group, items, .. } = pin else {
            continue;
        };
        if let Some(index) = items
            .iter()
            .position(|item| key_of(item).as_deref() == Some(key))
        {
            taken = Some(items.remove(index));
            if items.is_empty() {
                emptied = Some(group_key(group));
            }
            break;
        }
    }
    if let Some(gone) = emptied {
        pins.retain(|pin| key_of(pin).as_deref() != Some(gone.as_str()));
        order.retain(|key| *key != gone);
    }
    dissolve_singles(pins, order, key_of);
    taken
}

/// Dissolves every group left with a single item: the item takes the place of the group in the
/// list, and its rank in `order`. A group is there to hold several items.
pub(crate) fn dissolve_singles(
    pins: &mut [PinnedApp],
    order: &mut Vec<String>,
    key_of: KeyOf,
) -> bool {
    let mut changed = false;
    for pin in pins.iter_mut() {
        let PinnedApp::Group { group, items, .. } = pin else {
            continue;
        };
        if items.len() != 1 {
            continue;
        }
        let gone = group_key(group);
        let item = items.remove(0);
        let key = key_of(&item);
        *pin = item;
        changed = true;
        match key.filter(|key| !order.contains(key)) {
            Some(key) => {
                for ranked in order.iter_mut().filter(|ranked| **ranked == gone) {
                    *ranked = key.clone();
                }
            }
            None => order.retain(|ranked| *ranked != gone),
        }
    }
    changed
}

/// Puts `item`, whose key is `key`, in a group with the entry `onto`: into that group when `onto`
/// is one, else into a new group that takes the place and the rank of the application `onto`,
/// which becomes its first item. `fresh` is the descriptor of `onto` when it is not pinned yet (a
/// running application).
pub(crate) fn join(
    pins: &mut Vec<PinnedApp>,
    order: &mut Vec<String>,
    item: PinnedApp,
    key: &str,
    onto: &str,
    fresh: Option<PinnedApp>,
    key_of: KeyOf,
) -> Result<String, String> {
    if matches!(item, PinnedApp::Group { .. }) {
        return Err("a group cannot join a group".into());
    }
    if key == onto {
        return Err("an application cannot be grouped with itself".into());
    }
    order.retain(|ranked| ranked != key);
    if is_group_key(onto) {
        let items = pins
            .iter_mut()
            .find_map(|pin| match pin {
                PinnedApp::Group { group, items, .. } if group_key(group) == onto => Some(items),
                _ => None,
            })
            .ok_or_else(|| format!("unknown group: {onto}"))?;
        items.push(item);
        return Ok(onto.to_owned());
    }
    let id = next_id(pins);
    let group = group_key(&id);
    let place = pins
        .iter()
        .position(|pin| key_of(pin).as_deref() == Some(onto));
    let first = match place {
        Some(index) => pins.remove(index),
        None => fresh.ok_or_else(|| format!("unknown application: {onto}"))?,
    };
    let created = PinnedApp::Group {
        group: id,
        label: None,
        items: vec![first, item],
    };
    pins.insert(place.unwrap_or(pins.len()), created);
    // The group takes the rank of the application it formed around.
    match order.iter_mut().find(|ranked| *ranked == onto) {
        Some(ranked) => *ranked = group.clone(),
        None => order.push(group.clone()),
    }
    Ok(group)
}

/// Moves the pinned application `key` out of its group, right after it in the list and in the
/// order.
pub(crate) fn leave(
    pins: &mut Vec<PinnedApp>,
    order: &mut Vec<String>,
    key: &str,
    key_of: KeyOf,
) -> Result<(), String> {
    let (index, group, held) = pins
        .iter()
        .enumerate()
        .find_map(|(index, pin)| match pin {
            PinnedApp::Group { group, items, .. }
                if items
                    .iter()
                    .any(|item| key_of(item).as_deref() == Some(key)) =>
            {
                Some((index, group_key(group), items.len()))
            }
            _ => None,
        })
        .ok_or_else(|| format!("not in a group: {key}"))?;
    let rank = order.iter().position(|ranked| *ranked == group);
    let item = take(pins, order, key, key_of).ok_or("item vanished")?;
    // Something still stands where the group was (the group, or its last item once dissolved): the
    // item lands right after it. An emptied group left the list: the item takes its place.
    let survives = held > 1;
    pins.insert(index + usize::from(survives), item);
    order.retain(|ranked| ranked != key);
    match rank {
        Some(rank) => order.insert(
            (rank + usize::from(survives)).min(order.len()),
            key.to_owned(),
        ),
        None => order.push(key.to_owned()),
    }
    Ok(())
}

/// Where an application that leaves its group lands among the entries of the list, by the key of a
/// neighbour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place<'a> {
    Before(&'a str),
    After(&'a str),
}

impl Place<'_> {
    fn anchor(&self) -> &str {
        match self {
            Self::Before(key) | Self::After(key) => key,
        }
    }
}

/// [`leave`], but the application lands next to the entry `place` names instead of right after the
/// group: what dropping it from the Flyout between two icons of the Dock asks for.
///
/// The order is the one the Dock shows: the persisted ranks first, then the pins it does not rank
/// yet. The pins are ranked here, in that order, so that a neighbour that was never reordered can
/// be named. A neighbour that is not a pinned entry (a running application that is not pinned), is
/// the application itself or is unknown leaves it right after the group, as [`leave`] does.
pub(crate) fn leave_at(
    pins: &mut Vec<PinnedApp>,
    order: &mut Vec<String>,
    key: &str,
    place: Place,
    key_of: KeyOf,
) -> Result<(), String> {
    // A stale rank of the application would shift the others once it leaves.
    order.retain(|ranked| ranked != key);
    for pin in pins.iter() {
        if let Some(pinned) = key_of(pin).filter(|pinned| !order.contains(pinned)) {
            order.push(pinned);
        }
    }
    // When the group is left with one item it is dissolved, and that item stands where it was.
    let anchor = place.anchor();
    let survivor = pins.iter().find_map(|pin| match pin {
        PinnedApp::Group { group, items, .. }
            if group_key(group) == anchor
                && items.len() == 2
                && items
                    .iter()
                    .any(|item| key_of(item).as_deref() == Some(key)) =>
        {
            items
                .iter()
                .find(|item| key_of(item).as_deref() != Some(key))
                .and_then(key_of)
        }
        _ => None,
    });
    leave(pins, order, key, key_of)?;
    let named = order.iter().any(|ranked| ranked == anchor);
    let anchor = if named {
        Some(anchor.to_owned())
    } else {
        survivor
    };
    let Some(anchor) = anchor.filter(|anchor| anchor != key && order.contains(anchor)) else {
        return Ok(());
    };
    order.retain(|ranked| ranked != key);
    let at = order
        .iter()
        .position(|ranked| *ranked == anchor)
        .unwrap_or(order.len());
    let at = match place {
        Place::Before(_) => at,
        Place::After(_) => at + 1,
    };
    order.insert(at.min(order.len()), key.to_owned());
    Ok(())
}

/// Reorders the items of the group `group` to follow `order`; an item `order` omits keeps its
/// relative place after the listed ones.
pub(crate) fn reorder(
    pins: &mut [PinnedApp],
    group: &str,
    order: &[String],
    key_of: KeyOf,
) -> Result<(), String> {
    let items = pins
        .iter_mut()
        .find_map(|pin| match pin {
            PinnedApp::Group {
                group: id, items, ..
            } if group_key(id) == group => Some(items),
            _ => None,
        })
        .ok_or_else(|| format!("unknown group: {group}"))?;
    items.sort_by_key(|item| {
        key_of(item)
            .and_then(|key| order.iter().position(|ranked| *ranked == key))
            .unwrap_or(usize::MAX)
    });
    Ok(())
}

/// Gives the group `group` the label `label`; an empty label (after trimming) goes back to the
/// default one.
pub(crate) fn rename(pins: &mut [PinnedApp], group: &str, label: &str) -> Result<(), String> {
    let slot = pins
        .iter_mut()
        .find_map(|pin| match pin {
            PinnedApp::Group {
                group: id, label, ..
            } if group_key(id) == group => Some(label),
            _ => None,
        })
        .ok_or_else(|| format!("unknown group: {group}"))?;
    let label = label.trim();
    *slot = (!label.is_empty()).then(|| label.to_owned());
    Ok(())
}

/// The persisted `order` once the pinned items `pinned` (the keys of the top-level list) follow
/// `wanted`.
///
/// `order` also ranks keys the caller does not edit, such as running applications that are not
/// pinned: they keep their rank, and the pinned items take, in their new order, the ranks the
/// pinned ones held. A pinned item `order` did not rank yet is appended; one `wanted` omits keeps
/// its place among the others, and a key of `wanted` that is not pinned is ignored.
pub(crate) fn reorder_top(order: &[String], pinned: &[String], wanted: &[String]) -> Vec<String> {
    // The pinned items as a Dock lists them: the ranked ones in rank, then the others.
    let mut listed: Vec<&String> = pinned.iter().collect();
    listed.sort_by_key(|key| {
        order
            .iter()
            .position(|ranked| ranked == *key)
            .unwrap_or(usize::MAX)
    });
    let mut seen = std::collections::HashSet::new();
    let mut next: Vec<&String> = wanted
        .iter()
        .filter(|key| listed.contains(key) && seen.insert(*key))
        .collect();
    next.extend(listed.iter().copied().filter(|key| seen.insert(*key)));
    let mut next = next.into_iter();
    let mut kept = std::collections::HashSet::new();
    let mut ranked: Vec<String> = order
        .iter()
        .filter(|key| kept.insert(*key))
        .filter_map(|key| {
            if pinned.contains(key) {
                next.next().cloned()
            } else {
                Some(key.clone())
            }
        })
        .collect();
    ranked.extend(next.cloned());
    ranked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str) -> PinnedApp {
        PinnedApp::Path(format!("C:\\{name}.exe"))
    }

    /// Test keys: the file stem of a path, the group key of a group.
    fn key_of(pin: &PinnedApp) -> Option<String> {
        match pin {
            PinnedApp::Path(path) => Some(
                path.trim_start_matches("C:\\")
                    .trim_end_matches(".exe")
                    .to_owned(),
            ),
            PinnedApp::Group { group, .. } => Some(group_key(group)),
            PinnedApp::Detailed { .. } => None,
        }
    }

    fn shape(pins: &[PinnedApp]) -> Vec<String> {
        pins.iter()
            .map(|pin| match pin {
                PinnedApp::Group { group, items, .. } => format!(
                    "{}[{}]",
                    group_key(group),
                    items
                        .iter()
                        .filter_map(key_of)
                        .collect::<Vec<_>>()
                        .join(" ")
                ),
                other => key_of(other).unwrap_or_default(),
            })
            .collect()
    }

    fn order(keys: &[&str]) -> Vec<String> {
        keys.iter().map(|key| (*key).to_owned()).collect()
    }

    #[test]
    fn dropping_an_application_on_another_forms_a_group_at_its_rank() {
        let mut pins = vec![app("a"), app("b"), app("c")];
        let mut ranks = order(&["c", "b", "a"]);
        let dragged = take(&mut pins, &mut ranks, "c", &key_of).unwrap();
        let group = join(&mut pins, &mut ranks, dragged, "c", "b", None, &key_of).unwrap();
        assert_eq!(group, "group:1");
        assert_eq!(shape(&pins), ["a", "group:1[b c]"]);
        assert_eq!(ranks, ["group:1", "a"]);
        // A third application joins the existing group; a second group gets the next id.
        let dragged = take(&mut pins, &mut ranks, "a", &key_of).unwrap();
        join(
            &mut pins, &mut ranks, dragged, "a", "group:1", None, &key_of,
        )
        .unwrap();
        assert_eq!(shape(&pins), ["group:1[b c a]"]);
        assert_eq!(ranks, ["group:1"]);
        pins.push(app("d"));
        let fresh = join(&mut pins, &mut ranks, app("e"), "e", "d", None, &key_of).unwrap();
        assert_eq!(fresh, "group:2");
        assert_eq!(leaves(&pins).count(), 5);
    }

    #[test]
    fn a_running_application_that_is_not_pinned_can_seed_or_join_a_group() {
        let mut pins = vec![app("a")];
        let mut ranks = order(&["run", "a"]);
        // « run » is listed but not pinned: its descriptor comes with the request.
        join(
            &mut pins,
            &mut ranks,
            app("a2"),
            "a2",
            "run",
            Some(app("run")),
            &key_of,
        )
        .unwrap();
        assert_eq!(shape(&pins), ["a", "group:1[run a2]"]);
        assert_eq!(ranks, ["group:1", "a"]);
        assert!(
            join(
                &mut pins,
                &mut ranks,
                app("x"),
                "x",
                "nowhere",
                None,
                &key_of
            )
            .is_err(),
            "an unknown target without a descriptor is refused"
        );
    }

    #[test]
    fn groups_never_nest_and_nothing_groups_with_itself() {
        let mut pins = vec![app("a"), app("b")];
        let mut ranks = Vec::new();
        let dragged = take(&mut pins, &mut ranks, "b", &key_of).unwrap();
        join(&mut pins, &mut ranks, dragged, "b", "a", None, &key_of).unwrap();
        let group = pins[0].clone();
        assert!(
            join(
                &mut pins, &mut ranks, group, "group:1", "group:1", None, &key_of
            )
            .is_err()
        );
        assert!(join(&mut pins, &mut ranks, app("z"), "z", "z", None, &key_of).is_err());
        assert!(
            join(
                &mut pins,
                &mut ranks,
                app("z"),
                "z",
                "group:9",
                None,
                &key_of
            )
            .is_err()
        );
    }

    #[test]
    fn leaving_a_group_lands_right_after_it_and_an_emptied_group_disappears() {
        let mut pins = vec![app("a"), app("b"), app("c"), app("d")];
        let mut ranks = order(&["a", "b", "c", "d"]);
        for dragged in ["c", "d"] {
            let item = take(&mut pins, &mut ranks, dragged, &key_of).unwrap();
            let onto = if dragged == "c" { "b" } else { "group:1" };
            join(&mut pins, &mut ranks, item, dragged, onto, None, &key_of).unwrap();
        }
        assert_eq!(shape(&pins), ["a", "group:1[b c d]"]);
        leave(&mut pins, &mut ranks, "c", &key_of).unwrap();
        assert_eq!(shape(&pins), ["a", "group:1[b d]", "c"]);
        assert_eq!(ranks, ["a", "group:1", "c"]);
        // Leaving a group of two dissolves it: the last item takes its place and its rank, the one
        // that left lands right after it.
        leave(&mut pins, &mut ranks, "d", &key_of).unwrap();
        assert_eq!(shape(&pins), ["a", "b", "d", "c"]);
        assert_eq!(ranks, ["a", "b", "d", "c"]);
        assert!(leave(&mut pins, &mut ranks, "a", &key_of).is_err());
    }

    fn grouped(id: &str, names: &[&str]) -> PinnedApp {
        PinnedApp::Group {
            group: id.into(),
            label: Some("Work".into()),
            items: names.iter().map(|name| app(name)).collect(),
        }
    }

    #[test]
    fn a_group_left_with_one_item_is_dissolved_whatever_took_the_other() {
        // Unpinned.
        let mut pins = vec![app("a"), grouped("1", &["b", "c"])];
        let mut ranks = order(&["group:1", "a"]);
        assert!(take(&mut pins, &mut ranks, "c", &key_of).is_some());
        assert_eq!(shape(&pins), ["a", "b"]);
        assert_eq!(ranks, ["b", "a"], "the item takes the rank of the group");
        // Moved to another group.
        let mut pins = vec![grouped("1", &["b", "c"]), grouped("2", &["d", "e"])];
        let mut ranks = order(&["group:1", "group:2"]);
        let item = take(&mut pins, &mut ranks, "c", &key_of).unwrap();
        join(&mut pins, &mut ranks, item, "c", "group:2", None, &key_of).unwrap();
        assert_eq!(shape(&pins), ["b", "group:2[d e c]"]);
        assert_eq!(ranks, ["b", "group:2"]);
        // A group of three keeps standing with two.
        let mut pins = vec![grouped("1", &["b", "c", "d"])];
        let mut ranks = order(&["group:1"]);
        take(&mut pins, &mut ranks, "d", &key_of).unwrap();
        assert_eq!(shape(&pins), ["group:1[b c]"]);
    }

    #[test]
    fn dissolving_keeps_the_rank_once_and_leaves_larger_groups_alone() {
        let mut pins = vec![grouped("1", &["b"]), grouped("2", &["c", "d"])];
        // `b` is already ranked: the group key just goes.
        let mut ranks = order(&["b", "group:1", "group:2"]);
        assert!(dissolve_singles(&mut pins, &mut ranks, &key_of));
        assert_eq!(shape(&pins), ["b", "group:2[c d]"]);
        assert_eq!(ranks, ["b", "group:2"]);
        assert!(!dissolve_singles(&mut pins, &mut ranks, &key_of));
    }

    #[test]
    fn the_items_of_a_group_follow_the_order_given() {
        let mut pins = vec![PinnedApp::Group {
            group: "1".into(),
            label: None,
            items: vec![app("a"), app("b"), app("c")],
        }];
        reorder(&mut pins, "group:1", &order(&["c", "a"]), &key_of).unwrap();
        assert_eq!(shape(&pins), ["group:1[c a b]"]);
        assert!(reorder(&mut pins, "group:2", &[], &key_of).is_err());
    }

    #[test]
    fn a_group_is_renamed_and_an_empty_label_restores_the_default() {
        let mut pins = vec![PinnedApp::Group {
            group: "1".into(),
            label: None,
            items: vec![app("a")],
        }];
        let label = |pins: &[PinnedApp]| match &pins[0] {
            PinnedApp::Group { label, .. } => label.clone(),
            _ => unreachable!(),
        };
        rename(&mut pins, "group:1", "  Work  ").unwrap();
        assert_eq!(label(&pins), Some("Work".to_owned()));
        rename(&mut pins, "group:1", "   ").unwrap();
        assert_eq!(label(&pins), None);
        assert!(rename(&mut pins, "group:2", "x").is_err());
    }

    fn keys(keys: &[&str]) -> Vec<String> {
        order(keys)
    }

    #[test]
    fn reordering_pinned_items_keeps_the_rank_of_the_keys_it_does_not_see() {
        // `run` and `other` are running applications that are not pinned.
        let ranks = keys(&["a", "run", "b", "other", "c"]);
        let pinned = keys(&["a", "b", "c"]);
        assert_eq!(
            reorder_top(&ranks, &pinned, &keys(&["c", "a", "b"])),
            keys(&["c", "run", "a", "other", "b"])
        );
        // The same order changes nothing.
        assert_eq!(reorder_top(&ranks, &pinned, &pinned), ranks);
    }

    #[test]
    fn reordering_handles_unranked_omitted_unknown_and_repeated_keys() {
        let ranks = keys(&["run", "a", "b"]);
        // `c` is pinned but unranked: it is listed last and ranked at the end.
        let pinned = keys(&["a", "b", "c"]);
        assert_eq!(
            reorder_top(&ranks, &pinned, &keys(&["c", "a", "b"])),
            keys(&["run", "c", "a", "b"])
        );
        // `b` is omitted and follows the listed ones; `zzz` is not pinned; `a` is named twice.
        assert_eq!(
            reorder_top(&ranks, &pinned, &keys(&["b", "zzz", "a", "a"])),
            keys(&["run", "b", "a", "c"])
        );
        // Nothing ranked yet: the pinned items take the order wanted.
        assert_eq!(
            reorder_top(&[], &pinned, &keys(&["c", "b", "a"])),
            keys(&["c", "b", "a"])
        );
        assert!(reorder_top(&[], &[], &keys(&["a"])).is_empty());
    }

    #[test]
    fn leaving_next_to_a_neighbour_lands_before_or_after_it() {
        let setup = || {
            (
                vec![app("a"), grouped("1", &["b", "c", "d"]), app("e"), app("f")],
                order(&["a", "group:1", "e", "f"]),
            )
        };
        let left = |place: Place| {
            let (mut pins, mut ranks) = setup();
            leave_at(&mut pins, &mut ranks, "c", place, &key_of).unwrap();
            (shape(&pins), ranks)
        };
        // Between two entries, before the first, after the last.
        assert_eq!(left(Place::Before("e")).1, ["a", "group:1", "c", "e", "f"]);
        assert_eq!(left(Place::After("e")).1, ["a", "group:1", "e", "c", "f"]);
        assert_eq!(left(Place::Before("a")).1, ["c", "a", "group:1", "e", "f"]);
        assert_eq!(left(Place::After("f")).1, ["a", "group:1", "e", "f", "c"]);
        // Before the group it left: it stands in front of it.
        assert_eq!(
            left(Place::Before("group:1")).1,
            ["a", "c", "group:1", "e", "f"]
        );
        // The pins follow the same edit as for a plain `leave`.
        assert_eq!(
            left(Place::After("f")).0,
            ["a", "group:1[b d]", "c", "e", "f"]
        );
    }

    #[test]
    fn a_neighbour_never_reordered_can_be_named_and_an_unknown_one_changes_nothing() {
        // `e` and `f` are pinned but not ranked: they are listed after the ranked ones.
        let setup = || {
            (
                vec![app("a"), grouped("1", &["b", "c"]), app("e"), app("f")],
                order(&["group:1", "a"]),
            )
        };
        let (mut pins, mut ranks) = setup();
        leave_at(&mut pins, &mut ranks, "c", Place::Before("f"), &key_of).unwrap();
        assert_eq!(ranks, ["b", "a", "e", "c", "f"]);
        // Not a pinned entry (a running application), the application itself, or unknown: right
        // after the group, as a plain `leave`.
        for place in [
            Place::Before("running"),
            Place::After("c"),
            Place::After("nowhere"),
        ] {
            let (mut pins, mut ranks) = setup();
            let (mut plain_pins, mut plain_ranks) = setup();
            leave_at(&mut pins, &mut ranks, "c", place, &key_of).unwrap();
            leave(&mut plain_pins, &mut plain_ranks, "c", &key_of).unwrap();
            assert_eq!(shape(&pins), shape(&plain_pins), "{place:?}");
            assert_eq!(&ranks[..2], &plain_ranks[..2], "{place:?}");
            assert_eq!(ranks.iter().filter(|key| *key == "c").count(), 1);
        }
    }

    #[test]
    fn leaving_a_group_of_two_next_to_the_item_it_leaves_behind() {
        // The group dissolves: `b`, the other item, takes its rank and stays a valid neighbour.
        let mut pins = vec![grouped("1", &["b", "c"]), app("e")];
        let mut ranks = order(&["group:1", "e"]);
        leave_at(
            &mut pins,
            &mut ranks,
            "c",
            Place::Before("group:1"),
            &key_of,
        )
        .unwrap();
        assert_eq!(shape(&pins), ["b", "c", "e"]);
        assert_eq!(ranks, ["c", "b", "e"]);
        let mut pins = vec![grouped("1", &["b", "c"]), app("e")];
        let mut ranks = order(&["group:1", "e"]);
        leave_at(&mut pins, &mut ranks, "c", Place::After("e"), &key_of).unwrap();
        assert_eq!(ranks, ["b", "e", "c"]);
        // Not in a group: refused, like `leave`.
        assert!(leave_at(&mut pins, &mut ranks, "e", Place::After("b"), &key_of).is_err());
    }

    #[test]
    fn a_stale_rank_of_the_application_does_not_shift_its_landing() {
        let mut pins = vec![app("a"), grouped("1", &["b", "c", "d"]), app("e")];
        // `c` is grouped but still ranked, in front of the group.
        let mut ranks = order(&["c", "a", "group:1", "e"]);
        leave_at(&mut pins, &mut ranks, "c", Place::After("e"), &key_of).unwrap();
        assert_eq!(ranks, ["a", "group:1", "e", "c"]);
    }

    #[test]
    fn leaves_walk_grouped_and_ungrouped_applications_alike() {
        let mut pins = vec![
            app("a"),
            PinnedApp::Group {
                group: "1".into(),
                label: Some("Work".into()),
                items: vec![app("b"), app("c")],
            },
        ];
        assert_eq!(
            leaves(&pins).filter_map(key_of).collect::<Vec<_>>(),
            ["a", "b", "c"]
        );
        for leaf in leaves_mut(&mut pins) {
            *leaf = app("z");
        }
        assert_eq!(shape(&pins), ["z", "group:1[z z]"]);
        assert!(is_group_key("group:1") && !is_group_key("c:\\tools\\group.exe"));
    }
}
