//! Every value: an exhaustive list of the Theme parameters under the selected
//! node, with their id, their effective value and their origin, and the cascade trace.
//!
//! The list is **flat** ([`AdvItem`]) so it can be virtualized; the operations (override, reset,
//! push) are those of [`crate::engine`], which the view calls on the draft.

use std::collections::HashSet;

use crate::engine::{
    self, CascadeEntry, InheritState, Layer, PushImpact, Values, WidgetSpec, parse_search, resolve,
};
use crate::registry::{Param, Registry};
use crate::theme_editor::flow::shared_module_type;
use crate::theme_editor::tree::{NodeInfo, RootInfo, find_node};

/// The interface state of the advanced list, which the view owns.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AdvUi {
    /// The rows whose cascade trace ("Why?") is expanded.
    pub why_open: HashSet<String>,
    /// The row whose value editor is open after "Override".
    pub override_editing: Option<String>,
    pub link_picker_for: Option<String>,
    pub link_query: String,
    pub push_picker_for: Option<String>,
    pub push_target: Option<String>,
}

/// The search and filters of the list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AdvQuery {
    /// The selected node (or root); `None`: the whole tree.
    pub selected: Option<String>,
    /// "Search all": the whole tree, whatever the selected node.
    pub search_all: bool,
    /// The search text, with its `@modified`, `@inherited`, `@kind:`, `@node:` filters.
    pub search: String,
    /// "Modified only"; `None`: enabled by default on a layer only.
    pub modified_only: Option<bool>,
}

impl AdvQuery {
    pub fn modified_only_for(&self, is_layer: bool) -> bool {
        self.modified_only.unwrap_or(is_layer)
    }
}

/// A "Link to…" candidate: a parameter of the same type, without a cycle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkOption {
    pub id: String,
    pub label: String,
}

/// The state of the "Push to…" picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PushPicker {
    /// The parent nodes to promote the value to.
    Targets(Vec<String>),
    /// The preview of what a push to `target` changes.
    Impact {
        target: String,
        impact: Vec<PushImpact>,
    },
}

/// A row of the advanced editor.
#[derive(Clone, Debug, PartialEq)]
pub struct AdvRow {
    pub id: String,
    pub label: String,
    pub kind: String,
    pub derived: bool,
    pub value: String,
    /// `Default`, `Inherited from <id>`, the name of the winning layer, or `Derived`.
    pub origin: String,
    /// The target when the value is a link (`{other.id}`).
    pub linked_to: Option<String>,
    pub overridden: bool,
    /// Where "Push to…" can promote the value (empty: the action does not exist).
    pub push_targets: Vec<String>,
    pub why_open: bool,
    /// The cascade trace, when expanded.
    pub trace: Vec<CascadeEntry>,
    /// The value editor open under the row.
    pub editor: Option<WidgetSpec>,
    pub link_picker: Option<Vec<LinkOption>>,
    pub link_more: usize,
    pub push_picker: Option<PushPicker>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum AdvItem {
    /// The title of a group: the path of the node under the selection.
    Group {
        path: String,
        node_id: Option<String>,
        cross_ref: Option<String>,
    },
    Row(Box<AdvRow>),
}

/// How many "Link to…" candidates the list shows: beyond that, the search narrows them.
pub const LINK_OPTIONS_SHOWN: usize = 12;

/// Everything the advanced list reads.
pub struct AdvInput<'a> {
    pub registry: &'a Registry,
    /// The tree at the advanced level.
    pub tree: &'a [RootInfo],
    pub values: &'a Values,
    pub layers: &'a [Layer],
    pub is_layer: bool,
    pub query: &'a AdvQuery,
    pub ui: &'a AdvUi,
}

struct Group<'a> {
    path: String,
    ids: Vec<&'a String>,
}

fn walk_groups<'a>(
    params: &'a [String],
    nodes: &'a [NodeInfo],
    path: &str,
    keep: &dyn Fn(&str) -> bool,
    out: &mut Vec<Group<'a>>,
) {
    let visible: Vec<&String> = params.iter().filter(|id| keep(id)).collect();
    if !visible.is_empty() {
        out.push(Group {
            path: path.to_owned(),
            ids: visible,
        });
    }
    for child in nodes {
        let child_path = if path.is_empty() {
            child.label.clone()
        } else {
            format!("{path} › {}", child.label)
        };
        walk_groups(&child.params, &child.nodes, &child_path, keep, out);
    }
}

