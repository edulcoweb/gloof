//! Canonical parameter registry: every public Theme/config parameter, declared once
//! under `registry/*.toml` and compiled by `build.rs` into the static tables below. No TOML
//! parsing at run time: reading an undeclared parameter is a compile error, not a panic.

#[cfg(feature = "json")]
use serde::Serialize;

#[cfg(feature = "json")]
mod schema;

pub mod value_set;

mod generated {
    use super::{
        Compose, Document, Facet, Kind, Level, Macro, Node, NodeState, Param, Preset, Root,
        ScaleTarget, Status,
    };

    include!(concat!(env!("OUT_DIR"), "/registry.rs"));
}

/// Declared type of a parameter's value.
///
/// `kind` → `loof_style::Kind` (established while extracting the Effects
/// domain and closing the enum value shapes below). Every renderer-consumed param's `kind` should
/// map to exactly the `loof_style::Kind` its `consumers` slice actually reads; `value_type` closes
/// the gap for enums whose payload isn't a bare string. (The two mismatches the first extraction
/// flagged were the
/// Surface animation parameters, which left the Theme for the Effect `gloof-surface-motion`.
///
/// | registry `Kind`      | `loof_style::Kind`                              | `value_type` (when `kind = "enum"`) |
/// |-----------------------|-------------------------------------------------|--------------------------------------|
/// | `Color`               | `Color`, or `AutoColor` with `value_type = "auto-color"` (a colour or the word `auto`) | `auto-color` on a `color` |
/// | `Length`               | `Length`                                         | —                                    |
/// | `Number`               | `Number`                                         | —                                    |
/// | `Percent`              | `Number` (percent is a display unit, not a type) | —                                    |
/// | `Duration`             | `Duration`                                       | —                                    |
/// | `Easing`               | `Easing`                                         | —                                    |
/// | `Bool`                 | `Number` (`0`/`1`, `loof-style` has no bool)     | —                                    |
/// | `Enum` (`kind = "enum"`) | `GlassMotionPattern` / `GlassMotionTarget` / `PopupMotion` / `PopupOrigin` / `PopupEasing` / `DockExtent` / `UnpinAnimation` / `UngroupAnimation` / `LaunchAnimation` / `FocusAnimation` / `CloseAnimation` / `AttentionAnimation` / `DockLiquid` / `FollowAnimation` / `MagnificationAnimation` / `DragAnimation` / `IconPack`, or a bare CSS string (easing names, presets, Material already has its own `kind = "material"`) | `glass-motion-pattern`/`glass-motion-target`/`popup-motion`/`popup-origin`/`popup-easing`/`dock-extent`/`unpin-animation`/`ungroup-animation`/`launch-animation`/`focus-animation`/`close-animation`/`attention-animation`/`follow-animation`/`magnification-animation`/`drag-animation`/`icon-pack` when the payload isn't a bare string; `None` otherwise |
/// | `Set` (`kind = "set"`) | `GlassMotionPattern` (a set of patterns)         | `glass-motion-pattern`, the type of its elements |
/// | `Material`             | `Material`                                       | —                                    |
/// | `Shadow`               | `Shadow`                                         | —                                    |
/// | `Border`               | `Border`                                         | —                                    |
/// | `Font`, `Weight`, `Text` | not yet read by `loof-style` (Settings-only so far) | —                              |
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(Serialize))]
#[cfg_attr(feature = "json", serde(rename_all = "snake_case"))]
pub enum Kind {
    Color,
    Length,
    Number,
    /// `document = "config"` only: a whole number with no CSS unit (`Number`
    /// covers both — pre-registry config schema's `"integer"` vs `"number"` — everywhere else;
    /// kept distinct here only because `loof-core`'s config validation type-checks a submitted
    /// value against it, and a submitted `3.5` must still fail where a whole count is expected).
    Integer,
    Percent,
    Duration,
    Easing,
    Bool,
    Enum,
    /// A set of values taken from `values`: several may be chosen at once. Stored as the
    /// chosen names joined by commas, in the order of `values`, without repetition (`flow,depth`);
    /// a single name is a set of one, so a value an `enum` wrote reads unchanged. `min_items`
    /// says how few may be chosen. See [`value_set`].
    Set,
    Material,
    Shadow,
    Border,
    Font,
    Weight,
    Text,
    /// `document = "config"` only: a free-form string, no `values` catalog.
    String,
    /// `document = "config"` only: an ordered list of free-form strings (e.g. Systray pins seed).
    StringList,
    /// `document = "config"` only: a string-keyed map of free-form strings (e.g. per-action label
    /// overrides).
    StringMap,
    /// `document = "config"` only: the ordered list of Module occurrences in a surface zone.
    ModuleList,
    /// `document = "config"` only: an ordered, deduplicated list of pinned identifiers (Systray/
    /// Applications persisted pins).
    PinnedList,
}

