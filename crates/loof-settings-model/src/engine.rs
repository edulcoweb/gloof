//! Generic registry engine: port of `theme-engine.js` of the old Settings (since
//! removed).
//!
//! Pure functions over a [`Registry`] and over the values of a document (a flat table
//! `canonical id → value`, [`Values`]). Each JS function has its equivalent, under the same name
//! in `snake_case`, with the same error messages ([`EngineError`]). The deliberate differences are
//! only those imposed by typing: values are strings (the JS accepts any
//! type, but the core only sends strings), and a function that throws an exception in JS
//! returns a `Result`.
//!
//! The JS quirks are reproduced as they are; each one is flagged in the doc of the
//! function concerned by a "JS parity" paragraph.

use std::collections::{BTreeMap, HashSet};
use std::fmt;

use crate::registry::{Compose, Macro, Node, Param, Registry, pure_alias};
/// The text of a `kind = "set"` value, for the views that edit one.
pub use loof_style::registry::value_set;

/// The local values of a document: `canonical id → value`, sorted by id.
pub type Values = BTreeMap<String, String>;

/// The 21 `loof_registry::Kind`s: the closed set that [`widget_for`] must cover for each
/// declared parameter (exhaustiveness). The last five, and `integer`, only concern
/// the `config` document.
pub const WIDGET_KINDS: [&str; 21] = [
    "color",
    "length",
    "number",
    "percent",
    "duration",
    "easing",
    "bool",
    "enum",
    "set",
    "material",
    "shadow",
    "border",
    "font",
    "weight",
    "text",
    "integer",
    // These five are serialized with an underscore, not a space (`Kind::ModuleList` becomes
    // `"module_list"`).
    "string",
    "string_list",
    "string_map",
    "module_list",
    "pinned_list",
];

/// Number of choices below which an `enum`/`material` is shown as clickable cards rather than
/// as a dropdown list (bug 6).
pub const CARDS_MAX_OPTIONS: usize = 3;

// ---------------------------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------------------------

/// The category of an engine error, for callers who want to react without reading the
/// message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    AliasCycle,
    UnknownParam,
    UnknownMacro,
    UnknownPreset,
    UnknownDriver,
    UnsupportedWhen,
    UnsupportedKind,
}

/// An engine error. [`EngineError::message`] reproduces word for word the message of the
/// corresponding JS exception.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineError {
    kind: ErrorKind,
    message: String,
}

impl EngineError {
    fn new(kind: ErrorKind, message: String) -> Self {
        Self { kind, message }
    }

