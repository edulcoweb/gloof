//! `Every value`: the second and last level, an editable table of every key under the
//! selection, with its source.
//!
//! ```text
//! Every value
//! Dock · every key, with its source
//! Filter ______   [Changed] [Custom]
//! Setting                 Value          From
//! Glass highlight           82%  Custom    Daylight copy
//! dock.background.grain.opacity
//! Attention y             …              Unused
//! ```
//!
//! The groups and the order are those of the advanced editor ([`build_advanced`]); each line is the
//! [`RowModel`] of the Look face, so its Value cell is the same control with the same write path. The
//! From column says who wrote the value (`Daylight copy`, `▤ Frosted dock`, `⛓ Shared background`,
//! `Default`) and, for a setting with no effect here, why: `Unused`, `Needs Custom Blur or
//! Custom Glass`, `Border width is 0`. The filter has no syntax: words, in any order, found in
//! the label, the key, the value or the source.
//!
//! # Performance
//!
//! [`every_rows_in`] reads the tree the caller keeps ([`every_tree`]) and builds one row per key of the
//! selection: tens of microseconds each, a few hundred rows for the whole Theme. The view builds it
//! when the selection, the filter, a chip or the draft changes, and virtualizes the list.

use super::accent::{ACCENT, STATUS, STEPS, follows_accent};
use super::level::level_key;
use super::recipe::node_label;
use super::row::{RowModel, build_row};
use super::source::{Author, LookInput};
use crate::carve::Reach;
use crate::engine::TreeLevel;
use crate::theme_editor::advanced::{AdvInput, AdvItem, AdvQuery, AdvUi, build_advanced};
use crate::theme_editor::tree::{RootInfo, owned_tree};

/// What the table shows when nothing matches.
pub const NOTHING_MATCHES: &str = "Nothing matches.";

/// The roots Foundations' `All settings` lists: the palette, the shape, the density and
/// the icons, then the shared background that Material sets.
pub const FOUNDATIONS_ROOTS: [&str; 2] = ["foundations", "shell"];

/// The From of a step of the scale or a status color that follows the accent.
pub const FROM_THE_ACCENT: &str = "⛓ the accent";

/// The chips next to the filter; both on means both must hold.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EveryChips {
    /// `Changed`: the document changed the key (it differs from the Theme it is a copy of, or from
    /// the last save).
    pub changed: bool,
    /// `Custom`: the value is free where a source or tiers exist.
    pub custom: bool,
}