/// Whether a parameter shows in the simple editor or only the advanced one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(Serialize))]
#[cfg_attr(feature = "json", serde(rename_all = "snake_case"))]
pub enum Level {
    Simple,
    Advanced,
}

/// Which stored document a parameter belongs to: the Theme or the root configuration. A bundled
/// Effect's own parameters (`effects.<id>.*`) are Theme settings: a Theme
/// writes them, sparsely, like any other key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(Serialize))]
#[cfg_attr(feature = "json", serde(rename_all = "snake_case"))]
pub enum Document {
    Theme,
    Config,
}

/// Canonical facet order within a node: Activation, Background, Frame, Spacing,
/// Content, Shadow, Animation, Modules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(Serialize))]
#[cfg_attr(feature = "json", serde(rename_all = "snake_case"))]
pub enum Facet {
    Activation,
    Background,
    Frame,
    Spacing,
    Content,
    Shadow,
    Animation,
    Modules,
}

/// Lifecycle of a parameter: read by the renderer, or unreached by the first extraction (see
/// `unused`). A parameter nothing reads any more is not kept: it leaves the registry, and a
/// migration drops its key from the documents that hold it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(Serialize))]
#[cfg_attr(feature = "json", serde(rename_all = "snake_case"))]
pub enum Status {
    Active,
    Orphan,
}

/// A node whose direct param children are exactly the four sides or the four corners of a box,
/// edited as one composite control instead of four separate rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(Serialize))]
#[cfg_attr(feature = "json", serde(rename_all = "snake_case"))]
pub enum Compose {
    /// Children `top`, `right`, `bottom`, `left`.
    Sides,
    /// Children `top-left`, `top-right`, `bottom-right`, `bottom-left`.
    Corners,
}

/// A place in the editing tree. Carries a label, its facet among siblings, and optionally the
/// display root it hangs off (`parent`), the node it inherits its background/animation recipe
/// from (`link`), the boolean param that gates its other children (`toggle`), whether its direct
/// param children compose into one control (`compose`), and a visibility condition (`when`).
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "json", derive(Serialize))]
pub struct Node {
    pub id: &'static str,
    pub label: &'static str,
    pub facet: Facet,
    pub parent: Option<&'static str>,
    pub link: Option<&'static str>,
    pub toggle: Option<&'static str>,
    pub compose: Option<Compose>,
    pub when: Option<&'static str>,
    /// User-facing purpose of this node, for a Modules catalog card: replaces
    /// the pre-registry config schema's flat `[[module]]` catalog — a node shared between the
    /// Theme and config documents (e.g. `modules.tray`) carries its Module description once, for
    /// both editors, instead of duplicating it per document.
    pub description: Option<&'static str>,
    /// Restricts the node (and everything under it) to one surface kind or both (`"bar"`,
    /// `"dock"`, `"bar,dock"`) — the pre-registry config schema's `[[module]] applies_to`. `None`
    /// means unrestricted (every domain but config today).
    pub applies_to: Option<&'static str>,
    /// A `modules.<type>` node's real Module type name in `gloof.toml`/the runtime module JSON,
    /// when it differs from the node's own id segment — e.g. `modules.tray`
    /// carries `key = Some("systray")`, the pre-registry config schema's `[[module]] type`. `None`
    /// when the id segment already is that name (every other `modules.<type>` node).
    pub key: Option<&'static str>,
    /// The short list Carve's funnel inspector shows for this node: ordered ids of simple
    /// Theme params under this node, or `palette.*`, at most [`SUMMARY_MAX`], the levers a user
    /// changes first (colour, opacity, material, radius, size). Everything else is in "Every
    /// value". Validated by `build.rs`; a variation generated from a node carries the list mapped
    /// onto its own ids. Empty (and not serialized) when the node declares none.
    #[cfg_attr(feature = "json", serde(skip_serializing_if = "<[_]>::is_empty"))]
    pub summary: &'static [&'static str],
    /// The states of this part (`attention`), after the implicit `Rest`. Empty (and not
    /// serialized) for a part without states.
    #[cfg_attr(feature = "json", serde(skip_serializing_if = "<[_]>::is_empty"))]
    pub states: &'static [NodeState],
    /// English synonyms the Theme search matches besides the label (`taskbar` for the Dock). Empty
    /// (and not serialized) when the node declares none.
    #[cfg_attr(feature = "json", serde(skip_serializing_if = "<[_]>::is_empty"))]
    pub search_terms: &'static [&'static str],
    /// Marker of a node generated by the variation template: the root node it was
    /// generated from (it also `link`s to it). `None` for a declared node. Not serialized when
    /// `None`.
    #[cfg_attr(feature = "json", serde(skip_serializing_if = "Option::is_none"))]
    pub generated_from: Option<&'static str>,
    /// The object (`bar`, `dock`, `surfaces`) a generated node was generated for; `None` for a
    /// declared node. Not serialized when `None`.
    #[cfg_attr(feature = "json", serde(skip_serializing_if = "Option::is_none"))]
    pub object: Option<&'static str>,
    /// The module type (`cpu`, `datetime`...) a node generated from the `modules.common` base was
    /// generated for (the `chip` part); `None` for a declared node. Not serialized when
    /// `None`.
    #[cfg_attr(feature = "json", serde(skip_serializing_if = "Option::is_none"))]
    pub module_type: Option<&'static str>,
}

