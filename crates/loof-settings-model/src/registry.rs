//! Canonical registry as the core sends it to Settings (`SettingsSnapshot.registry`).
//!
//! Owned, deserializable types, a mirror of the JSON produced by
//! `loof_registry::Registry::to_json()` (then extended by the core with the installed Modules). The
//! static tables of `loof-registry` are `Serialize` only and `&'static`: Settings, which
//! receives the registry over the network, needs its own representation.
//!
//! Unlike `theme-engine.js`, which rebuilds an index by id on every call, the registry
//! builds its indexes once (id to position, heirs of each id) at deserialization.
//! The observable result is the same.

use std::collections::HashMap;

use serde::Deserialize;

/// Scope of a `compose` node: four sides or four corners, edited as a block.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Compose {
    Sides,
    Corners,
}

impl Compose {
    /// The JSON name (`"sides"` / `"corners"`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sides => "sides",
            Self::Corners => "corners",
        }
    }
}

/// A declared parameter. Fields absent from the JSON take their default value: hand-written
/// test registries only declare some of them.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Param {
    pub id: String,
    /// Storage key (`config` document), if it differs from the last segment of the id.
    pub key: Option<String>,
    /// `color`, `length`, `enum`, `bool`, `module_list`, etc. Open string: an unknown type is
    /// flagged by `widget_for`, not by deserialization.
    pub kind: String,
    pub label: String,
    pub description: Option<String>,
    /// Literal, or pure alias `"{other.id}"`, or composite expression (`calc({a} + {b})`).
    pub default: String,
    /// `theme` or `config`.
    pub document: String,
    /// `simple` or `advanced`.
    pub level: String,
    /// `active` or `orphan`.
    pub status: String,
    /// Read-only: computed from other parameters.
    pub derived: bool,
    pub when: Option<String>,
    /// `custom:<name>` for a dedicated widget, `visual` for a visual configuration editor.
    pub widget: Option<String>,
    pub values: Option<Vec<String>>,
    /// Foundation ids offered first when picking a value for this parameter (the shape radius steps
    /// a Bar corner can follow, for example).
    pub references: Option<Vec<String>>,
    pub value_labels: Option<Vec<(String, String)>>,
    /// `kind = "set"` only: the fewest values the set may hold.
    pub min_items: Option<u32>,
    pub value_descriptions: Option<Vec<(String, String)>>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub step: Option<f64>,
    pub unit: Option<String>,
    pub max_length: Option<u32>,
    /// Where a slider's track ends when that is before `max` (the validation bound).
    pub slider_max: Option<f64>,
    /// The step of the slider's track when it differs from `step`.
    pub slider_step: Option<f64>,
    pub applies_to: Option<String>,
    /// `Some(false)`: the change requires a shell restart.
    pub live: Option<bool>,
    /// Old names (inherited CSS properties, `--primary-500`): used by the palette generator,
    /// which writes by CSS name and must find the canonical id again.
    pub aliases: Vec<String>,
    /// The slices that read the parameter directly (`bar`, `dock`, `popup`, `material`). Empty when
    /// only its heirs read it.
    pub consumers: Vec<String>,
    /// Theme parameter that a compatible Effect parameter can reference (`{ "theme":
    /// "--token" }`): the core only accepts a reference to these parameters.
    pub reference: bool,
    /// The Effect parameter `kind` (`radius`, `blur`, `material_opacity`…) that this Theme
    /// parameter feeds, when it differs from what `kind` alone gives.
    pub effect_kind: Option<String>,
    /// A Module option's section title in Settings (`Listing`, `Unpinning`); `None` keeps it in
    /// the leading "Options" section.
    pub group: Option<String>,
    /// Variation template, on the **root**: the objects where the parameter exists
    /// (`["bar", "dock"]`). With two or more objects, the registry generated one variation per
    /// object; with only one, nothing is generated and the root is edited directly.
    /// Empty elsewhere.
    pub objects: Vec<String>,
    /// Template, on the root: the default of a variation when it is not the pure alias of the
    /// root (`[("dock", "32px")]`).
    pub object_defaults: Option<Vec<(String, String)>>,
    /// Marker of a generated variation: the root it comes from. `None` for a declared
    /// parameter. This is what allows displaying variations on demand.
    pub generated_from: Option<String>,
    /// The object (`bar`, `dock`, `surfaces`) of a generated variation.
    pub object: Option<String>,
    /// Type axis of the template (the `chip` part), on a **base** `modules.common.<rest>`:
    /// the module types the parameter exists in. The registry generated `modules.<type>.<rest>` for
    /// each, aliased on the base. Empty elsewhere.
    pub types: Vec<String>,
    /// The module type (`cpu`) of a parameter generated from the base; `None` for a declared
    /// parameter or an object variation.
    pub module_type: Option<String>,
    /// English synonyms the Theme search matches besides the label (`transparency` for an
    /// opacity). Empty when the param declares none.
    pub search_terms: Vec<String>,
    /// `modules.<type>.icon` only: the words that find the icons the module can wear.
    pub keywords: Vec<String>,
}

