//! Raw TOML shapes of `registry/*.toml`, shared by `build.rs` and the tests of the build logic.

use std::collections::BTreeMap;

#[derive(serde::Deserialize, Default)]
pub struct RawFile {
    #[allow(dead_code)]
    pub schema: Option<u32>,
    #[allow(dead_code)]
    pub domain: Option<String>,
    #[serde(default, rename = "node")]
    pub nodes: Vec<RawNode>,
    #[serde(default, rename = "param")]
    pub params: Vec<RawParam>,
    #[serde(default, rename = "root")]
    pub roots: Vec<RawRoot>,
    #[serde(default, rename = "macro")]
    pub macros: Vec<RawMacro>,
    #[serde(default)]
    pub facets: Vec<String>,
}

#[derive(serde::Deserialize, Clone, Default)]
pub struct RawNode {
    pub id: String,
    pub label: String,
    pub facet: String,
    pub parent: Option<String>,
    pub link: Option<String>,
    pub toggle: Option<String>,
    pub compose: Option<String>,
    pub when: Option<String>,
    /// User-facing purpose, for a Modules catalog card.
    pub description: Option<String>,
    /// Surface-kind restriction: `"bar"` | `"dock"` | `"bar,dock"`.
    pub applies_to: Option<String>,
    /// A `modules.<type>` node's real Module type name, when it differs from its id segment
    /// (e.g. `modules.tray` / `key = "systray"`).
    pub key: Option<String>,
    /// The funnel inspector's short list (Carve): ordered param ids, at most
    /// `SUMMARY_MAX`, simple Theme params under this node or `palette.*`. See `check_summaries`.
    #[serde(default)]
    pub summary: Vec<String>,
    /// The states of this part (`attention`), each with the sentence Carve says and its own short
    /// list. `Rest` is implicit and never declared.
    #[serde(default)]
    pub states: Vec<RawState>,
    /// English synonyms the Theme search matches besides the label (`corners` for a radius).
    #[serde(default)]
    pub search_terms: Vec<String>,
    /// Set by the variation template, never written in a TOML file: the root node
    /// this node was generated from.
    #[serde(skip)]
    pub generated_from: Option<String>,
    /// Set by the variation template, never written in a TOML file: the object it was generated
    /// for (`bar`, `dock`, `surfaces`).
    #[serde(skip)]
    pub object: Option<String>,
    /// Set by the type axis of the template, never written in a TOML file: the module type
    /// (`cpu`) the node was generated for from the `modules.common` base.
    #[serde(skip)]
    pub module_type: Option<String>,
}

/// One state of a part (`Node.states`).
#[derive(serde::Deserialize, Clone, Default)]
pub struct RawState {
    pub id: String,
    pub label: String,
    /// The sentence Carve says in that state (`In Attention, the icon calls in the Attention color, …`).
    pub phrase: String,
    /// The settings the state consumes, shown as rows (same rules as `RawNode::summary`).
    #[serde(default)]
    pub summary: Vec<String>,
}