/// Most ids a `Node.summary` (or a state's) may list.
pub const SUMMARY_MAX: usize = 8;

/// A state of a part, for example `attention` on `dock.items`. `Rest` is implicit: it is the
/// part itself.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "json", derive(Serialize))]
pub struct NodeState {
    /// Key of the state, lowercase (`attention`): what a selection descends into.
    pub id: &'static str,
    pub label: &'static str,
    /// The sentence Carve says in that state (`In Attention, the icon calls in the Attention color, …`).
    pub phrase: &'static str,
    /// The settings the state consumes, shown as rows: same rules as [`Node::summary`].
    pub summary: &'static [&'static str],
}

/// One declared parameter. `default` is either a literal CSS-flavoured value or a DTCG-style
/// alias `{other.id}` (bare, or embedded inside a larger expression such as `calc(...)`).
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "json", derive(Serialize))]
pub struct Param {
    pub id: &'static str,
    pub kind: Kind,
    pub default: &'static str,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub step: Option<f64>,
    pub unit: Option<&'static str>,
    pub level: Level,
    pub document: Document,
    pub label: &'static str,
    pub description: Option<&'static str>,
    /// Set when `kind` alone does not pin down the `loof-style` `Value` variant a consumer reads
    /// — today only closed enums whose payload isn't a bare string, from a fixed list validated by
    /// `build.rs`: `glass-motion-pattern` (`loof_style::GlassMotionPattern`), `glass-motion-target`
    /// (`GlassMotionTarget`), `popup-motion` (`PopupMotion`), `popup-origin` (`PopupOrigin`),
    /// `popup-easing` (`PopupEasing`), `dock-extent` (`DockExtent`), `unpin-animation` (`UnpinAnimation`), `ungroup-animation`
    /// (`UngroupAnimation`), `launch-animation` (`LaunchAnimation`), `focus-animation`
    /// (`FocusAnimation`), `close-animation` (`CloseAnimation`), `attention-animation`
    /// (`AttentionAnimation`), `dock-liquid` (`DockLiquid`), `follow-animation` (`FollowAnimation`), `magnification-animation` (`MagnificationAnimation`), `drag-animation` (`DragAnimation`), `icon-pack` (`IconPack`), on a `text` `icon-key` (`IconKey`), or on a `color` `auto-color` (`AutoColor`). See
    /// the `kind` → `loof_style::Kind` table below.
    pub value_type: Option<&'static str>,
    /// Explicit override of the widget the generic editor renders for this param, for cases a
    /// `kind` alone doesn't determine one: a closed list validated by `build.rs`,
    /// today `custom:material-grid`, `custom:glass-preset-grid`, and (`document = "config"` only)
    /// `"visual"` — an enum shown as illustrated choices, the pre-registry config
    /// schema's `editor = "visual"`. `None` means the widget follows from `kind` alone.
    pub widget: Option<&'static str>,
    /// Former CSS custom-property names, for Theme migration.
    pub aliases: &'static [&'static str],
    /// `loof-style` slices that read this parameter today (`bar`, `dock`, `popup`, `systray`,
    /// `material`) — empty when read elsewhere (Settings, an Effect, the shell/host) or not at
    /// all (see `unused`).
    pub consumers: &'static [&'static str],
    /// A CSS-recomputed value (`color-mix`/`calc`), not an independent setting.
    pub derived: bool,
    pub status: Status,
    /// Set when `status == Orphan`: why this parameter has no known reader yet.
    pub unused: Option<&'static str>,
    pub values: Option<&'static [&'static str]>,
    pub value_labels: Option<&'static [(&'static str, &'static str)]>,
    /// `kind = "set"` only: the fewest values the set may hold (`1`: never empty). `None` (not
    /// serialized) elsewhere, and on a set that may be empty.
    #[cfg_attr(feature = "json", serde(skip_serializing_if = "Option::is_none"))]
    pub min_items: Option<u32>,
    /// Foundation ids offered first when picking a value for this parameter.
    pub references: Option<&'static [&'static str]>,
    pub when: Option<&'static str>,
    /// Whether this param is offered as a foundation reference source: an Effect parameter of a
    /// compatible kind may point at it — replaces the pre-registry
    /// schema's `reference_sources` name list with a declared property on the source param itself.
    pub reference: bool,
    /// The Effect parameter kind this Theme param is compatible with, when it differs from a bare
    /// mapping off `kind` (mirrors `loof_core::effects::ParameterKind`; a closed list validated by
    /// `build.rs`, `KNOWN_EFFECT_KINDS`).
    pub effect_kind: Option<&'static str>,
    /// `document = "config"` only: this param's real name/path in `gloof.toml` —
    /// a root-level dotted path (`"defaults.bar.edge"`), or a Module option name resolved by the
    /// caller against the surface/occurrence in scope (`"collapsed"`). The canonical `id` orders
    /// and shares the param in the editing tree; `key` is the only field that knows the file
    /// format. `None` for `theme`/`effect` params, whose `id` already is the storage key.
    pub key: Option<&'static str>,
    /// Restricts the param to one surface kind or both (`"bar"`, `"dock"`, `"bar,dock"`) — the
    /// pre-registry config schema's `[[param]] applies_to`, for a param shared
    /// by both surface kinds with a different default/bound per kind. `None` means unrestricted.
    pub applies_to: Option<&'static str>,
    /// `document = "config"` only: `false` means the parameter needs a restart to take effect,
    /// mirroring the pre-registry config schema's `live`. `None` (every
    /// `theme`/`effect` param) behaves as `true` — the Theme is always applied hot by construction.
    pub live: Option<bool>,
    /// Maximum Unicode characters per value or literal (`string`/`string map` values, or a bounded
    /// list) — the pre-registry config schema's `max_length`.
    pub max_length: Option<u32>,
    /// `integer`/`number` params: where the slider's track ends when that is before `max` (the
    /// validation bound). `0..60000` ms with a default of 800 puts the default at 1 % of a linear
    /// track; the field still accepts everything up to `max`. Not serialized when absent.
    #[cfg_attr(feature = "json", serde(skip_serializing_if = "Option::is_none"))]
    pub slider_max: Option<f64>,
    /// The step of the slider's track when it differs from `step` (the field keeps `step`).
    #[cfg_attr(feature = "json", serde(skip_serializing_if = "Option::is_none"))]
    pub slider_step: Option<f64>,
    /// Optional built-in copy for each entry of `values`, keyed the same way as `value_labels` but
    /// carrying a longer description rather than a short label — the pre-registry config schema's
    /// `value_descriptions`.
    pub value_descriptions: Option<&'static [(&'static str, &'static str)]>,
    /// `modules.<type>.*` config params only: the short title of the Settings section this option
    /// is shown in, in Module defaults and a Module's inspector alike. Sections follow the first
    /// appearance of their group in registry order; `None` keeps the option in the leading
    /// "Options" section. `build.rs` keeps a group's params contiguous and ungrouped ones first.
    pub group: Option<&'static str>,
    /// English synonyms the Theme search matches besides the label (`transparency` for an
    /// opacity). Carried by the variations the template generates. Empty (and not serialized) when
    /// the param declares none.
    #[cfg_attr(feature = "json", serde(skip_serializing_if = "<[_]>::is_empty"))]
    pub search_terms: &'static [&'static str],
    /// `value_type = "icon-key"` only: the words that find the icons a module can wear. The
    /// icon modal searches them for its `Suggested for <Module>`. Empty (and not serialized)
    /// elsewhere.
    #[cfg_attr(feature = "json", serde(skip_serializing_if = "<[_]>::is_empty"))]
    pub keywords: &'static [&'static str],
    /// Variation template, on the **root** parameter: the objects it
    /// exists in (`["bar", "dock"]`). With two or more, `build.rs` generated one variation per
    /// object, aliased on this root; with one, nothing is generated and the root is edited
    /// directly. Empty (and not serialized) for any other parameter.
    #[cfg_attr(feature = "json", serde(skip_serializing_if = "<[_]>::is_empty"))]
    pub objects: &'static [&'static str],
    /// Variation template, on the root: the default of an object's variation when it is not the
    /// pure alias of the root (`[("dock", "32px")]`), declared and listed so a migration changes no
    /// rendering and the divergences can be reviewed. `None` (not serialized) when every
    /// variation aliases the root.
    #[cfg_attr(feature = "json", serde(skip_serializing_if = "Option::is_none"))]
    pub object_defaults: Option<&'static [(&'static str, &'static str)]>,
    /// Marker of a parameter generated by the variation template: the root parameter it was
    /// generated from (its default is `{generated_from}` unless the root's `object_defaults` says
    /// otherwise). `None` (not serialized) for a declared parameter. Settings tells generated
    /// variations apart by it, to show them on demand.
    #[cfg_attr(feature = "json", serde(skip_serializing_if = "Option::is_none"))]
    pub generated_from: Option<&'static str>,
    /// The object a generated variation was generated for (`bar`, `dock`, `surfaces`); `None`
    /// (not serialized) for a declared parameter.
    #[cfg_attr(feature = "json", serde(skip_serializing_if = "Option::is_none"))]
    pub object: Option<&'static str>,
    /// Type axis of the template, on a **base** `modules.common.<rest>` parameter: the module types
    /// it exists in. `build.rs` generated `modules.<type>.<rest>` for each, aliased on the base.
    /// Empty (and not serialized) for any other parameter.
    #[cfg_attr(feature = "json", serde(skip_serializing_if = "<[_]>::is_empty"))]
    pub types: &'static [&'static str],
    /// The module type a parameter generated from the base was generated for; `None` (not
    /// serialized) for a declared parameter or an object variation.
    #[cfg_attr(feature = "json", serde(skip_serializing_if = "Option::is_none"))]
    pub module_type: Option<&'static str>,
}