    pub fn kind(&self) -> ErrorKind {
        self.kind
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for EngineError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for EngineError {}

pub type EngineResult<T> = Result<T, EngineError>;

// ---------------------------------------------------------------------------------------------
// Small utilities faithful to the JS
// ---------------------------------------------------------------------------------------------

/// `\s` of JS regular expressions, and the set of characters that `String.prototype.trim`
/// removes. Differs from `char::is_whitespace`: U+FEFF is part of it, U+0085 is not.
fn is_js_space(character: char) -> bool {
    matches!(
        character,
        '\t' | '\n' | '\u{000b}' | '\u{000c}' | '\r' | ' ' | '\u{00a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

fn js_trim(text: &str) -> &str {
    text.trim_matches(is_js_space)
}

fn is_line_terminator(character: char) -> bool {
    matches!(character, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// `value === '1' || value === 1 || value === true || value === 'true'`, for a string value.
fn truthy(value: Option<&str>) -> bool {
    matches!(value, Some("1" | "true"))
}

/// `Math.round`: rounds halves toward `+∞` (`f64::round` rounds them away from zero, which
/// differs for negatives).
fn js_round(value: f64) -> f64 {
    let floor = value.floor();
    if value - floor >= 0.5 {
        floor + 1.0
    } else {
        floor
    }
}

/// `String(number)`: shortest decimal representation, exponential notation beyond
/// `1e21` and below `1e-6`, like the JS.
pub fn js_number_to_string(value: f64) -> String {
    if value.is_nan() {
        return "NaN".to_owned();
    }
    if value.is_infinite() {
        return if value > 0.0 { "Infinity" } else { "-Infinity" }.to_owned();
    }
    if value == 0.0 {
        return "0".to_owned();
    }
    let magnitude = value.abs();
    if (1e-6..1e21).contains(&magnitude) {
        return format!("{value}");
    }
    let formatted = format!("{value:e}");
    match formatted.split_once('e') {
        Some((mantissa, exponent)) if !exponent.starts_with('-') => {
            format!("{mantissa}e+{exponent}")
        }
        _ => formatted,
    }
}

fn non_empty(text: &Option<String>) -> Option<&str> {
    text.as_deref().filter(|text| !text.is_empty())
}

fn unknown_param(context: &str, id: &str) -> EngineError {
    EngineError::new(
        ErrorKind::UnknownParam,
        format!("{context}: unknown param id \"{id}\""),
    )
}

// ---------------------------------------------------------------------------------------------
// Aliases, heirs, subtree
// ---------------------------------------------------------------------------------------------

/// The effective value of `id`, following the alias chain through as many intermediate
/// parameters, inherited or overridden, as needed. An override can itself
/// have the form of an alias ("Link to…").
pub fn effective_value_of(registry: &Registry, values: &Values, id: &str) -> EngineResult<String> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut current = id.to_owned();
    loop {
        if !seen.insert(current.clone()) {
            return Err(EngineError::new(
                ErrorKind::AliasCycle,
                format!("theme-engine: alias cycle resolving \"{id}\" (at \"{current}\")"),
            ));
        }
        let raw = values
            .get(&current)
            .map(String::as_str)
            .or_else(|| registry.param(&current).map(|param| param.default.as_str()));
        let Some(raw) = raw else {
            return Err(EngineError::new(
                ErrorKind::UnknownParam,
                format!("theme-engine: unknown param id \"{current}\" (resolving \"{id}\")"),
            ));
        };
        match pure_alias(raw) {
            None => return Ok(raw.to_owned()),
            Some(alias) => current = alias.to_owned(),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Editing tree
// ---------------------------------------------------------------------------------------------

/// How far the tree descends: the simple editor only shows `level = "simple"` parameters,
/// the advanced editor shows them all, except removed parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeLevel {
    Simple,
    Advanced,
}

/// Options of [`build_tree`]. By default: `theme` document, advanced level (everything).
#[derive(Clone, Copy, Debug)]
pub struct TreeOptions<'a> {
    pub document: &'a str,
    pub level: TreeLevel,
}

impl Default for TreeOptions<'_> {
    fn default() -> Self {
        Self {
            document: "theme",
            level: TreeLevel::Advanced,
        }
    }
}

/// A node of the editing tree, with its visible parameters and its child nodes.
#[derive(Clone, Debug)]
pub struct TreeNode<'a> {
    pub id: &'a str,
    pub label: &'a str,
    pub facet: &'a str,
    /// The labels from the root to this node (the breadcrumb).
    pub path: Vec<&'a str>,
    pub toggle: Option<&'a str>,
    pub link: Option<&'a str>,
    pub compose: Option<Compose>,
    pub nodes: Vec<TreeNode<'a>>,
    pub params: Vec<&'a Param>,
}

/// A display root of the tree.
#[derive(Clone, Debug)]
pub struct TreeRoot<'a> {
    pub id: &'a str,
    pub label: &'a str,
    pub path: Vec<&'a str>,
    pub nodes: Vec<TreeNode<'a>>,
    /// The parameters lifted from a flattened anchor node (see [`build_tree`]).
    pub params: Vec<&'a Param>,
}

/// The direct children of a node (one id segment lower): nodes sorted by canonical facet
/// then by id, parameters in declaration order.
fn direct_children<'a>(registry: &'a Registry, node_id: &str) -> (Vec<&'a Node>, Vec<&'a Param>) {
    let prefix = format!("{node_id}.");
    let is_direct_child = |id: &str| {
        id.strip_prefix(prefix.as_str())
            .is_some_and(|rest| !rest.contains('.'))
    };
    let nodes: Vec<&Node> = registry
        .nodes()
        .iter()
        .filter(|node| is_direct_child(&node.id))
        .collect();
    // `modules.<type>.icon` is a free icon (a setting) with a setting named under it, its `.pack`:
    // the node has no id of its own to hang it from, so the pack is listed beside the icon.
    let under_a_setting = |id: &str| {
        id.strip_prefix(prefix.as_str())
            .and_then(|rest| rest.split_once('.'))
            .is_some_and(|(setting, deeper)| {
                !deeper.contains('.') && registry.param(&format!("{prefix}{setting}")).is_some()
            })
    };
    let params = registry
        .params()
        .iter()
        .filter(|param| is_direct_child(&param.id) || under_a_setting(&param.id))
        .collect();
    (sort_by_facet(registry, nodes), params)
}

fn sort_by_facet<'a>(registry: &Registry, mut nodes: Vec<&'a Node>) -> Vec<&'a Node> {
    let rank = |facet: &str| {
        registry
            .facets()
            .iter()
            .position(|candidate| candidate == facet)
            .map_or(-1, |position| position as isize)
    };
    nodes.sort_by(|left, right| {
        rank(&left.facet)
            .cmp(&rank(&right.facet))
            .then_with(|| left.id.cmp(&right.id))
    });
    nodes
}

