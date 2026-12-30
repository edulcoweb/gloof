//! The `{id}` alias graph of the registry and the rules read off it: resolvable aliases, no cycle,
//! and "declared ⇔ read" (a parameter is read directly, through an heir that is read, or says
//! why it is not). Shared by `build.rs` and the tests of the variation template.

use std::collections::{HashMap, HashSet};

use super::raw::RawParam;

/// The `{id}` references of every param's `default` (all of them, bare or embedded in an
/// expression such as `calc(...)`). An unresolvable reference is an error.
pub fn alias_edges<'a>(
    params: &'a [RawParam],
    param_ids: &HashSet<&str>,
    errors: &mut Vec<String>,
) -> HashMap<&'a str, Vec<String>> {
    let mut edges: HashMap<&str, Vec<String>> = HashMap::new();
    for p in params {
        let mut refs = Vec::new();
        let mut rest = p.default.as_str();
        while let Some(start) = rest.find('{') {
            let after = &rest[start + 1..];
            let Some(end) = after.find('}') else { break };
            let target = &after[..end];
            if !param_ids.contains(target) {
                errors.push(format!("alias target not declared: {} -> {target}", p.id));
            } else {
                refs.push(target.to_string());
            }
            rest = &after[end + 1..];
        }
        if !refs.is_empty() {
            edges.insert(p.id.as_str(), refs);
        }
    }
    edges
}

/// An id is reached if it has a direct consumer, or if an id pointing at it by `{alias}` in its
/// `default` (an "heir") is itself reached. Same calculation as `Registry::is_reachable`, here to
/// validate `consumers`/`unused` at compile time.
pub fn reachable_ids<'a>(
    params: &'a [RawParam],
    edges: &'a HashMap<&'a str, Vec<String>>,
) -> HashSet<&'a str> {
    let mut reachable: HashSet<&str> = params
        .iter()
        .filter(|p| !p.consumers.is_empty())
        .map(|p| p.id.as_str())
        .collect();
    let mut queue: Vec<&str> = reachable.iter().copied().collect();
    while let Some(cur) = queue.pop() {
        for target in edges.get(cur).into_iter().flatten() {
            if reachable.insert(target.as_str()) {
                queue.push(target.as_str());
            }
        }
    }
    reachable
}

/// "Declared ⇔ read": no Theme/Effect param is neither consumed (directly, or through an heir that
/// is reached), nor `derived`, nor `unused`. The rule applies to generated
/// variations exactly as to declared params.
///
/// It does not apply to `document = "config"`: those are read by `loof-core`'s
/// `Config` struct through their own `key`, never rendered as CSS by a `loof-style` slice, and
/// `consumers`/`derived` are a Theme/Effect concept.
pub fn check_read_rule(
    params: &[RawParam],
    edges: &HashMap<&str, Vec<String>>,
    errors: &mut Vec<String>,
) {
    let reachable = reachable_ids(params, edges);
    for p in params {
        if p.document == "config" {
            continue;
        }
        if !p.derived && !reachable.contains(p.id.as_str()) && p.unused.is_none() {
            let origin = match (&p.generated_from, &p.object, &p.module_type) {
                (Some(root), Some(object), _) => {
                    format!(
                        " (generated from {root} for {object}: give it a consumer in `object_consumers`, or mark the root `unused`)"
                    )
                }
                (Some(root), None, Some(module_type)) => {
                    format!(
                        " (generated from {root} for the type {module_type}: it copies the consumers of the base, give the base one or mark it `unused`)"
                    )
                }
                _ => String::new(),
            };
            errors.push(format!(
                "param neither read (directly or through a read heir) nor derived/unused: {}{origin}",
                p.id
            ));
        }
    }
}

/// A cycle in the alias graph, as the path of ids that closes on itself.
pub fn find_cycle(edges: &HashMap<&str, Vec<String>>) -> Option<Vec<String>> {
    #[derive(Clone, Copy, PartialEq)]
    enum Color {
        White,
        Gray,
        Black,
    }
    let mut color: HashMap<&str, Color> = HashMap::new();
    let mut stack: Vec<String> = Vec::new();

    fn visit<'a>(
        id: &'a str,
        edges: &'a HashMap<&'a str, Vec<String>>,
        color: &mut HashMap<&'a str, Color>,
        stack: &mut Vec<String>,
    ) -> Option<Vec<String>> {
        color.insert(id, Color::Gray);
        stack.push(id.to_string());
        if let Some(targets) = edges.get(id) {
            for target in targets {
                match color.get(target.as_str()).copied().unwrap_or(Color::White) {
                    Color::Gray => {
                        stack.push(target.clone());
                        return Some(stack.clone());
                    }
                    Color::White => {
                        if let Some(cycle) = visit(target.as_str(), edges, color, stack) {
                            return Some(cycle);
                        }
                    }
                    Color::Black => {}
                }
            }
        }
        stack.pop();
        color.insert(id, Color::Black);
        None
    }

    // Sorted, so the reported cycle does not depend on the hash order.
    let mut ids: Vec<&str> = edges.keys().copied().collect();
    ids.sort_unstable();
    for id in ids {
        if color.get(id).copied().unwrap_or(Color::White) == Color::White
            && let Some(cycle) = visit(id, edges, &mut color, &mut stack)
        {
            return Some(cycle);
        }
    }
    None
}