#[derive(serde::Deserialize, Clone, Default)]
pub struct RawParam {
    pub id: String,
    pub kind: String,
    pub default: String,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub step: Option<f64>,
    pub unit: Option<String>,
    pub level: String,
    pub document: String,
    pub label: String,
    pub description: Option<String>,
    /// Closes the value shape for `kind = "enum"` params whose payload isn't a bare string — see
    /// the `kind` → `loof_style::Kind` table in `loof-registry/src/lib.rs`.
    pub value_type: Option<String>,
    pub widget: Option<String>,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub consumers: Vec<String>,
    #[serde(default)]
    pub derived: bool,
    pub status: Option<String>,
    pub unused: Option<String>,
    pub values: Option<Vec<String>>,
    pub value_labels: Option<BTreeMap<String, String>>,
    /// `kind = "set"` only: the fewest values the set may hold.
    pub min_items: Option<u32>,
    pub references: Option<Vec<String>>,
    pub when: Option<String>,
    /// Whether this param is offered as a foundation reference source: an Effect parameter of a
    /// compatible `effect_kind`/`kind` may point at it. Replaces
    /// the pre-registry schema's `reference_sources` list — a declared property on the source
    /// param itself, not a name list kept elsewhere.
    #[serde(default)]
    pub reference: bool,
    /// The Effect parameter kind this Theme param is compatible with, when it differs from a bare
    /// mapping off `kind` (e.g. several `length` params are actually a `radius`, `blur` or
    /// `border_width` for Effect purposes). Closed list `KNOWN_EFFECT_KINDS`, mirrors
    /// `loof_core::effects::ParameterKind`.
    #[serde(default)]
    pub effect_kind: Option<String>,
    /// `document = "config"` only: real name/path in `gloof.toml`.
    pub key: Option<String>,
    /// Surface-kind restriction: `"bar"` | `"dock"` | `"bar,dock"`.
    pub applies_to: Option<String>,
    /// `document = "config"` only: `false` = restart required.
    pub live: Option<bool>,
    /// Maximum Unicode characters per value or literal.
    pub max_length: Option<u32>,
    /// `integer`/`number` params only: the slider's track ends here instead of at `max`, for a
    /// range of validation far wider than the useful one (`0..60000` ms for a default of 800).
    /// The field still accepts everything up to `max`.
    pub slider_max: Option<f64>,
    /// With `slider_max`: the step of the slider's track (the field keeps `step`).
    pub slider_step: Option<f64>,
    /// Optional built-in long-form copy per `values` entry.
    pub value_descriptions: Option<BTreeMap<String, String>>,
    /// `modules.<type>.*` config params only: title of the Settings section the option is shown
    /// in. See `check_groups`.
    pub group: Option<String>,
    /// English synonyms the Theme search matches besides the label (`transparency` for an
    /// opacity). Carried by the variations the template generates from this param.
    #[serde(default)]
    pub search_terms: Vec<String>,
    /// `value_type = "icon-key"` only: the words that find the icons a module can wear, the
    /// source of the icon modal's `Suggested for <Module>`. Lowercase, one word each.
    #[serde(default)]
    pub keywords: Vec<String>,

    // ── Variation template ────────────────────────────────────────────
    /// The objects this root parameter exists in (`["bar", "dock"]`). With two or more, `build.rs`
    /// generates one variation per object, aliased on this root. With a single one, nothing is
    /// generated (a single-object root is edited directly) and the list only records the object.
    pub objects: Option<Vec<String>>,
    /// The leading id segment(s) of this root that each object replaces instead of being put in
    /// front of the id: `object_base = "shell"` turns `shell.background.color` into
    /// `bar.background.color`; without it `modules.tray.size` becomes `bar.modules.tray.size`.
    pub object_base: Option<String>,
    /// A default per object, replacing the alias on the root (`{ dock = "32px" }`), so a migration
    /// to the template changes no rendering when Bar and Dock used to differ.
    pub object_defaults: Option<BTreeMap<String, String>>,
    /// Former names per object (CSS custom properties, former ids), carried by the variation.
    pub object_aliases: Option<BTreeMap<String, Vec<String>>>,
    /// `loof-style` slices reading the variation of an object, replacing the object's own slice.
    pub object_consumers: Option<BTreeMap<String, Vec<String>>>,
    /// The module types this base parameter exists in (`["cpu", "ram"]`): `build.rs` generates
    /// `modules.<type>.<rest>` from a base `modules.common.<rest>` for each of them, aliased on the
    /// base. Not combinable with `objects`.
    pub types: Option<Vec<String>>,
    /// Set by the variation template, never written in a TOML file: the root parameter this
    /// parameter was generated from.
    #[serde(skip)]
    pub generated_from: Option<String>,
    /// Set by the variation template, never written in a TOML file: the object it was generated
    /// for.
    #[serde(skip)]
    pub object: Option<String>,
    /// Set by the type axis, never written in a TOML file: the module type it was generated for.
    #[serde(skip)]
    pub module_type: Option<String>,
}

#[derive(serde::Deserialize)]
pub struct RawRoot {
    pub id: String,
    pub label: String,
    pub order: u32,
}

#[derive(serde::Deserialize)]
pub struct RawMacro {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub description: Option<String>,
    pub param: String,
    #[serde(default, rename = "preset")]
    pub presets: Vec<RawPreset>,
    /// `kind = "scale"` only: ids the driver param (`param`) scales proportionally.
    #[serde(default)]
    pub targets: Vec<String>,
    /// `kind = "scale"` only, optional: an explicit ratio per target id, overriding the default
    /// "rule" (that target's own registry default ÷ the driver's) — a hand-declared number when
    /// the natural default-ratio would be wrong or undefined (e.g. a target defaulting to `0`).
    #[serde(default)]
    pub ratios: BTreeMap<String, String>,
}

#[derive(serde::Deserialize)]
pub struct RawPreset {
    pub value: String,
    pub label: String,
    #[serde(default)]
    pub writes: BTreeMap<String, String>,
}