/// Builds the editing tree of a document (`theme`, `config` or `effect`) at a given level.
///
/// Roots follow `order`; under each, the nodes whose `parent` names that root, then
/// recursively their direct children. A node with no visible parameter in its whole subtree
/// is pruned.
///
/// A domain sometimes needs a real node to anchor its root (`surfaces`, `effects`,
/// `shell`): this anchor node is flattened into the root, its children and parameters lifted one
/// level, when it is the only head node of its root or its label repeats that of the
/// root, and it carries no `when`, `toggle`, `link` or `compose` (bug 2).
///
/// A `derived` param is never listed: its value is computed from other
/// settings, which are the ones to edit. It still resolves and the host still reads it; only the lists
/// built on this tree (All settings, Every value, their counts and filters, Go to) leave it out.
pub fn build_tree<'a>(registry: &'a Registry, options: TreeOptions<'_>) -> Vec<TreeRoot<'a>> {
    let visible = |param: &Param| {
        (if options.document == "theme" {
            param.in_theme_editor()
        } else {
            param.document == options.document
        }) && !param.derived
            && (options.level != TreeLevel::Simple || param.level == "simple")
    };

    fn build_node<'a>(
        registry: &'a Registry,
        node: &'a Node,
        ancestor_path: &[&'a str],
        visible: &dyn Fn(&Param) -> bool,
    ) -> Option<TreeNode<'a>> {
        let mut path = ancestor_path.to_vec();
        path.push(node.label.as_str());
        let (child_nodes, child_params) = direct_children(registry, &node.id);
        let children: Vec<TreeNode<'a>> = child_nodes
            .into_iter()
            .filter_map(|child| build_node(registry, child, &path, visible))
            .collect();
        let params: Vec<&Param> = child_params
            .into_iter()
            .filter(|param| visible(param))
            .collect();
        if children.is_empty() && params.is_empty() {
            return None;
        }
        Some(TreeNode {
            id: &node.id,
            label: &node.label,
            facet: &node.facet,
            path,
            toggle: non_empty(&node.toggle),
            link: non_empty(&node.link),
            compose: node.compose,
            nodes: children,
            params,
        })
    }

    let is_pure_anchor = |node: &Node, root_label: &str, sibling_count: usize| {
        if non_empty(&node.when).is_some()
            || non_empty(&node.toggle).is_some()
            || non_empty(&node.link).is_some()
            || node.compose.is_some()
        {
            return false;
        }
        sibling_count == 1 || node.label == root_label
    };

    let mut roots: Vec<&crate::registry::Root> = registry.roots().iter().collect();
    roots.sort_by_key(|root| root.order);
    roots
        .into_iter()
        .map(|root| {
            let declared_top = sort_by_facet(
                registry,
                registry
                    .nodes()
                    .iter()
                    .filter(|node| node.parent.as_deref() == Some(root.id.as_str()))
                    .collect(),
            );
            let mut hoisted_params: Vec<&Param> = Vec::new();
            let mut flattened_top: Vec<&Node> = Vec::new();
            for &node in &declared_top {
                if !is_pure_anchor(node, &root.label, declared_top.len()) {
                    flattened_top.push(node);
                    continue;
                }
                let (anchor_children, anchor_params) = direct_children(registry, &node.id);
                hoisted_params.extend(anchor_params.into_iter().filter(|param| visible(param)));
                flattened_top.extend(sort_by_facet(registry, anchor_children));
            }
            let root_path = [root.label.as_str()];
            TreeRoot {
                id: &root.id,
                label: &root.label,
                path: root_path.to_vec(),
                nodes: flattened_top
                    .into_iter()
                    .filter_map(|node| build_node(registry, node, &root_path, &visible))
                    .collect(),
                params: hoisted_params,
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Resolution
// ---------------------------------------------------------------------------------------------

/// The three inheritance states of a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InheritState {
    /// A local value is present.
    Overridden,
    /// No local value, the default is a pure alias.
    Inherited,
    /// No local value, the default is a literal.
    Default,
}

/// The result of [`resolve`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolved {
    pub value: String,
    pub state: InheritState,
    /// The id whose value is read when `state` is `Inherited`.
    pub source: Option<String>,
    /// The target when the local value is itself a `{id}` reference. `state`
    /// stays `Overridden`, and `value` is the resolved reference, not its text.
    pub linked_to: Option<String>,
    /// How many parameters (and linked nodes) inherit from this id.
    pub heirs: usize,
    /// How many of these heirs carry a local value.
    pub overridden_heirs: usize,
}

/// Resolves a parameter against the values of a document: effective value, inheritance state and
/// source.
pub fn resolve(registry: &Registry, values: &Values, id: &str) -> EngineResult<Resolved> {
    let param = registry
        .param(id)
        .ok_or_else(|| unknown_param("resolve", id))?;
    let alias = pure_alias(&param.default);
    let (state, source, linked_to, value) = if let Some(raw) = values.get(id) {
        match pure_alias(raw) {
            Some(raw_alias) => (
                InheritState::Overridden,
                None,
                Some(raw_alias.to_owned()),
                effective_value_of(registry, values, raw_alias)?,
            ),
            None => (InheritState::Overridden, None, None, raw.clone()),
        }
    } else if let Some(alias) = alias {
        (
            InheritState::Inherited,
            Some(alias.to_owned()),
            None,
            effective_value_of(registry, values, alias)?,
        )
    } else {
        (InheritState::Default, None, None, param.default.clone())
    };
    let heirs = registry.heirs_of(id);
    let overridden_heirs = heirs
        .iter()
        .filter(|heir| values.contains_key(heir.as_str()))
        .count();
    Ok(Resolved {
        value,
        state,
        source,
        linked_to,
        heirs: heirs.len(),
        overridden_heirs,
    })
}

// ---------------------------------------------------------------------------------------------
// Conditions `when`
// ---------------------------------------------------------------------------------------------

fn is_ident_char(character: char) -> bool {
    character.is_ascii_alphanumeric() || matches!(character, '_' | '.' | '-')
}

/// `^([\w.-]+)`: the leading identifier and the rest.
fn split_ident(text: &str) -> Option<(&str, &str)> {
    let end = text
        .find(|character: char| !is_ident_char(character))
        .unwrap_or(text.len());
    (end > 0).then(|| text.split_at(end))
}

/// The right-hand value of a `==` or a `!=`: `\s*(?!=)(.+)$` after the operator.
///
/// JS parity: the `(?!=)` assertion follows `\s*` and the regular expression engine can
/// backtrack. `a == =b` is therefore accepted (value `=b`) whereas `a ==b=` is not, and `a === b`
/// is not either. `.` does not cover line endings.
fn comparison_value(after_operator: &str) -> Option<String> {
    let tail = after_operator.trim_start_matches(is_js_space);
    if tail.is_empty() {
        return None;
    }
    let leading = &after_operator[..after_operator.len() - tail.len()];
    let captured: String = if tail.starts_with('=') {
        // Only backtracking over the last whitespace makes the assertion true.
        let last_space = leading.chars().next_back()?;
        let mut captured = String::new();
        captured.push(last_space);
        captured.push_str(tail);
        captured
    } else {
        tail.to_owned()
    };
    if captured.chars().any(is_line_terminator) {
        return None;
    }
    Some(js_trim(&captured).to_owned())
}

/// `text.split(/\s+or\s+/)`.
fn split_on_or(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut index = 0;
    while index < text.len() {
        let rest = &text[index..];
        let Some(first) = rest.chars().next() else {
            break;
        };
        if !is_js_space(first) {
            index += first.len_utf8();
            continue;
        }
        let after_space = rest.trim_start_matches(is_js_space);
        if let Some(after_or) = after_space.strip_prefix("or") {
            let after_separator = after_or.trim_start_matches(is_js_space);
            if after_separator.len() < after_or.len() {
                parts.push(&text[start..index]);
                start = text.len() - after_separator.len();
                index = start;
                continue;
            }
        }
        // A whitespace not followed by `or`: the whole run of whitespace has no effect.
        index += rest.len() - after_space.len();
    }
    parts.push(&text[start..]);
    parts
}

/// The reading of a parameter for [`evaluate_when`]: its current value, or `None` if it has
/// none (the JS then reads `undefined`).
pub type WhenLookup<'a> = dyn Fn(&str) -> EngineResult<Option<String>> + 'a;

/// Evaluates a `when` condition, in the exact grammar that `loof-registry/build.rs` validates:
/// `<id>`, `!<id>`, `<id> == v`, `<id> != v`, `<id> in [a, b]`, `<id> = v1 or v2 or …`. Nothing
/// else: any other form is an error.
///
/// JS parity: an absent value compares as the string `"undefined"` (`String(undefined)`).
pub fn evaluate_when(expr: &str, lookup: &WhenLookup<'_>) -> EngineResult<bool> {
    let trimmed = js_trim(expr);
    let read = |id: &str| lookup(id);
    let read_text = |id: &str| -> EngineResult<String> {
        Ok(read(id)?.unwrap_or_else(|| "undefined".to_owned()))
    };

    // `!<id>`
    if let Some(rest) = trimmed.strip_prefix('!') {
        let id = rest.trim_start_matches(is_js_space);
        if !id.is_empty() && id.chars().all(is_ident_char) {
            return Ok(!truthy(read(id)?.as_deref()));
        }
    }
    // `<id>`
    if !trimmed.is_empty() && trimmed.chars().all(is_ident_char) {
        return Ok(truthy(read(trimmed)?.as_deref()));
    }
    if let Some((id, rest)) = split_ident(trimmed) {
        let after_space = rest.trim_start_matches(is_js_space);
        // `<id> == v`
        if let Some(after) = after_space.strip_prefix("==")
            && let Some(value) = comparison_value(after)
        {
            return Ok(read_text(id)? == value);
        }
        // `<id> != v`
        if let Some(after) = after_space.strip_prefix("!=")
            && let Some(value) = comparison_value(after)
        {
            return Ok(read_text(id)? != value);
        }
        // `<id> in [a, b]`; for a set, whether it holds any of them.
        if rest.starts_with(is_js_space)
            && let Some(after_in) = after_space.strip_prefix("in")
            && after_in.starts_with(is_js_space)
            && let Some(list) = after_in
                .trim_start_matches(is_js_space)
                .strip_prefix('[')
                .and_then(|list| list.strip_suffix(']'))
            && !list.contains(']')
        {
            let current = read_text(id)?;
            return Ok(list
                .split(',')
                .map(js_trim)
                .filter(|option| !option.is_empty())
                .any(|option| {
                    option == current
                        || (current.contains(value_set::SEPARATOR)
                            && value_set::contains(&current, option))
                }));
        }
        // `<id> = v1 or v2 or …`
        if let Some(after) = after_space.strip_prefix('=')
            && !after.starts_with('=')
        {
            let value = after.trim_start_matches(is_js_space);
            if !value.is_empty() && !value.chars().any(is_line_terminator) {
                let current = read_text(id)?;
                return Ok(split_on_or(value)
                    .into_iter()
                    .map(js_trim)
                    .filter(|option| !option.is_empty())
                    .any(|option| option == current));
            }
        }
    }
    Err(EngineError::new(
        ErrorKind::UnsupportedWhen,
        format!("evaluateWhen: unsupported \"when\" expression: \"{expr}\""),
    ))
}

// ---------------------------------------------------------------------------------------------
// Widgets
// ---------------------------------------------------------------------------------------------

/// A choice of an `enum`/`material`: its value and its label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChoiceOption {
    pub value: String,
    pub label: String,
}

