//! Validation of the funnel's short lists, states and search terms (Carve): `Node.summary`,
//! `Node.states` and `search_terms` on nodes and params. Run by `build.rs` on the expanded
//! registry, and by `tests/summary_tests.rs` on small registries.

use std::collections::{HashMap, HashSet};

use super::raw::{RawNode, RawParam};

/// Most ids a node's (or a state's) `summary` may list: the rows the funnel inspector shows.
pub const SUMMARY_MAX: usize = 8;
/// Longest search term, in characters: a word or two, not a sentence.
const SEARCH_TERM_MAX_CHARS: usize = 24;

/// Every node's `summary` and every state: ids exist, at most [`SUMMARY_MAX`], no duplicate, each
/// a simple and active Theme param under the node (any depth), in `palette.*`, or, on an object
/// (`dock`, `bar`), in the variations it keeps of what all the modules share
/// (`dock.modules.common.*`: `Hover color` is listed under `Items`).
pub fn check_summaries(nodes: &[RawNode], params: &[RawParam], errors: &mut Vec<String>) {
    let param_by_id: HashMap<&str, &RawParam> = params.iter().map(|p| (p.id.as_str(), p)).collect();
    for node in nodes {
        check_list(
            &format!("summary of node {}", node.id),
            &node.id,
            &node.summary,
            &param_by_id,
            errors,
        );
        let mut seen = HashSet::new();
        for state in &node.states {
            let owner = format!("state {} of node {}", state.id, node.id);
            if state.id.is_empty()
                || !state
                    .id
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            {
                errors.push(format!(
                    "{owner}: the id must be lowercase letters, digits and dashes"
                ));
            }
            if state.id == "rest" {
                errors.push(format!(
                    "{owner}: Rest is the part itself, it is never declared"
                ));
            }
            if !seen.insert(state.id.as_str()) {
                errors.push(format!("{owner}: declared twice"));
            }
            if state.label.trim().is_empty() || state.label.trim() != state.label {
                errors.push(format!("{owner}: the label is empty or not trimmed"));
            }
            if state.phrase.trim().is_empty() || state.phrase.trim() != state.phrase {
                errors.push(format!("{owner}: the phrase is empty or not trimmed"));
            }
            if state.summary.is_empty() {
                errors.push(format!("{owner}: no summary, the state would show no row"));
            }
            check_list(
                &format!("summary of {owner}"),
                &node.id,
                &state.summary,
                &param_by_id,
                errors,
            );
        }
    }
}

fn check_list(
    what: &str,
    node_id: &str,
    ids: &[String],
    param_by_id: &HashMap<&str, &RawParam>,
    errors: &mut Vec<String>,
) {
    if ids.len() > SUMMARY_MAX {
        errors.push(format!(
            "{what}: {} ids, at most {SUMMARY_MAX} (the inspector shows one row each)",
            ids.len()
        ));
    }
    let subtree = format!("{node_id}.");
    // The first segment of an object's node (`dock.items` → `dock`) keeps `dock.modules.common.*`.
    let shared = node_id
        .split_once('.')
        .map(|(object, _)| format!("{object}.modules.common."));
    let mut seen = HashSet::new();
    for id in ids {
        if !seen.insert(id.as_str()) {
            errors.push(format!("{what}: {id} is listed twice"));
        }
        let Some(param) = param_by_id.get(id.as_str()) else {
            errors.push(format!("{what}: unknown param {id}"));
            continue;
        };
        if param.document != "theme" {
            errors.push(format!(
                "{what}: {id} is a {} param, a summary lists Theme params only",
                param.document
            ));
        }
        if param.level != "simple" {
            errors.push(format!(
                "{what}: {id} is {}, a summary lists simple params only",
                param.level
            ));
        }
        if param.status.as_deref() == Some("orphan") {
            errors.push(format!("{what}: {id} is not an active param"));
        }
        if !id.starts_with(&subtree)
            && !id.starts_with("palette.")
            && !shared.as_ref().is_some_and(|shared| id.starts_with(shared))
        {
            errors.push(format!(
                "{what}: {id} is neither under {node_id} nor in palette.*"
            ));
        }
    }
}

/// The `search_terms` of nodes and params: trimmed, lowercase, short, without duplicates (and not
/// repeating the label, which the search matches anyway).
pub fn check_search_terms(nodes: &[RawNode], params: &[RawParam], errors: &mut Vec<String>) {
    let owners = nodes
        .iter()
        .map(|n| (format!("node {}", n.id), &n.label, &n.search_terms))
        .chain(
            params
                .iter()
                .map(|p| (format!("param {}", p.id), &p.label, &p.search_terms)),
        );
    for (owner, label, terms) in owners {
        let mut seen = HashSet::new();
        for term in terms {
            if term.trim().is_empty() || term.trim() != term {
                errors.push(format!(
                    "search term empty or not trimmed: {term:?} ({owner})"
                ));
            } else if term.chars().count() > SEARCH_TERM_MAX_CHARS {
                errors.push(format!(
                    "search term longer than {SEARCH_TERM_MAX_CHARS} characters: {term} ({owner})"
                ));
            } else if *term != term.to_lowercase() {
                errors.push(format!("search term not lowercase: {term} ({owner})"));
            } else if term.eq_ignore_ascii_case(label) {
                errors.push(format!("search term repeats the label: {term} ({owner})"));
            }
            if !seen.insert(term.as_str()) {
                errors.push(format!("search term listed twice: {term} ({owner})"));
            }
        }
    }
}