impl Param {
    /// A setting the Theme editor lists and edits: a Theme setting outside the Effects. A Theme
    /// carries its Effects' settings too (`effects.<id>.*`), but the Effects pages still
    /// edit them until they become rows of the Theme.
    pub fn in_theme_editor(&self) -> bool {
        self.document == "theme" && !self.id.starts_with("effects.")
    }
}

/// A state of a part (`attention` on `dock.items`), after the implicit `Rest`.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct NodeState {
    /// Key of the state, lowercase: what a selection descends into.
    pub id: String,
    pub label: String,
    /// The sentence Carve says in that state (`In Attention, the icon calls in the Attention color, …`).
    pub phrase: String,
    /// The settings the state consumes, shown as rows (same rules as [`Node::summary`]).
    pub summary: Vec<String>,
}

/// A node of the places tree.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Node {
    pub id: String,
    pub key: Option<String>,
    pub label: String,
    pub description: Option<String>,
    pub facet: String,
    /// Display root to which the node attaches.
    pub parent: Option<String>,
    /// Node from which this one inherits as a whole.
    pub link: Option<String>,
    /// Boolean parameter that conditions all descendants.
    pub toggle: Option<String>,
    pub compose: Option<Compose>,
    pub when: Option<String>,
    pub applies_to: Option<String>,
    /// Marker of a node generated by the variation template: the root node it comes from (its
    /// `link`). `None` for a declared node.
    pub generated_from: Option<String>,
    /// The object for which the node was generated.
    pub object: Option<String>,
    /// The module type (`cpu`) the node was generated for from the `modules.common` base.
    pub module_type: Option<String>,
    /// The short list Carve's funnel inspector shows for this node: ordered ids of simple
    /// Theme params under the node, or `palette.*`, at most 8. Empty when the node declares none.
    pub summary: Vec<String>,
    /// The states of the part, after the implicit `Rest`. Empty for a part without states.
    pub states: Vec<NodeState>,
    /// English synonyms the Theme search matches besides the label (`taskbar` for the Dock).
    pub search_terms: Vec<String>,
}

/// A display root (Foundations, Shared background, Objects, Popups, Theme details).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Root {
    pub id: String,
    pub label: String,
    pub order: i64,
}

/// A named value of a `preset` macro and the parameters it writes.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Preset {
    pub value: String,
    pub label: String,
    pub writes: Vec<(String, String)>,
}

/// A parameter scaled by a `scale` macro.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ScaleTarget {
    pub id: String,
    pub ratio: f64,
}

/// A generator macro: `preset` (named recipes) or `scale` (a driver and its targets).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Macro {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub description: Option<String>,
    /// The selector (`preset`) or driver (`scale`) parameter.
    pub param: String,
    pub presets: Vec<Preset>,
    pub targets: Vec<ScaleTarget>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawRegistry {
    facets: Vec<String>,
    macros: Vec<Macro>,
    nodes: Vec<Node>,
    params: Vec<Param>,
    roots: Vec<Root>,
}

/// The merged, indexed registry.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(from = "RawRegistry")]
pub struct Registry {
    facets: Vec<String>,
    macros: Vec<Macro>,
    nodes: Vec<Node>,
    params: Vec<Param>,
    roots: Vec<Root>,
    param_index: HashMap<String, usize>,
    node_index: HashMap<String, usize>,
    /// For each id, the heirs: parameters whose default is the pure alias of this id (declaration
    /// order), then nodes whose `link` is this id (declaration order).
    heirs: HashMap<String, Vec<String>>,
}