/// The widget descriptor of a parameter: what the view must display, never how.
#[derive(Clone, Debug, PartialEq)]
pub enum WidgetSpec {
    /// `widget = "custom:material-grid"` or `"custom:glass-preset-grid"`.
    Grid {
        widget: String,
        options: Vec<ChoiceOption>,
    },
    Color,
    Switch,
    Cards {
        options: Vec<ChoiceOption>,
    },
    Select {
        options: Vec<ChoiceOption>,
    },
    /// `kind = "set"`: every option may be chosen, `min_items` at least.
    Set {
        options: Vec<ChoiceOption>,
        min_items: u32,
    },
    Slider {
        min: Option<f64>,
        max: Option<f64>,
        step: Option<f64>,
        unit: Option<String>,
    },
    Text,
    List,
    Map,
    ModuleList,
    PinnedList,
}

impl WidgetSpec {}

fn label_for(param: &Param, value: &str) -> String {
    param
        .value_labels
        .as_ref()
        .and_then(|labels| labels.iter().find(|(key, _)| key == value))
        .map_or_else(|| value.to_owned(), |(_, label)| label.clone())
}

fn choice_options(param: &Param) -> Vec<ChoiceOption> {
    param
        .values
        .iter()
        .flatten()
        .map(|value| ChoiceOption {
            value: value.clone(),
            label: label_for(param, value),
        })
        .collect()
}

