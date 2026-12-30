//! Format 23: the border of the Bar follows the border of the Theme (`material.border.*`,
//! `Frame` on the `Theme` page), as those of the Dock and of the popups do.
//!
//! Its defaults used to be literals: a line of 2 px under the Bar in the primary color, nothing on
//! the other sides. A Theme older than format 23 that left them unsaid gets them written, so that it
//! renders as before; `Reset` in Settings then makes its Bar follow the Theme. A layer gets nothing:
//! it composes over a base that says them.

use std::collections::BTreeMap;

/// The former defaults of the border of the Bar, by id.
const FORMER_DEFAULTS: [(&str, &str); 8] = [
    ("bar.frame.border.color.top", "{palette.primary.500}"),
    ("bar.frame.border.color.right", "{palette.primary.500}"),
    ("bar.frame.border.color.bottom", "{palette.primary.500}"),
    ("bar.frame.border.color.left", "{palette.primary.500}"),
    ("bar.frame.border.width.top", "0px"),
    ("bar.frame.border.width.right", "0px"),
    ("bar.frame.border.width.bottom", "2px"),
    ("bar.frame.border.width.left", "0px"),
];

/// Writes the former defaults a base Theme leaves unsaid. Returns how many it wrote.
pub(crate) fn freeze_former_defaults(values: &mut BTreeMap<String, String>) -> usize {
    let before = values.len();
    for (id, value) in FORMER_DEFAULTS {
        values
            .entry(id.to_owned())
            .or_insert_with(|| value.to_owned());
    }
    values.len() - before
}

/// Whether `id` is a side of the border of the Bar. Its default moves with the Theme's border, so a
/// value a Theme writes there is a choice even while both read the same: a Bar without a border
/// under a Theme without one keeps none when the Theme takes one.
pub(crate) fn is_bar_border(id: &str) -> bool {
    FORMER_DEFAULTS.iter().any(|(border, _)| *border == id)
}

/// The values of a migrated base Theme less the border of its Bar, which must hold the former
/// defaults: what the tests of the earlier formats compare.
#[cfg(test)]
pub(crate) fn without_former_defaults(
    values: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut values = values.clone();
    for (id, value) in FORMER_DEFAULTS {
        assert_eq!(values.remove(id).as_deref(), Some(value), "{id}");
    }
    values
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_theme_gets_the_sides_it_left_unsaid_and_keeps_its_own() {
        let mut values =
            BTreeMap::from([("bar.frame.border.width.bottom".to_owned(), "0px".to_owned())]);
        assert_eq!(freeze_former_defaults(&mut values), 7);
        assert_eq!(values["bar.frame.border.width.bottom"], "0px");
        assert_eq!(values["bar.frame.border.width.top"], "0px");
        assert_eq!(
            values["bar.frame.border.color.bottom"],
            "{palette.primary.500}"
        );
        assert_eq!(freeze_former_defaults(&mut values), 0, "once");
    }

    /// The table names every side the registry has, and each now follows the border of the Theme.
    #[test]
    fn every_side_of_the_bar_follows_the_border_of_the_theme() {
        let registry = loof_registry::Registry;
        for (id, _) in FORMER_DEFAULTS {
            let param = registry.param(id).unwrap_or_else(|| panic!("{id}"));
            assert!(param.default.contains("{material.border."), "{id}");
        }
    }
}
