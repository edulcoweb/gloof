//! Updates to the Themes and layers gloof ships.
//!
//! An update never changes anything by itself. For each shipped document the library keeps the
//! document the user **accepted last** (the *reference*, one file per document under `shipped/`
//! beside the library). A shipped document that differs from its reference is an update waiting for
//! an answer: `Accept` applies what it changes and moves the reference, `Keep mine` moves the
//! reference alone.
//!
//! What an update changes is worked out key by key from three documents: the reference, the
//! document gloof ships now, and the user's own. [`compare`] is that comparison, a pure function.
//!
//! | The key…                                              | Goes to                      |
//! | ----------------------------------------------------- | ---------------------------- |
//! | gloof did not touch                                   | nowhere                      |
//! | gloof touched, the user did not                       | `changes`                    |
//! | gloof touched, the user changed it to something else  | `kept` (yours, and proposed) |
//! | gloof touched, the user already has what it proposes  | nowhere                      |
//!
//! A key is *touched* by gloof when the reference and the shipped document disagree about it
//! (added, retired or given another value), and by the user when the user's document disagrees with
//! the reference. A key the user changed that gloof left alone is neither: it is theirs.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

/// A key the update changes, and the user did not touch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Change {
    pub key: String,
    /// The value before (`None`: the key was not set).
    pub before: Option<String>,
    /// The value after (`None`: gloof no longer sets the key).
    pub after: Option<String>,
}

/// A key the user changed and gloof touched too: the update leaves the user's value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Kept {
    pub key: String,
    /// The user's value (`None`: the user removed the key).
    pub yours: Option<String>,
    /// The value gloof proposes (`None`: gloof no longer sets the key).
    pub proposed: Option<String>,
}

/// A key the user changed and gloof did not touch: it stays the user's, whatever the update does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Mine {
    pub key: String,
    /// The user's value (`None`: the user removed the key).
    pub value: Option<String>,
}

/// What an update does to one document.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct UpdateDiff {
    pub changes: Vec<Change>,
    pub kept: Vec<Kept>,
    /// The user's own keys the update does not touch. They are information for the page that
    /// answers the update, not part of it: they never make a version an update
    /// ([`UpdateDiff::is_empty`] ignores them).
    pub mine: Vec<Mine>,
}

impl UpdateDiff {
    /// The update changes nothing and has nothing to keep. `mine` does not count: a version that
    /// touches none of the keys the user cares about is no update.
    pub(crate) fn is_empty(&self) -> bool {
        self.changes.is_empty() && self.kept.is_empty()
    }

    /// The user's document once `Accept` has applied the changes: `Changes` set or remove their key,
    /// everything else (`Yours, kept` included) stays.
    pub(crate) fn applied_to(&self, user: &BTreeMap<String, String>) -> BTreeMap<String, String> {
        let mut values = user.clone();
        for change in &self.changes {
            match &change.after {
                Some(after) => {
                    values.insert(change.key.clone(), after.clone());
                }
                None => {
                    values.remove(&change.key);
                }
            }
        }
        values
    }
}

/// The three-way comparison of an update: `reference` is the document accepted last, `shipped` the
/// one gloof ships now and `user` the one the user has. Keys come out sorted, in each list.
pub(crate) fn compare(
    reference: &BTreeMap<String, String>,
    shipped: &BTreeMap<String, String>,
    user: &BTreeMap<String, String>,
) -> UpdateDiff {
    let keys: BTreeSet<&String> = reference
        .keys()
        .chain(shipped.keys())
        .chain(user.keys())
        .collect();
    let mut diff = UpdateDiff::default();
    for key in keys {
        let before = reference.get(key);
        let after = shipped.get(key);
        let yours = user.get(key);
        if before == after {
            // gloof did not touch it; if the user did, the key is theirs.
            if yours != before {
                diff.mine.push(Mine {
                    key: key.clone(),
                    value: yours.cloned(),
                });
            }
            continue;
        }
        if yours == after {
            // The user already has what gloof now ships: nothing to apply, nothing to keep.
            continue;
        }
        if yours == before {
            diff.changes.push(Change {
                key: key.clone(),
                before: before.cloned(),
                after: after.cloned(),
            });
        } else {
            diff.kept.push(Kept {
                key: key.clone(),
                yours: yours.cloned(),
                proposed: after.cloned(),
            });
        }
    }
    diff
}

/// An update waiting for an answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ThemeUpdate {
    /// The version of the reference (the one the user accepted last).
    pub from: String,
    /// The version gloof ships now.
    pub to: String,
    pub diff: UpdateDiff,
}