/// The widget of a parameter. `widget = "custom:<name>"` wins (the escape hatch,
/// today `custom:material-grid` and `custom:glass-preset-grid`); otherwise the `kind` alone
/// chooses, from the closed list [`WIDGET_KINDS`]. A closed choice of fewer than
/// [`CARDS_MAX_OPTIONS`] + 1 options is shown as cards, beyond that as a list; a `bool` stays a
/// toggle.
pub fn widget_for(param: &Param) -> EngineResult<WidgetSpec> {
    if matches!(
        param.widget.as_deref(),
        Some("custom:material-grid" | "custom:glass-preset-grid")
    ) {
        return Ok(WidgetSpec::Grid {
            widget: param.widget.clone().unwrap_or_default(),
            options: choice_options(param),
        });
    }
    Ok(match param.kind.as_str() {
        "color" => WidgetSpec::Color,
        "bool" => WidgetSpec::Switch,
        "enum" | "material" => {
            let options = choice_options(param);
            if !options.is_empty() && options.len() <= CARDS_MAX_OPTIONS {
                WidgetSpec::Cards { options }
            } else {
                WidgetSpec::Select { options }
            }
        }
        "set" => WidgetSpec::Set {
            options: choice_options(param),
            min_items: param.min_items.unwrap_or(0),
        },
        "length" | "number" | "integer" | "percent" | "duration" => WidgetSpec::Slider {
            min: param.min,
            max: param.max,
            step: param.step,
            unit: param.unit.clone(),
        },
        "easing" | "font" | "weight" | "text" | "shadow" | "border" | "string" => WidgetSpec::Text,
        "string_list" => WidgetSpec::List,
        "string_map" => WidgetSpec::Map,
        "module_list" => WidgetSpec::ModuleList,
        "pinned_list" => WidgetSpec::PinnedList,
        other => {
            return Err(EngineError::new(
                ErrorKind::UnsupportedKind,
                format!(
                    "widgetFor: unsupported kind \"{other}\" (param \"{}\")",
                    param.id
                ),
            ));
        }
    })
}

// ---------------------------------------------------------------------------------------------
// Writing values
// ---------------------------------------------------------------------------------------------

/// `12.5px` → `(12.5, "px")`, `0.5` → `(0.5, "")`: a number and its unit, `None` for anything else.
pub fn number_of(text: &str) -> Option<(f64, String)> {
    let text = text.trim();
    let end = text
        .char_indices()
        .find(|(index, c)| {
            !(c.is_ascii_digit() || *c == '.' || (*index == 0 && matches!(c, '-' | '+')))
        })
        .map_or(text.len(), |(index, _)| index);
    let (number, unit) = text.split_at(end);
    if !unit.chars().all(|c| c.is_ascii_alphabetic() || c == '%') {
        return None;
    }
    let value: f64 = number.parse().ok()?;
    value.is_finite().then(|| (value, unit.to_owned()))
}

/// Two values written as text are the same value: the same text, or the same number in the same unit
/// (`.08` and `0.08`, which a slider writes where a default says `.08`).
pub fn same_value(a: &str, b: &str) -> bool {
    a == b
        || match (number_of(a), number_of(b)) {
            (Some((x, unit_x)), Some((y, unit_y))) => unit_x == unit_y && (x - y).abs() < 1e-9,
            _ => false,
        }
}

/// Writes `raw` as a local override of `id`, normalized: if `raw` equals what `id`
/// would be worth without an override (its inherited value or its default, a number compared as a
/// number: `0.08` is `.08`), no override is written.
/// Going back to the inherited value removes the override instead of freezing a copy.
pub fn set_value(
    registry: &Registry,
    values: &Values,
    id: &str,
    raw: &str,
) -> EngineResult<Values> {
    if registry.param(id).is_none() {
        return Err(unknown_param("setValue", id));
    }
    let mut next = values.clone();
    next.remove(id);
    if same_value(&resolve(registry, &next, id)?.value, raw) {
        return Ok(next);
    }
    next.insert(id.to_owned(), raw.to_owned());
    Ok(next)
}

/// Removes the local override of `id`: back to inheritance or to the default.
pub fn reset(values: &Values, id: &str) -> Values {
    let mut next = values.clone();
    next.remove(id);
    next
}

// ---------------------------------------------------------------------------------------------
// Composites, node links
// ---------------------------------------------------------------------------------------------

// ---------------------------------------------------------------------------------------------
// Shape of a `compose`
// ---------------------------------------------------------------------------------------------

// ---------------------------------------------------------------------------------------------
// Node links
// ---------------------------------------------------------------------------------------------

// ---------------------------------------------------------------------------------------------
// Macros
// ---------------------------------------------------------------------------------------------

fn macro_named<'a>(
    registry: &'a Registry,
    macro_id: &str,
    function: &str,
) -> EngineResult<&'a Macro> {
    registry.macro_by_id(macro_id).ok_or_else(|| {
        EngineError::new(
            ErrorKind::UnknownMacro,
            format!("{function}: unknown macro \"{macro_id}\""),
        )
    })
}

/// Applies a named preset of a `preset` macro: writes each `[id, value]` pair it lists,
/// then the macro's selector parameter.
pub fn apply_preset(
    registry: &Registry,
    values: &Values,
    macro_id: &str,
    preset_value: &str,
) -> EngineResult<Values> {
    let macro_ = macro_named(registry, macro_id, "applyPreset")?;
    let preset = macro_
        .presets
        .iter()
        .find(|candidate| candidate.value == preset_value)
        .ok_or_else(|| {
            EngineError::new(
                ErrorKind::UnknownPreset,
                format!("applyPreset: unknown preset \"{preset_value}\" for macro \"{macro_id}\""),
            )
        })?;
    let mut next = values.clone();
    for (id, raw) in &preset.writes {
        next = set_value(registry, &next, id, raw)?;
    }
    set_value(registry, &next, &macro_.param, preset_value)
}