/// The parameter groups under the selection, filtered by the search and "Modified only".
fn groups<'a>(input: &'a AdvInput<'a>) -> Vec<Group<'a>> {
    let registry = input.registry;
    let parsed = parse_search(&input.query.search);
    let modified_only = input.query.modified_only_for(input.is_layer);
    let keep = |id: &str| -> bool {
        let Some(param) = registry.param(id) else {
            return false;
        };
        let state = resolve(registry, input.values, id)
            .map(|resolved| resolved.state)
            .unwrap_or(InheritState::Default);
        if modified_only && state != InheritState::Overridden {
            return false;
        }
        engine::matches_search(param, state, &parsed)
    };
    let mut out = Vec::new();
    let searching_all = input.query.search_all || input.query.selected.is_none();
    if searching_all {
        for root in input.tree {
            walk_groups(&root.params, &root.nodes, &root.label, &keep, &mut out);
        }
        return out;
    }
    let selected = input.query.selected.as_deref().unwrap_or_default();
    if let Some(root) = input.tree.iter().find(|root| root.id == selected) {
        walk_groups(&root.params, &root.nodes, "", &keep, &mut out);
    } else if let Some(node) = find_node(input.tree, selected) {
        walk_groups(&node.params, &node.nodes, "", &keep, &mut out);
    }
    out
}

/// The "Link to…" candidates for `param`: same type, without a cycle, not derived,
/// filtered by the query.
/// Returns the first `LINK_OPTIONS_SHOWN` and the number of candidates not shown.
pub fn link_candidates(
    registry: &Registry,
    values: &Values,
    param: &Param,
    query: &str,
) -> (Vec<LinkOption>, usize) {
    let needle = query.trim().to_lowercase();
    let all: Vec<LinkOption> = registry
        .params()
        .iter()
        .filter(|candidate| {
            candidate.id != param.id
                && candidate.in_theme_editor()
                && !candidate.derived
                && candidate.kind == param.kind
                && engine::can_link_to(registry, values, &param.id, &candidate.id)
                && (needle.is_empty()
                    || candidate.id.to_lowercase().contains(&needle)
                    || candidate.label.to_lowercase().contains(&needle))
        })
        .map(|candidate| LinkOption {
            id: candidate.id.clone(),
            label: candidate.label.clone(),
        })
        .collect();
    let more = all.len().saturating_sub(LINK_OPTIONS_SHOWN);
    (all.into_iter().take(LINK_OPTIONS_SHOWN).collect(), more)
}

fn push_picker(
    registry: &Registry,
    values: &Values,
    param: &Param,
    ui: &AdvUi,
) -> Option<PushPicker> {
    if ui.push_picker_for.as_deref() != Some(param.id.as_str()) {
        return None;
    }
    let targets = engine::push_targets(registry, &param.id);
    match ui
        .push_target
        .as_deref()
        .filter(|target| targets.iter().any(|t| t == target))
    {
        None => Some(PushPicker::Targets(targets)),
        Some(target) => Some(PushPicker::Impact {
            target: target.to_owned(),
            impact: engine::push_impact(registry, values, &param.id, target).unwrap_or_default(),
        }),
    }
}