/// One named value of a `preset` macro and the parameters it writes.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "json", derive(Serialize))]
pub struct Preset {
    pub value: &'static str,
    pub label: &'static str,
    pub writes: &'static [(&'static str, &'static str)],
}

/// One id a `scale` macro's driver param scales proportionally, and the ratio to apply: `build.rs`
/// resolves this ratio at compile time, either from the macro's own declared
/// `ratios` entry for this id, or — the default "rule", used when the TOML declares no explicit
/// ratio — from this target's own registry default divided by the driver's (mirrors what
/// `themeApplyRoundness` computed by hand in JS before this macro kind existed).
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "json", derive(Serialize))]
pub struct ScaleTarget {
    pub id: &'static str,
    pub ratio: f64,
}

/// A generator macro: `kind = "preset"` (named recipes a selector param switches
/// between, `presets` non-empty, `targets` empty) or `kind = "scale"` (one driver param that
/// proportionally scales a fixed set of `targets`, `presets` empty).
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "json", derive(Serialize))]
pub struct Macro {
    pub id: &'static str,
    pub kind: &'static str,
    pub label: &'static str,
    pub description: Option<&'static str>,
    pub param: &'static str,
    pub presets: &'static [Preset],
    pub targets: &'static [ScaleTarget],
}

/// A top-level display root of the editing tree (Foundations, Shell, Objects, Surfaces, Theme
/// details).
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "json", derive(Serialize))]
pub struct Root {
    pub id: &'static str,
    pub label: &'static str,
    pub order: u32,
}