/// Rounds `value` to the parameter's `step` (when it declares one) and clamps it to its
/// `min`/`max`, the same increment and bounds contract as the core's validation at save time.
fn round_to_step_and_clamp(value: f64, param: Option<&Param>) -> f64 {
    let mut rounded = value;
    if let Some(step) = param.and_then(|param| param.step)
        && step > 0.0
    {
        rounded = js_round(value / step) * step;
    }
    // Removes the floating-point noise from the division then the multiplication
    // (9.999999999999998).
    rounded = js_round(rounded * 1e6) / 1e6;
    if let Some(min) = param.and_then(|param| param.min) {
        rounded = min.max(rounded);
    }
    if let Some(max) = param.and_then(|param| param.max) {
        rounded = max.min(rounded);
    }
    rounded
}

/// Applies a `kind = "scale"` macro: writes `raw_value`, a unitless number, on the macro's
/// driver, then each target at `raw_value × ratio`, each write keeping the unit of the driver's
/// default (`"8px"` gives `"px"`). Each value is rounded to the `step` of its own parameter and
/// clamped to its `min`/`max`.
pub fn apply_scale(
    registry: &Registry,
    values: &Values,
    macro_id: &str,
    raw_value: f64,
) -> EngineResult<Values> {
    let macro_ = macro_named(registry, macro_id, "applyScale")?;
    let driver = registry.param(&macro_.param).ok_or_else(|| {
        EngineError::new(
            ErrorKind::UnknownDriver,
            format!("applyScale: unknown driver param \"{}\"", macro_.param),
        )
    })?;
    // `String(driver.default).match(/[a-z%]+$/i)?.[0] || ''`
    let unit_start = driver
        .default
        .char_indices()
        .rev()
        .take_while(|(_, character)| character.is_ascii_alphabetic() || *character == '%')
        .last()
        .map_or(driver.default.len(), |(position, _)| position);
    let unit = &driver.default[unit_start..];
    let driver_value = round_to_step_and_clamp(raw_value, Some(driver));
    let mut next = set_value(
        registry,
        values,
        &macro_.param,
        &format!("{}{unit}", js_number_to_string(driver_value)),
    )?;
    for target in &macro_.targets {
        let target_value =
            round_to_step_and_clamp(raw_value * target.ratio, registry.param(&target.id));
        next = set_value(
            registry,
            &next,
            &target.id,
            &format!("{}{unit}", js_number_to_string(target_value)),
        )?;
    }
    Ok(next)
}

// ---------------------------------------------------------------------------------------------
// Advanced editor: cascade, origin, Link, Push
// ---------------------------------------------------------------------------------------------

/// A layer of the cascade (`{ label, values }` of the JS): a document whose values
/// stack up. The stack goes from the lowest priority to the highest; a later layer
/// wins. The caller builds it (which Theme is the base, which layers are
/// active and in what order): the engine knows neither a Theme library nor a composition.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layer {
    pub label: String,
    pub values: Values,
}

impl Layer {
    pub fn new(label: impl Into<String>, values: Values) -> Self {
        Self {
            label: label.into(),
            values,
        }
    }
}

/// An entry of the cascade trace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CascadeEntry {
    pub label: String,
    pub raw: String,
    pub value: String,
    pub winning: bool,
}

/// The cascade trace of `id` (the "Why?"): every place a value can come from, from the
/// lowest to the highest, the winner marked. The registry default always comes first, its alias
/// chain followed down to a literal (`"Default"`, or `"Default (via a → b)"`), then one
/// entry per layer that declares `id`.
pub fn cascade_of(
    registry: &Registry,
    layers: &[Layer],
    id: &str,
) -> EngineResult<Vec<CascadeEntry>> {
    if registry.param(id).is_none() {
        return Err(unknown_param("cascadeOf", id));
    }
    let mut entries = Vec::new();
    let mut chain = vec![id.to_owned()];
    let mut seen: HashSet<String> = HashSet::from([id.to_owned()]);
    let mut current = id.to_owned();
    loop {
        let param = registry.param(&current);
        let alias = param.and_then(|param| pure_alias(&param.default));
        let Some(alias) = alias else {
            // JS parity: an alias that targets an unknown parameter throws a `TypeError` in JS
            // (`param.default` on `undefined`); here, the same situation is an unknown
            // identifier error.
            let param = param.ok_or_else(|| unknown_param("cascadeOf", &current))?;
            let label = if chain.len() > 1 {
                format!("Default (via {})", chain[1..].join(" → "))
            } else {
                "Default".to_owned()
            };
            entries.push(CascadeEntry {
                label,
                raw: param.default.clone(),
                value: param.default.clone(),
                winning: false,
            });
            break;
        };
        if seen.contains(alias) {
            return Err(EngineError::new(
                ErrorKind::AliasCycle,
                format!("cascadeOf: alias cycle resolving \"{id}\""),
            ));
        }
        seen.insert(alias.to_owned());
        chain.push(alias.to_owned());
        current = alias.to_owned();
    }
    let mut merged = Values::new();
    for layer in layers {
        if let Some(raw) = layer.values.get(id) {
            let mut with_this = merged.clone();
            with_this.insert(id.to_owned(), raw.clone());
            let value = if pure_alias(raw).is_some() {
                effective_value_of(registry, &with_this, id)?
            } else {
                raw.clone()
            };
            entries.push(CascadeEntry {
                label: layer.label.clone(),
                raw: raw.clone(),
                value,
                winning: false,
            });
        }
        merged.extend(layer.values.iter().map(|(k, v)| (k.clone(), v.clone())));
    }
    if let Some(last) = entries.last_mut() {
        last.winning = true;
    }
    Ok(entries)
}