impl From<RawRegistry> for Registry {
    fn from(raw: RawRegistry) -> Self {
        let mut param_index = HashMap::with_capacity(raw.params.len());
        for (position, param) in raw.params.iter().enumerate() {
            // Like the JS `indexById`: in case of a duplicate, the last declaration wins.
            param_index.insert(param.id.clone(), position);
        }
        let mut node_index = HashMap::with_capacity(raw.nodes.len());
        for (position, node) in raw.nodes.iter().enumerate() {
            node_index.insert(node.id.clone(), position);
        }
        let mut heirs: HashMap<String, Vec<String>> = HashMap::new();
        for param in &raw.params {
            if let Some(alias) = pure_alias(&param.default) {
                heirs
                    .entry(alias.to_owned())
                    .or_default()
                    .push(param.id.clone());
            }
        }
        for node in &raw.nodes {
            if let Some(link) = &node.link {
                heirs.entry(link.clone()).or_default().push(node.id.clone());
            }
        }
        Self {
            facets: raw.facets,
            macros: raw.macros,
            nodes: raw.nodes,
            params: raw.params,
            roots: raw.roots,
            param_index,
            node_index,
            heirs,
        }
    }
}

impl Registry {
    /// Reads the registry from the JSON received from the core.
    pub fn from_value(value: &serde_json::Value) -> Result<Self, serde_json::Error> {
        Self::deserialize(value)
    }

    /// Reads the registry from a JSON text.
    pub fn from_json_str(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(text)
    }

    pub fn facets(&self) -> &[String] {
        &self.facets
    }

    pub fn macros(&self) -> &[Macro] {
        &self.macros
    }

    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    pub fn params(&self) -> &[Param] {
        &self.params
    }

    pub fn roots(&self) -> &[Root] {
        &self.roots
    }

    pub fn param(&self, id: &str) -> Option<&Param> {
        self.param_index
            .get(id)
            .map(|&position| &self.params[position])
    }

    pub fn node(&self, id: &str) -> Option<&Node> {
        self.node_index
            .get(id)
            .map(|&position| &self.nodes[position])
    }

    pub fn macro_by_id(&self, id: &str) -> Option<&Macro> {
        self.macros.iter().find(|candidate| candidate.id == id)
    }

    /// The ids that inherit from `id`: parameters by pure alias, then nodes by `link`
    /// (`heirsOf`, mirror of `Registry::heirs`).
    pub fn heirs_of(&self, id: &str) -> &[String] {
        self.heirs.get(id).map_or(&[], Vec::as_slice)
    }

    /// The id that `id` inherits from: pure alias of a parameter's default, or `link` of a node
    /// (`inheritsFrom`, mirror of `Registry::inherits_from` on the Rust side).
    pub fn inherits_from(&self, id: &str) -> Option<&str> {
        if let Some(param) = self.param(id) {
            return pure_alias(&param.default);
        }
        self.node(id).and_then(|node| node.link.as_deref())
    }
}

/// The id targeted by a pure alias (`"{other.id}"`, with no text around it), or `None` for a
/// literal or a composite expression (`calc({a} + {b})`, `var({x}, #fff)`). Exact equivalent of
/// `/^\{([^{}]+)\}$/`.
pub fn pure_alias(raw: &str) -> Option<&str> {
    let inner = raw.strip_prefix('{')?.strip_suffix('}')?;
    if inner.is_empty() || inner.contains(['{', '}']) {
        return None;
    }
    Some(inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pure_alias_matches_the_js_regex() {
        assert_eq!(pure_alias("{a.b}"), Some("a.b"));
        assert_eq!(pure_alias("{a}b"), None);
        assert_eq!(pure_alias("calc({a} + {b})"), None);
        assert_eq!(pure_alias("{}"), None);
        assert_eq!(pure_alias("{a{b}"), None);
        assert_eq!(pure_alias("{a}}"), None);
        assert_eq!(pure_alias("10px"), None);
        // `{x}\n`: the JS `$` without the `m` flag only accepts the end of the string.
        assert_eq!(pure_alias("{x}\n"), None);
    }
}