/// A line of the table.
#[derive(Clone, Debug, PartialEq)]
pub struct EveryRow {
    /// The Look row: label, key, control, reading, mark.
    pub row: RowModel,
    /// The From column: the author, the source it follows, or why the setting does nothing here.
    pub from: String,
    /// The `Custom` chip next to the value.
    pub custom: bool,
    /// The row passes the `Changed` chip.
    pub changed: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum EveryItem {
    /// The title of a group: its path under the selection (`Frame › Border`).
    Group(String),
    Row(Box<EveryRow>),
}

/// The table.
#[derive(Clone, Debug, PartialEq)]
pub struct EveryView {
    /// `Dock · every key, with its source`.
    pub title: String,
    pub items: Vec<EveryItem>,
    /// `Nothing matches.` when the filter leaves no line.
    pub empty: Option<&'static str>,
}

impl EveryView {
    /// The lines, without the group titles.
    pub fn rows(&self) -> impl Iterator<Item = &EveryRow> {
        self.items.iter().filter_map(|item| match item {
            EveryItem::Row(row) => Some(&**row),
            EveryItem::Group(_) => None,
        })
    }
}

/// The tree every value is read from. It only depends on the registry: keep it.
pub fn every_tree(input: &LookInput<'_>) -> Vec<RootInfo> {
    owned_tree(input.registry(), TreeLevel::Advanced)
}

/// Every key under `node` (a node or a root; `None`: the whole Theme), filtered.
///
/// Builds the tree on every call; a view that filters as the user types keeps [`every_tree`] and
/// calls [`every_rows_in`].
pub fn every_rows(
    input: &LookInput<'_>,
    node: Option<&str>,
    filter: &str,
    chips: EveryChips,
) -> EveryView {
    every_rows_in(input, &every_tree(input), node, filter, chips)
}

/// [`every_rows`] on a tree the caller keeps.
pub fn every_rows_in(
    input: &LookInput<'_>,
    tree: &[RootInfo],
    node: Option<&str>,
    filter: &str,
    chips: EveryChips,
) -> EveryView {
    every_rows_at(input, tree, node, filter, chips, None)
}

/// [`every_rows_in`] at a level: each key of the node is the one the level writes, once
/// (`surfaces.common.frame.radius` for the Flyout at the parent, `surfaces.flyout.frame.radius` once
/// it is entered), so a line and its write say the same level. `None`: the keys as the node lists
/// them, for a page that has no levels.
pub fn every_rows_at(
    input: &LookInput<'_>,
    tree: &[RootInfo],
    node: Option<&str>,
    filter: &str,
    chips: EveryChips,
    reach: Option<&Reach>,
) -> EveryView {
    let registry = input.registry();
    let layers = input.cascade();
    let query = AdvQuery {
        selected: node.map(str::to_owned),
        search_all: false,
        search: String::new(),
        modified_only: Some(false),
    };
    let ui = AdvUi::default();
    let items = build_advanced(&AdvInput {
        registry,
        tree,
        values: input.values(),
        layers: &layers,
        is_layer: input.is_layer(),
        query: &query,
        ui: &ui,
    });
    let words: Vec<String> = filter.split_whitespace().map(str::to_lowercase).collect();
    let mut out: Vec<EveryItem> = Vec::new();
    let mut group: Option<String> = None;
    let mut pending: Vec<EveryRow> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut flush = |group: &mut Option<String>, pending: &mut Vec<EveryRow>| {
        if pending.is_empty() {
            return;
        }
        if let Some(path) = group.take() {
            out.push(EveryItem::Group(path));
        }
        out.extend(pending.drain(..).map(|row| EveryItem::Row(Box::new(row))));
    };
    for item in items {
        match item {
            AdvItem::Group { path, .. } => {
                flush(&mut group, &mut pending);
                group = Some(path);
            }
            AdvItem::Row(adv) => {
                let id = match reach {
                    Some(reach) => level_key(registry, reach, &adv.id),
                    None => adv.id.clone(),
                };
                // Two keys of the node can be one line at the level.
                if reach.is_some() && !seen.insert(id.clone()) {
                    continue;
                }
                let Some(row) = build_row(input, &id) else {
                    continue;
                };
                let mut line = every_row(row);
                if from_the_accent(input, &line.row) {
                    line.from = FROM_THE_ACCENT.to_owned();
                }
                if keeps(&line, &words, chips) {
                    pending.push(line);
                }
            }
        }
    }
    flush(&mut group, &mut pending);
    let title = format!(
        "{} · every key, with its source",
        match node {
            Some(node) => node_label(registry, node),
            None => "Theme".to_owned(),
        }
    );
    let empty = out.is_empty().then_some(NOTHING_MATCHES);
    EveryView {
        title,
        items: out,
        empty,
    }
}

/// Foundations' `All settings`: every key of [`FOUNDATIONS_ROOTS`], in that order, filtered.
pub fn every_rows_of_foundations(
    input: &LookInput<'_>,
    tree: &[RootInfo],
    filter: &str,
    chips: EveryChips,
) -> EveryView {
    let mut groups: Vec<(usize, Vec<EveryItem>)> = Vec::new();
    for root in FOUNDATIONS_ROOTS {
        for item in every_rows_at(input, tree, Some(root), filter, chips, None).items {
            match item {
                EveryItem::Group(path) => {
                    // The shared background's groups are named by their own nodes (`Background`).
                    let rank = if root == "shell" {
                        rank_of("Shell")
                    } else {
                        rank_of(&path)
                    };
                    groups.push((rank, vec![EveryItem::Group(path)]));
                }
                row => match groups.last_mut() {
                    Some((_, items)) => items.push(row),
                    None => groups.push((FOUNDATIONS_ORDER.len(), vec![row])),
                },
            }
        }
    }
    // The recipe's order (the registry files Foundations' nodes otherwise); stable within one.
    groups.sort_by_key(|(rank, _)| *rank);
    let items: Vec<EveryItem> = groups.into_iter().flat_map(|(_, items)| items).collect();
    EveryView {
        title: "Theme · every key, with its source".to_owned(),
        empty: items.is_empty().then_some(NOTHING_MATCHES),
        items,
    }
}

/// The order of Foundations' groups in its table: the recipe's (Palette, Roundness, Density, Material,
/// Icons); the shared background, which Material sets, after the Material tokens.
const FOUNDATIONS_ORDER: [&str; 6] = ["Palette", "Shape", "Density", "Material", "Shell", "Icons"];

/// The rank of a group of Foundations' table by the first word of its path (`Palette › Plane`).
fn rank_of(path: &str) -> usize {
    let head = path.split(" › ").next().unwrap_or(path);
    FOUNDATIONS_ORDER
        .iter()
        .position(|name| *name == head)
        .unwrap_or(FOUNDATIONS_ORDER.len())
}

/// A step of the scale or a status color, written by the Theme or the copy, that is what the accent
/// gives it. The accent itself keeps its author.
fn from_the_accent(input: &LookInput<'_>, row: &RowModel) -> bool {
    let id = row.id.as_str();
    ((STEPS.contains(&id) && id != ACCENT) || STATUS.contains(&id))
        && row.dead.is_none()
        && matches!(row.provenance.author, Author::Base { .. } | Author::Copy)
        && follows_accent(input, id)
}

/// The table line of a row.
fn every_row(row: RowModel) -> EveryRow {
    let from = match &row.dead {
        Some(reason) => reason.words(),
        None => match &row.provenance.author {
            Author::Layer { name, .. } => format!("▤ {name}"),
            Author::Base { name, .. } => name.clone(),
            Author::Copy => row.provenance.author_name.clone(),
            Author::Registry => match &row.provenance.alias_source {
                Some(alias) => format!("⛓ {}", alias.label),
                None => "Default".to_owned(),
            },
        },
    };
    let changed =
        row.provenance.draft || (row.provenance.written && row.provenance.author == Author::Copy);
    EveryRow {
        custom: row.provenance.detached,
        changed,
        from,
        row,
    }
}

fn keeps(line: &EveryRow, words: &[String], chips: EveryChips) -> bool {
    if (chips.changed && !line.changed) || (chips.custom && !line.custom) {
        return false;
    }
    if words.is_empty() {
        return true;
    }
    let haystack = format!(
        "{} {} {} {}",
        line.row.label, line.row.key, line.row.reading.text, line.from
    )
    .to_lowercase();
    words.iter().all(|word| haystack.contains(word.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Values;
    use crate::registry::Registry;

    fn registry() -> Registry {
        Registry::from_value(&serde_json::json!({
            "facets": [], "macros": [],
            "roots": [{ "id": "objects", "label": "Objects", "order": 1 }],
            "nodes": [
                { "id": "bar", "label": "Bar", "facet": "frame", "parent": "objects" },
                { "id": "dock", "label": "Dock", "facet": "frame", "parent": "objects" },
                { "id": "dock.frame", "label": "Frame", "facet": "frame" }
            ],
            "params": [
                { "id": "bar.size", "label": "Bar size", "kind": "length", "default": "20px", "document": "theme", "level": "simple" },
                { "id": "dock.size", "label": "Icon size", "kind": "length", "default": "32px", "document": "theme", "level": "simple" },
                { "id": "dock.old", "label": "Old", "kind": "length", "default": "1px", "status": "orphan", "document": "theme", "level": "advanced" },
                { "id": "dock.frame.radius", "label": "Radius", "kind": "length", "default": "8px", "document": "theme", "level": "simple" },
                { "id": "dock.frame.gap", "label": "Gap", "kind": "length", "default": "{dock.size}", "document": "theme", "level": "simple" }
            ]
        }))
        .unwrap()
    }

    fn view(draft: &Values, filter: &str, chips: EveryChips) -> EveryView {
        let registry = registry();
        let saved = Values::new();
        let input = LookInput::new(&registry, draft, &saved);
        every_rows(&input, Some("dock"), filter, chips)
    }

    fn keys(view: &EveryView) -> Vec<&str> {
        view.rows().map(|row| row.row.key.as_str()).collect()
    }

    #[test]
    fn every_key_of_the_selection_is_listed_with_its_source() {
        let draft: Values = [("dock.size".to_owned(), "40px".to_owned())].into();
        let view = view(&draft, "", EveryChips::default());
        assert_eq!(view.title, "Dock · every key, with its source");
        assert_eq!(
            keys(&view),
            [
                "dock.size",
                "dock.old",
                "dock.frame.radius",
                "dock.frame.gap"
            ]
        );
        let from: Vec<&str> = view.rows().map(|row| row.from.as_str()).collect();
        assert_eq!(from[1..], ["Unused", "Default", "⛓ Icon size"]);
        assert!(view.empty.is_none());
        // The group titles are the paths under the selection.
        assert!(
            view.items
                .iter()
                .any(|item| *item == EveryItem::Group("Frame".to_owned()))
        );
    }

    #[test]
    fn the_chips_and_the_filter_narrow_the_table() {
        let draft: Values = [
            ("dock.size".to_owned(), "40px".to_owned()),
            ("dock.frame.radius".to_owned(), "12px".to_owned()),
        ]
        .into();
        let changed = view(
            &draft,
            "",
            EveryChips {
                changed: true,
                custom: false,
            },
        );
        assert_eq!(keys(&changed), ["dock.size", "dock.frame.radius"]);
        let filtered = view(&draft, "RADIUS 12", EveryChips::default());
        assert_eq!(keys(&filtered), ["dock.frame.radius"]);
        let none = view(&draft, "nothing like it", EveryChips::default());
        assert!(none.items.is_empty());
        assert_eq!(none.empty, Some("Nothing matches."));
    }
}