/// The origin label of the effective value of `id` (the origin badge of the advanced
/// editor): the highest layer that declares `id`, otherwise `"Inherited from <id>"` (pure alias
/// chain, no override) or `"Default"` (literal default, no override).
///
/// `values` is the already merged draft.
///
/// JS parity: if `values` carries `id` but no layer declares it, the resolved state is
/// `Overridden` and the label is `"Default"`.
pub fn origin_of(
    registry: &Registry,
    values: &Values,
    layers: &[Layer],
    id: &str,
) -> EngineResult<String> {
    if let Some(layer) = layers
        .iter()
        .rev()
        .find(|layer| layer.values.contains_key(id))
    {
        return Ok(layer.label.clone());
    }
    let resolved = resolve(registry, values, id)?;
    Ok(match (resolved.state, resolved.source) {
        (InheritState::Inherited, Some(source)) => format!("Inherited from {source}"),
        _ => "Default".to_owned(),
    })
}

/// Whether "Link to…" can replace the value of `id` with a `{target_id}` reference: same `kind` and
/// no cycle. The target's dependency chain (its default alias, or its own override when it is a
/// link) must never come back to `id`. A cycle that already exists elsewhere in the graph does not
/// block this link, only a cycle that this link would itself create.
pub fn can_link_to(registry: &Registry, values: &Values, id: &str, target_id: &str) -> bool {
    let (Some(source), Some(target)) = (registry.param(id), registry.param(target_id)) else {
        return false;
    };
    if id == target_id || source.kind != target.kind {
        return false;
    }
    let mut seen: HashSet<String> = HashSet::new();
    let mut current = target_id.to_owned();
    loop {
        if current == id {
            return false;
        }
        if !seen.insert(current.clone()) {
            return true;
        }
        let raw = values
            .get(&current)
            .map(String::as_str)
            .or_else(|| registry.param(&current).map(|param| param.default.as_str()));
        let Some(alias) = raw.and_then(pure_alias) else {
            return true;
        };
        current = alias.to_owned();
    }
}

/// The ids onto which "Push to…" can promote the value of `id`: the alias declared by
/// `id`'s default, then that of this id, and so on, the nearest first. Deliberately
/// reads the declared default of each link, never a transient override. Empty
/// when the default of `id` is a literal.
pub fn push_targets(registry: &Registry, id: &str) -> Vec<String> {
    let mut targets = Vec::new();
    let mut seen: HashSet<String> = HashSet::from([id.to_owned()]);
    let mut current = id.to_owned();
    loop {
        let alias = registry
            .param(&current)
            .and_then(|param| pure_alias(&param.default));
        let Some(alias) = alias else {
            return targets;
        };
        if seen.contains(alias) {
            return targets;
        }
        targets.push(alias.to_owned());
        seen.insert(alias.to_owned());
        current = alias.to_owned();
    }
}

/// An id whose value would visibly change on a "Push to…".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PushImpact {
    pub id: String,
    pub from: String,
    pub to: String,
}

/// All the ids whose value would visibly change if the effective value of `id` were
/// pushed onto `target_id` (the impact preview): each heir of `target_id`, direct or through
/// a `link` node, except `id` itself and except an heir that a closer override
/// protects (the recursion stops there too).
///
/// JS parity: `heirs_of` also includes `link` nodes, which `resolve` cannot resolve; a
/// node heir of `target_id` makes the call fail (no case today, `link`s target
/// nodes and `target_id` comes from [`push_targets`], hence from a parameter).
pub fn push_impact(
    registry: &Registry,
    values: &Values,
    id: &str,
    target_id: &str,
) -> EngineResult<Vec<PushImpact>> {
    fn visit(
        registry: &Registry,
        values: &Values,
        id: &str,
        new_value: &str,
        heir_id: &str,
        affected: &mut Vec<PushImpact>,
    ) -> EngineResult<()> {
        if heir_id == id {
            return Ok(());
        }
        let current = resolve(registry, values, heir_id)?;
        if current.state == InheritState::Overridden {
            return Ok(());
        }
        if current.value != new_value {
            affected.push(PushImpact {
                id: heir_id.to_owned(),
                from: current.value,
                to: new_value.to_owned(),
            });
        }
        for grand_heir in registry.heirs_of(heir_id) {
            visit(registry, values, id, new_value, grand_heir, affected)?;
        }
        Ok(())
    }

    let new_value = resolve(registry, values, id)?.value;
    let mut affected = Vec::new();
    for heir in registry.heirs_of(target_id) {
        visit(registry, values, id, &new_value, heir, &mut affected)?;
    }
    Ok(affected)
}

// ---------------------------------------------------------------------------------------------
// Compare matrix
// ---------------------------------------------------------------------------------------------

// ---------------------------------------------------------------------------------------------
// Search and TOML view
// ---------------------------------------------------------------------------------------------

/// A search query of the advanced editor, parsed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchQuery {
    /// `@modified`: only the `Overridden` rows.
    pub modified: bool,
    /// `@inherited`: only the rows that are NOT `Overridden`.
    pub inherited: bool,
    /// `@kind:<kind>`.
    pub kind: Option<String>,
    /// `@node:<prefix>`: the id equals the prefix or starts with `<prefix>.`.
    pub node: Option<String>,
    pub text: Vec<String>,
}