/// The direct node and param children of a node.
#[derive(Clone, Debug, Default)]
pub struct Children {
    pub nodes: Vec<&'static Node>,
    pub params: Vec<&'static Param>,
}

/// Handle onto the compiled registry. Zero-sized: every table it exposes is `'static`.
#[derive(Clone, Copy, Debug, Default)]
pub struct Registry;

impl Registry {
    pub fn params(&self) -> &'static [Param] {
        generated::PARAMS
    }

    pub fn nodes(&self) -> &'static [Node] {
        generated::NODES
    }

    pub fn roots(&self) -> &'static [Root] {
        generated::ROOTS
    }

    pub fn macros(&self) -> &'static [Macro] {
        generated::MACROS
    }

    /// Canonical facet order.
    pub fn facets(&self) -> &'static [&'static str] {
        generated::FACETS
    }

    pub fn param(&self, id: &str) -> Option<&'static Param> {
        self.params().iter().find(|p| p.id == id)
    }

    pub fn node(&self, id: &str) -> Option<&'static Node> {
        self.nodes().iter().find(|n| n.id == id)
    }

    /// The variations the template generated from the root parameter `root_id`, in
    /// the order of its `objects`. Empty for a parameter without variations.
    pub fn variations_of(&self, root_id: &str) -> Vec<&'static Param> {
        self.params()
            .iter()
            .filter(|p| p.generated_from == Some(root_id))
            .collect()
    }

    /// Looks a parameter up by a former CSS custom-property name (e.g. `--dock-frame-radius`).
    pub fn by_alias(&self, css_name: &str) -> Option<&'static Param> {
        self.params().iter().find(|p| p.aliases.contains(&css_name))
    }

    /// Every former canonical id a renamed parameter still answers to (`aliases` entries that are
    /// ids, not CSS names: no `--` prefix, no `file.css:` qualifier), with the parameter that now
    /// carries it. A Theme or layer written under the former id migrates through this table.
    pub fn former_ids(&self) -> impl Iterator<Item = (&'static str, &'static Param)> {
        self.params().iter().flat_map(|param| {
            param
                .aliases
                .iter()
                .copied()
                .filter(|alias| !alias.starts_with("--") && !alias.contains(':'))
                .map(move |alias| (alias, param))
        })
    }

    /// The parameter that replaced the renamed id `former_id`, if any.
    pub fn renamed_to(&self, former_id: &str) -> Option<&'static Param> {
        self.former_ids()
            .find(|(alias, _)| *alias == former_id)
            .map(|(_, param)| param)
    }

    /// Direct node and param children of `node_id` (one id segment deeper, no further).
    pub fn children(&self, node_id: &str) -> Children {
        let is_direct_child = |id: &str| -> bool {
            id.strip_prefix(node_id)
                .and_then(|rest| rest.strip_prefix('.'))
                .is_some_and(|rest| !rest.contains('.'))
        };
        Children {
            nodes: self
                .nodes()
                .iter()
                .filter(|n| is_direct_child(n.id))
                .collect(),
            params: self
                .params()
                .iter()
                .filter(|p| is_direct_child(p.id))
                .collect(),
        }
    }

    /// The id `id` inherits from through a pure alias default (`default = "{other.id}"`), or a
    /// node's `link`. `None` when the default is a literal or a composite expression.
    pub fn inherits_from(&self, id: &str) -> Option<&'static str> {
        if let Some(param) = self.param(id) {
            let inner = param.default.strip_prefix('{')?.strip_suffix('}')?;
            return self.params().iter().find(|p| p.id == inner).map(|p| p.id);
        }
        self.node(id).and_then(|n| n.link)
    }

    /// The ids that inherit from `id` through a pure alias default or a node `link` — the
    /// reverse of [`Registry::inherits_from`].
    pub fn heirs(&self, id: &str) -> Vec<&'static str> {
        let mut out: Vec<&'static str> = self
            .params()
            .iter()
            .filter(|p| self.inherits_from(p.id) == Some(id))
            .map(|p| p.id)
            .collect();
        out.extend(
            self.nodes()
                .iter()
                .filter(|n| n.link == Some(id))
                .map(|n| n.id),
        );
        out
    }

    /// Whether `id` is read today: it has a direct `consumers` entry, or some param whose
    /// `default` embeds `{id}` (a "heir", in the general sense — not only a pure alias) is
    /// itself reachable. `consumers` only ever records direct consumption: this walk
    /// is how a foundation such as `shell.background.material`, read only through
    /// `bar.background.material`/`dock.background.material`, still counts as reachable.
    pub fn is_reachable(&self, id: &str) -> bool {
        let mut visited = std::collections::HashSet::new();
        self.is_reachable_inner(id, &mut visited)
    }

    fn is_reachable_inner(
        &self,
        id: &str,
        visited: &mut std::collections::HashSet<&'static str>,
    ) -> bool {
        let Some(param) = self.param(id) else {
            return false;
        };
        if !param.consumers.is_empty() {
            return true;
        }
        if !visited.insert(param.id) {
            return false; // already being visited: no cycle possible (validated at build), cut short
        }
        self.params()
            .iter()
            .any(|p| alias_refs(p.default).contains(&id) && self.is_reachable_inner(p.id, visited))
    }

    /// Serializes the whole registry (params, nodes, roots, macros) as the JSON the core sends
    /// Settings, alongside the resolved Theme.
    #[cfg(feature = "json")]
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "params": self.params(),
            "nodes": self.nodes(),
            "roots": self.roots(),
            "macros": self.macros(),
            "facets": self.facets(),
        })
    }

    /// Human-readable Markdown reference for every `document = "config"` param, grouped by its
    /// owning node's label — replaces the documentary role of
    /// the retired config schema. Regenerate with `cargo run -p loof-registry
    /// --example loof_reference` after any `registry/config.toml` change; the crate's own test
    /// `reference_markdown_is_up_to_date` fails the build when `docs/loof-reference.md` drifts.
    pub fn reference_markdown(&self) -> String {
        let mut groups: Vec<(&'static str, Vec<&'static Param>)> = Vec::new();
        for param in self.params() {
            if param.document != Document::Config {
                continue;
            }
            let Some((owner, _)) = param.id.rsplit_once('.') else {
                continue;
            };
            match groups.iter_mut().find(|(id, _)| *id == owner) {
                Some((_, params)) => params.push(param),
                None => groups.push((owner, vec![param])),
            }
        }
        groups.sort_by_key(|(id, _)| *id);

        let mut out = String::new();
        out.push_str(
            "# gloof configuration reference\n\n\
             Generated from the canonical registry (`crates/loof-registry/registry/*.toml`) \
             — do not edit by hand. Regenerate with `cargo run -p loof-registry --example \
             loof_reference`. Every setting below is written to `gloof.toml`; `key` is its real \
             field or option name there.\n\n\
             Every Module also takes `enabled` (boolean, default `true`), not repeated below: \
             `enabled = false` puts it in standby, declared at its rank but not shown.\n",
        );
        out.push_str(EDITOR_SUPPORT);
        for (owner, params) in groups {
            let label = self.node(owner).map_or(owner, |node| node.label);
            out.push_str(&format!("\n## {label} — `{owner}`\n\n"));
            for param in params {
                out.push_str(&format!(
                    "### {} — `{}`\n\n",
                    param.label,
                    param.key.unwrap_or(param.id)
                ));
                if let Some(description) = param.description {
                    out.push_str(description);
                    out.push_str("\n\n");
                }
                out.push_str(&format!("- Type: `{}`\n", kind_name(param.kind)));
                out.push_str(&format!("- Default: `{}`\n", param.default));
                if let (Some(min), Some(max)) = (param.min, param.max) {
                    out.push_str(&format!("- Bounds: {min}"));
                    if let Some(unit) = param.unit {
                        out.push_str(unit);
                    }
                    out.push_str(&format!(" to {max}"));
                    if let Some(unit) = param.unit {
                        out.push_str(unit);
                    }
                    out.push('\n');
                }
                if let Some(values) = param.values {
                    out.push_str(&format!("- Values: {}\n", values.join(", ")));
                }
                if let Some(min_items) = param.min_items {
                    out.push_str(&format!("- At least {min_items} chosen\n"));
                }
                if let Some(applies_to) = param.applies_to {
                    out.push_str(&format!("- Applies to: {applies_to}\n"));
                }
                if let Some(group) = param.group {
                    out.push_str(&format!("- Settings section: {group}\n"));
                }
                out.push_str(if param.live == Some(false) {
                    "- Restart required\n"
                } else {
                    "- Applied live\n"
                });
                out.push('\n');
            }
        }
        out
    }
}