fn row(input: &AdvInput<'_>, param: &Param) -> Option<AdvRow> {
    let registry = input.registry;
    let resolved = resolve(registry, input.values, &param.id).ok()?;
    let origin = if param.derived {
        "Derived".to_owned()
    } else {
        engine::origin_of(registry, input.values, input.layers, &param.id).ok()?
    };
    let overridden = resolved.state == InheritState::Overridden;
    let why_open = input.ui.why_open.contains(&param.id);
    let link_picker = (input.ui.link_picker_for.as_deref() == Some(param.id.as_str()))
        .then(|| link_candidates(registry, input.values, param, &input.ui.link_query));
    Some(AdvRow {
        id: param.id.clone(),
        label: param.label.clone(),
        kind: param.kind.clone(),
        derived: param.derived,
        value: resolved.value,
        origin,
        linked_to: resolved.linked_to,
        overridden,
        push_targets: engine::push_targets(registry, &param.id),
        why_open,
        trace: if why_open {
            engine::cascade_of(registry, input.layers, &param.id).unwrap_or_default()
        } else {
            Vec::new()
        },
        editor: (input.ui.override_editing.as_deref() == Some(param.id.as_str()))
            .then(|| engine::widget_for(param).unwrap_or(WidgetSpec::Text)),
        link_more: link_picker.as_ref().map_or(0, |(_, more)| *more),
        link_picker: link_picker.map(|(options, _)| options),
        push_picker: push_picker(registry, input.values, param, input.ui),
    })
}

/// The advanced editor list.
pub fn build_advanced(input: &AdvInput<'_>) -> Vec<AdvItem> {
    let mut items = Vec::new();
    for group in groups(input) {
        // All the parameters of a group are direct children of the same node: its id is
        // that of the first one, without its last segment (link to Objects).
        let node_id = group
            .ids
            .first()
            .and_then(|id| id.rfind('.').map(|dot| id[..dot].to_owned()));
        let cross_ref = node_id
            .as_deref()
            .and_then(|node| shared_module_type(input.registry, node));
        if !group.path.is_empty() {
            items.push(AdvItem::Group {
                path: group.path.clone(),
                node_id: node_id.clone(),
                cross_ref,
            });
        }
        for id in group.ids {
            if let Some(param) = input.registry.param(id)
                && let Some(row) = row(input, param)
            {
                items.push(AdvItem::Row(Box::new(row)));
            }
        }
    }
    items
}