/// Parses a query into free text plus its recognized `@` filters. An unknown `@word` stays
/// free text: a literal "@" is never silently lost.
pub fn parse_search(query: &str) -> SearchQuery {
    let mut parsed = SearchQuery::default();
    for word in query.split(is_js_space).filter(|word| !word.is_empty()) {
        if word == "@modified" {
            parsed.modified = true;
        } else if word == "@inherited" {
            parsed.inherited = true;
        } else if let Some(kind) = word.strip_prefix("@kind:") {
            parsed.kind = Some(kind.to_owned());
        } else if let Some(node) = word.strip_prefix("@node:") {
            parsed.node = Some(node.to_owned());
        } else {
            parsed.text.push(word.to_owned());
        }
    }
    parsed
}

/// Whether `param`, in resolved state `state`, matches a parsed query: each declared filter
/// must hold, and each free word must appear (case-insensitive) in the id or the label.
///
/// JS parity: `@kind:` or `@node:` followed by nothing is the empty string, hence ignored (false in
/// JS).
pub fn matches_search(param: &Param, state: InheritState, parsed: &SearchQuery) -> bool {
    if parsed.modified && state != InheritState::Overridden {
        return false;
    }
    if parsed.inherited && state == InheritState::Overridden {
        return false;
    }
    if let Some(kind) = parsed.kind.as_deref().filter(|kind| !kind.is_empty())
        && param.kind != kind
    {
        return false;
    }
    if let Some(node) = parsed.node.as_deref().filter(|node| !node.is_empty())
        && param.id != node
        && !param
            .id
            .strip_prefix(node)
            .is_some_and(|rest| rest.starts_with('.'))
    {
        return false;
    }
    let haystack = format!("{} {}", param.id, param.label).to_lowercase();
    parsed
        .text
        .iter()
        .all(|word| haystack.contains(&word.to_lowercase()))
}

// ---------------------------------------------------------------------------------------------
// Draft: row states, undo
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_is_the_same_value_whatever_its_spelling_in_the_same_unit() {
        assert!(same_value(".08", "0.08"));
        assert!(same_value("8px", "8.0px"));
        assert!(same_value("1", "1"));
        assert!(same_value("#fff", "#fff"));
        assert!(!same_value("0.08", "0.09"));
        assert!(!same_value("8px", "8"), "the unit is part of the value");
        assert!(!same_value("#fff", "#FFF"), "a color is compared as text");
        assert!(!same_value("{shape.radius-lg}", "8px"));
    }

    fn lookup_of(
        pairs: &[(&'static str, &'static str)],
    ) -> impl Fn(&str) -> EngineResult<Option<String>> {
        let table: BTreeMap<String, String> = pairs
            .iter()
            .map(|(id, value)| ((*id).to_owned(), (*value).to_owned()))
            .collect();
        move |id| Ok(table.get(id).cloned())
    }

    #[test]
    fn js_round_rounds_half_towards_positive_infinity() {
        assert_eq!(js_round(2.5), 3.0);
        assert_eq!(js_round(-2.5), -2.0);
        assert_eq!(js_round(9.375), 9.0);
        assert_eq!(js_round(37.5), 38.0);
        assert_eq!(js_round(-0.4), -0.0);
    }

    #[test]
    fn js_number_to_string_follows_the_js_notation() {
        assert_eq!(js_number_to_string(16.0), "16");
        assert_eq!(js_number_to_string(0.06), "0.06");
        assert_eq!(js_number_to_string(-0.0), "0");
        assert_eq!(js_number_to_string(1e21), "1e+21");
        assert_eq!(js_number_to_string(1.5e-7), "1.5e-7");
        assert_eq!(js_number_to_string(123456789012.0), "123456789012");
    }

    #[test]
    fn split_on_or_follows_the_js_regex_split() {
        assert_eq!(split_on_or("left or right"), ["left", "right"]);
        assert_eq!(split_on_or("a  or	b or c"), ["a", "b", "c"]);
        assert_eq!(split_on_or("x or or y"), ["x", "or y"]);
        assert_eq!(split_on_or("order"), ["order"]);
        assert_eq!(split_on_or("a orb"), ["a orb"]);
    }

    #[test]
    fn evaluate_when_reproduces_the_regex_backtracking_quirks() {
        let lookup = lookup_of(&[("a", "=b"), ("n", "x")]);
        // `\s*(?!=)` backtracks over a whitespace: `a == =b` is accepted, value `=b`.
        assert_eq!(evaluate_when("a == =b", &lookup), Ok(true));
        // Without whitespace, `==b` followed by a `=` is not a comparison.
        assert!(evaluate_when("a ===b", &lookup).is_err());
        assert!(evaluate_when("a === b", &lookup).is_err());
        assert!(evaluate_when("a !== b", &lookup).is_err());
        // An absent value compares as `undefined`.
        assert_eq!(evaluate_when("missing == undefined", &lookup), Ok(true));
        assert_eq!(evaluate_when("missing", &lookup), Ok(false));
        assert_eq!(evaluate_when("!missing", &lookup), Ok(true));
        // The `=` form accepts various whitespace and ignores empty options.
        assert_eq!(evaluate_when("n = x or  or y", &lookup), Ok(true));
        assert_eq!(evaluate_when("  n   in [ x ,y ]  ", &lookup), Ok(true));
        assert!(evaluate_when("n in x", &lookup).is_err());
        assert!(evaluate_when("", &lookup).is_err());
    }
}