/// "Editor autocompletion" section of the generated reference.
const EDITOR_SUPPORT: &str = "\n## Editor autocompletion\n\n\
    [`schemas/gloof.schema.json`](../schemas/gloof.schema.json) is a JSON Schema (draft-07) of \
    `gloof.toml`, generated from the same registry: key names, types, enums (with their \
    descriptions), bounds, defaults and descriptions. TOML editors built on \
    [Taplo](https://taplo.tamasfe.dev/) (the Even Better TOML extension of VS Code, and the \
    language servers of Helix, Neovim and Zed) use it for completion, hover documentation and \
    validation.\n\n\
    Point the editor at the schema in one of two ways:\n\n\
    - A directive on the first line of `gloof.toml`: `#:schema <path or URL of gloof.schema.json>` \
    (for instance `#:schema file:///C:/path/to/loof/schemas/gloof.schema.json`).\n\
    - A `.taplo.toml` next to the file (or in a parent folder), which leaves `gloof.toml` itself \
    untouched:\n\n\
    ```toml\n\
    [[rule]]\n\
    include = [\"**/gloof.toml\"]\n\
    schema.path = \"file:///C:/path/to/loof/schemas/gloof.schema.json\"\n\
    ```\n\n\
    Like gloof itself, the schema tolerates unknown keys: a key gloof does not know is set aside, \
    not flagged as an error. Regenerate the schema after any `registry/config.toml` change with \
    `cargo run -p loof-registry --features json --example gloof_schema`; the crate's \
    `gloof_schema_is_up_to_date` test fails the build when the committed file drifts.\n";

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Color => "color",
        Kind::Length => "length",
        Kind::Number => "number",
        Kind::Integer => "integer",
        Kind::Percent => "percent",
        Kind::Duration => "duration",
        Kind::Easing => "easing",
        Kind::Bool => "bool",
        Kind::Enum => "enum",
        Kind::Set => "set",
        Kind::Material => "material",
        Kind::Shadow => "shadow",
        Kind::Border => "border",
        Kind::Font => "font",
        Kind::Weight => "weight",
        Kind::Text => "text",
        Kind::String => "string",
        Kind::StringList => "string list",
        Kind::StringMap => "string map",
        Kind::ModuleList => "module list",
        Kind::PinnedList => "pinned list",
    }
}

/// Every `{id}` embedded in a param's `default` (bare alias or inside a composite expression
/// such as `calc(...)`), in the order they appear. Mirrors `build.rs`'s own scan. `pub`: consumers
/// building a base layer from registry defaults (`loof-style`) walk this to
/// find every param a token transitively depends on through `{id}` aliasing.
pub fn alias_refs(default: &str) -> Vec<&str> {
    let mut refs = Vec::new();
    let mut rest = default;
    while let Some(start) = rest.find('{') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else { break };
        refs.push(&after[..end]);
        rest = &after[end + 1..];
    }
    refs
}

/// Constants for every declared parameter id, e.g. `ids::BAR_FRAME_RADIUS_TOP_LEFT`.
pub use generated::ids;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_param_has_a_unique_id_and_a_declared_node() {
        let registry = Registry;
        let mut ids = std::collections::HashSet::new();
        for param in registry.params() {
            assert!(ids.insert(param.id), "duplicate id: {}", param.id);
        }
    }

    #[test]
    fn every_node_has_a_label() {
        let registry = Registry;
        for node in registry.nodes() {
            assert!(!node.label.is_empty(), "node without a label: {}", node.id);
        }
    }
}