impl ThemeUpdate {
    /// The update as the snapshot of the library carries it.
    pub(crate) fn to_json(&self) -> Value {
        let text = |value: &Option<String>| value.as_ref().map_or(Value::Null, |text| json!(text));
        json!({
            "from": self.from,
            "to": self.to,
            "changes": self.diff.changes.iter().map(|change| json!({
                "key": change.key,
                "before": text(&change.before),
                "after": text(&change.after),
            })).collect::<Vec<_>>(),
            "kept": self.diff.kept.iter().map(|kept| json!({
                "key": kept.key,
                "yours": text(&kept.yours),
                "proposed": text(&kept.proposed),
            })).collect::<Vec<_>>(),
            "mine": self.diff.mine.iter().map(|mine| json!({
                "key": mine.key,
                "value": text(&mine.value),
            })).collect::<Vec<_>>(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    }

    fn change(key: &str, before: Option<&str>, after: Option<&str>) -> Change {
        Change {
            key: key.to_owned(),
            before: before.map(str::to_owned),
            after: after.map(str::to_owned),
        }
    }

    fn kept(key: &str, yours: Option<&str>, proposed: Option<&str>) -> Kept {
        Kept {
            key: key.to_owned(),
            yours: yours.map(str::to_owned),
            proposed: proposed.map(str::to_owned),
        }
    }

    fn mine(key: &str, value: Option<&str>) -> Mine {
        Mine {
            key: key.to_owned(),
            value: value.map(str::to_owned),
        }
    }

    #[test]
    fn nothing_changed_is_no_update() {
        let reference = doc(&[("a", "1"), ("b", "2")]);
        let diff = compare(&reference, &reference, &reference);
        assert!(diff.is_empty());
        let edited = doc(&[("a", "9"), ("b", "2")]);
        assert!(
            compare(&reference, &reference, &edited).is_empty(),
            "the user's own changes are not an update"
        );
    }

    #[test]
    fn a_document_the_user_did_not_modify_takes_every_change() {
        let reference = doc(&[("a", "1"), ("b", "2")]);
        let shipped = doc(&[("a", "1"), ("b", "3"), ("c", "4")]);
        let diff = compare(&reference, &shipped, &reference);
        assert_eq!(
            diff.changes,
            vec![
                change("b", Some("2"), Some("3")),
                change("c", None, Some("4")),
            ]
        );
        assert!(diff.kept.is_empty());
        assert_eq!(diff.applied_to(&reference), shipped);
    }

    #[test]
    fn a_key_gloof_retires_is_a_change_when_the_user_did_not_touch_it() {
        let reference = doc(&[("a", "1"), ("b", "2")]);
        let shipped = doc(&[("a", "1")]);
        let diff = compare(&reference, &shipped, &reference);
        assert_eq!(diff.changes, vec![change("b", Some("2"), None)]);
        assert_eq!(diff.applied_to(&reference), shipped);
    }

    #[test]
    fn a_key_the_user_changed_and_gloof_touched_is_kept() {
        let reference = doc(&[("a", "1"), ("b", "2")]);
        let shipped = doc(&[("a", "5"), ("b", "2")]);
        let user = doc(&[("a", "7"), ("b", "2")]);
        let diff = compare(&reference, &shipped, &user);
        assert!(diff.changes.is_empty());
        assert_eq!(diff.kept, vec![kept("a", Some("7"), Some("5"))]);
        assert_eq!(diff.applied_to(&user), user, "Accept leaves what is kept");
    }

    #[test]
    fn a_key_the_user_changed_and_gloof_left_alone_is_not_mentioned() {
        let reference = doc(&[("a", "1"), ("b", "2")]);
        let shipped = doc(&[("a", "1"), ("b", "3")]);
        let user = doc(&[("a", "7"), ("b", "2")]);
        let diff = compare(&reference, &shipped, &user);
        assert_eq!(diff.changes, vec![change("b", Some("2"), Some("3"))]);
        assert!(
            diff.kept.is_empty(),
            "`a` is the user's, gloof did not touch it"
        );
        assert_eq!(diff.applied_to(&user), doc(&[("a", "7"), ("b", "3")]));
    }

    #[test]
    fn a_key_added_by_gloof_that_the_user_also_set_is_kept() {
        let reference = doc(&[("a", "1")]);
        let shipped = doc(&[("a", "1"), ("c", "4")]);
        let user = doc(&[("a", "1"), ("c", "8")]);
        let diff = compare(&reference, &shipped, &user);
        assert!(diff.changes.is_empty());
        assert_eq!(diff.kept, vec![kept("c", Some("8"), Some("4"))]);
    }

    #[test]
    fn a_key_the_user_removed_and_gloof_changed_is_kept_as_removed() {
        let reference = doc(&[("a", "1"), ("b", "2")]);
        let shipped = doc(&[("a", "1"), ("b", "3")]);
        let user = doc(&[("a", "1")]);
        let diff = compare(&reference, &shipped, &user);
        assert!(diff.changes.is_empty());
        assert_eq!(diff.kept, vec![kept("b", None, Some("3"))]);
        assert_eq!(diff.applied_to(&user), user);
    }

    #[test]
    fn a_key_gloof_retires_that_the_user_changed_is_kept() {
        let reference = doc(&[("a", "1"), ("b", "2")]);
        let shipped = doc(&[("a", "1")]);
        let user = doc(&[("a", "1"), ("b", "9")]);
        let diff = compare(&reference, &shipped, &user);
        assert!(diff.changes.is_empty());
        assert_eq!(diff.kept, vec![kept("b", Some("9"), None)]);
    }

    #[test]
    fn what_the_user_already_has_of_the_update_is_neither_a_change_nor_kept() {
        let reference = doc(&[("a", "1"), ("b", "2")]);
        let shipped = doc(&[("a", "5"), ("b", "2")]);
        let user = doc(&[("a", "5"), ("b", "2")]);
        assert!(compare(&reference, &shipped, &user).is_empty());
        // A key gloof retires that the user had already removed.
        let shipped = doc(&[("a", "1")]);
        let user = doc(&[("a", "1")]);
        assert!(compare(&reference, &shipped, &user).is_empty());
    }

    #[test]
    fn changes_and_kept_come_out_sorted_and_apart() {
        let reference = doc(&[("a", "1"), ("b", "2"), ("c", "3"), ("d", "4")]);
        let shipped = doc(&[("a", "10"), ("b", "20"), ("c", "30"), ("e", "50")]);
        let user = doc(&[("a", "1"), ("b", "22"), ("c", "3"), ("d", "4")]);
        let diff = compare(&reference, &shipped, &user);
        assert_eq!(
            diff.changes,
            vec![
                change("a", Some("1"), Some("10")),
                change("c", Some("3"), Some("30")),
                change("d", Some("4"), None),
                change("e", None, Some("50")),
            ]
        );
        assert_eq!(diff.kept, vec![kept("b", Some("22"), Some("20"))]);
        assert_eq!(
            diff.applied_to(&user),
            doc(&[("a", "10"), ("b", "22"), ("c", "30"), ("e", "50")])
        );
    }

    #[test]
    fn mine_lists_the_keys_the_user_changed_and_gloof_left_alone() {
        let reference = doc(&[("a", "1"), ("b", "2"), ("c", "3"), ("d", "4")]);
        let shipped = doc(&[("a", "1"), ("b", "2"), ("c", "30"), ("d", "4")]);
        // `a` changed, `b` removed, `e` added by the user; `c` is gloof's to change; `d` untouched.
        let user = doc(&[("a", "7"), ("c", "3"), ("d", "4"), ("e", "8")]);
        let diff = compare(&reference, &shipped, &user);
        assert_eq!(
            diff.mine,
            vec![mine("a", Some("7")), mine("b", None), mine("e", Some("8"))]
        );
        assert_eq!(diff.changes, vec![change("c", Some("3"), Some("30"))]);
        assert!(diff.kept.is_empty());
    }

    #[test]
    fn a_key_gloof_touched_is_never_mine() {
        let reference = doc(&[("a", "1")]);
        let shipped = doc(&[("a", "5")]);
        // Changed by the user and by gloof: kept. Changed by gloof alone: a change.
        assert!(
            compare(&reference, &shipped, &doc(&[("a", "7")]))
                .mine
                .is_empty()
        );
        assert!(compare(&reference, &shipped, &reference).mine.is_empty());
        // The user already has what gloof ships: nothing at all.
        assert!(compare(&reference, &shipped, &shipped).mine.is_empty());
    }

    #[test]
    fn mine_does_not_make_an_update() {
        let reference = doc(&[("a", "1")]);
        let user = doc(&[("a", "9")]);
        let diff = compare(&reference, &reference, &user);
        assert_eq!(diff.mine, vec![mine("a", Some("9"))]);
        assert!(diff.is_empty(), "the user's own changes are not an update");
    }

    #[test]
    fn the_snapshot_carries_versions_values_and_nulls() {
        let update = ThemeUpdate {
            from: "1.0.0".to_owned(),
            to: "1.1.0".to_owned(),
            diff: UpdateDiff {
                changes: vec![change("a", None, Some("2")), change("b", Some("1"), None)],
                kept: vec![kept("c", Some("7"), Some("5"))],
                mine: vec![mine("d", Some("9")), mine("e", None)],
            },
        };
        assert_eq!(
            update.to_json(),
            json!({
                "from": "1.0.0",
                "to": "1.1.0",
                "changes": [
                    { "key": "a", "before": null, "after": "2" },
                    { "key": "b", "before": "1", "after": null }
                ],
                "kept": [ { "key": "c", "yours": "7", "proposed": "5" } ],
                "mine": [
                    { "key": "d", "value": "9" },
                    { "key": "e", "value": null }
                ]
            })
        );
    }
}