// ---------------------------------------------------------------------------------------------
// Compare
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::TreeLevel;
    use crate::theme_editor::tree::owned_tree;

    fn registry() -> Registry {
        Registry::from_value(&loof_registry::Registry.to_json()).expect("the compiled registry")
    }

    fn input<'a>(
        registry: &'a Registry,
        tree: &'a [RootInfo],
        values: &'a Values,
        layers: &'a [Layer],
        query: &'a AdvQuery,
        ui: &'a AdvUi,
    ) -> AdvInput<'a> {
        AdvInput {
            registry,
            tree,
            values,
            layers,
            is_layer: false,
            query,
            ui,
        }
    }

    fn rows(items: &[AdvItem]) -> Vec<&AdvRow> {
        items
            .iter()
            .filter_map(|item| match item {
                AdvItem::Row(row) => Some(&**row),
                AdvItem::Group { .. } => None,
            })
            .collect()
    }

    #[test]
    fn a_selected_node_lists_its_subtree_and_search_all_lists_everything() {
        let registry = registry();
        let tree = owned_tree(&registry, TreeLevel::Advanced);
        let (values, layers) = (Values::new(), vec![Layer::new("Theme", Values::new())]);
        let ui = AdvUi::default();
        let scoped = AdvQuery {
            selected: Some("dock".into()),
            ..AdvQuery::default()
        };
        let items = build_advanced(&input(&registry, &tree, &values, &layers, &scoped, &ui));
        let dock_rows = rows(&items);
        assert!(!dock_rows.is_empty());
        assert!(dock_rows.iter().all(|row| row.id.starts_with("dock.")));
        let everything = AdvQuery {
            search_all: true,
            ..scoped.clone()
        };
        let all = build_advanced(&input(&registry, &tree, &values, &layers, &everything, &ui));
        assert!(rows(&all).len() > dock_rows.len());
        assert!(rows(&all).iter().any(|row| row.id.starts_with("palette.")));
    }

    #[test]
    fn modified_only_and_the_at_filters_narrow_the_list() {
        let registry = registry();
        let tree = owned_tree(&registry, TreeLevel::Advanced);
        let mut values = Values::new();
        values.insert("dock.frame.radius.top-left".into(), "40px".into());
        let layers = vec![Layer::new("Theme", values.clone())];
        let ui = AdvUi::default();
        let modified = AdvQuery {
            selected: Some("dock".into()),
            modified_only: Some(true),
            ..AdvQuery::default()
        };
        let items = build_advanced(&input(&registry, &tree, &values, &layers, &modified, &ui));
        let ids: Vec<&str> = rows(&items).iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids, ["dock.frame.radius.top-left"]);
        assert!(rows(&items)[0].overridden);

        let by_kind = AdvQuery {
            selected: Some("dock".into()),
            search: "@kind:color".into(),
            ..AdvQuery::default()
        };
        let items = build_advanced(&input(&registry, &tree, &values, &layers, &by_kind, &ui));
        assert!(!rows(&items).is_empty());
        assert!(rows(&items).iter().all(|row| row.kind == "color"));

        let by_text = AdvQuery {
            selected: None,
            search: "frame.radius".into(),
            ..AdvQuery::default()
        };
        let items = build_advanced(&input(&registry, &tree, &values, &layers, &by_text, &ui));
        assert!(
            rows(&items)
                .iter()
                .any(|row| row.id == "dock.frame.radius.top-left")
        );
    }

    #[test]
    fn a_row_carries_its_origin_trace_and_pickers_only_when_they_are_open() {
        let registry = registry();
        let tree = owned_tree(&registry, TreeLevel::Advanced);
        let mut values = Values::new();
        values.insert("dock.frame.radius.top-left".into(), "40px".into());
        let layers = vec![Layer::new("Theme Mine", values.clone())];
        let query = AdvQuery {
            selected: Some("dock.frame".into()),
            ..AdvQuery::default()
        };
        let closed = AdvUi::default();
        let items = build_advanced(&input(&registry, &tree, &values, &layers, &query, &closed));
        let row = rows(&items)
            .into_iter()
            .find(|row| row.id == "dock.frame.radius.top-left")
            .unwrap();
        assert_eq!(row.origin, "Theme Mine");
        assert!(row.trace.is_empty() && row.editor.is_none() && row.link_picker.is_none());
        assert!(row.push_targets.contains(&"shape.radius-lg".to_owned()));

        let mut open = AdvUi::default();
        open.why_open.insert("dock.frame.radius.top-left".into());
        open.override_editing = Some("dock.frame.radius.top-left".into());
        open.link_picker_for = Some("dock.frame.radius.top-left".into());
        open.push_picker_for = Some("dock.frame.radius.top-left".into());
        let items = build_advanced(&input(&registry, &tree, &values, &layers, &query, &open));
        let row = rows(&items)
            .into_iter()
            .find(|row| row.id == "dock.frame.radius.top-left")
            .unwrap();
        assert!(
            row.trace.len() >= 2,
            "default chain then the document: {:?}",
            row.trace
        );
        assert!(row.trace.last().unwrap().winning);
        assert!(matches!(row.editor, Some(WidgetSpec::Slider { .. })));
        assert!(
            row.link_picker
                .as_ref()
                .is_some_and(|options| !options.is_empty())
        );
        assert!(matches!(row.push_picker, Some(PushPicker::Targets(_))));

        open.push_target = Some("shape.radius-lg".into());
        let items = build_advanced(&input(&registry, &tree, &values, &layers, &query, &open));
        let row = rows(&items)
            .into_iter()
            .find(|row| row.id == "dock.frame.radius.top-left")
            .unwrap();
        assert!(matches!(row.push_picker, Some(PushPicker::Impact { .. })));
    }

    #[test]
    fn link_candidates_have_the_same_kind_and_are_capped() {
        let registry = registry();
        let radius = registry.param("dock.frame.radius.top-left").unwrap();
        let (options, more) = link_candidates(&registry, &Values::new(), radius, "");
        assert!(options.len() <= LINK_OPTIONS_SHOWN);
        assert!(
            options
                .iter()
                .all(|option| registry.param(&option.id).unwrap().kind == radius.kind)
        );
        assert!(options.iter().all(|option| option.id != radius.id));
        let (narrow, narrow_more) =
            link_candidates(&registry, &Values::new(), radius, "shape.radius-lg");
        assert!(narrow.iter().any(|option| option.id == "shape.radius-lg"));
        assert!(narrow.len() + narrow_more <= options.len() + more);
    }
}
