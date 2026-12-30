//! The recipe: the root of the Look face. Five decisions, each with the settings that
//! no longer follow it, then the four objects.
//!
//! ```text
//! Decisions   Accent color #ca90d3 ›   Frame 10 px, 1 px border ›   Density Normal ›   Material Windows Blur ›   Icons Lucide ›
//! Objects     Status bar ›   Dock ›   Popups ›   Modules ›
//! ```
//!
//! A decision is set by an existing writer of the engine (the palette generator, the `scale` macro,
//! the `preset` macro, one parameter); what the recipe adds is the **exceptions**: a key written in
//! the edited document whose default reaches the decision but whose written value no longer does.
//! Tier aliases are not exceptions (`{shape.radius-pill}` is a choice of Frame's scale), a literal
//! is (`Custom`), and a setting with no effect here is left out. The view shows three and the
//! count of the others.
//!
//! The object labels are produced here (`Status bar`, `Popups`…): the registry still carries the
//! older ones until its labels are renamed, and the recipe must read the same either way.

use super::dead::dead_lever;
use super::reach::{ReachIndex, follows};
use super::reading::{Reading, read_value};
use super::row::{RowModel, build_row, row_label, unique_labels};
use super::source::{LookInput, provenance};
use super::veil::{build_veil_row, veil_keys, veil_node_of};
use crate::carve::module_noun;
use crate::engine::{self, EngineResult, Values};
use crate::registry::Registry;
use crate::theme_editor::hierarchy::label_of;
use crate::theme_editor::palette::palette_writes_scoped;

/// How many exceptions a decision shows before `More exceptions`.
pub const EXCEPTIONS_SHOWN: usize = 3;

/// The scale macro of the corners of Frame.
const ROUNDNESS_MACRO: &str = "shape.radius.scale";
/// The preset macro of Density.
const DENSITY_MACRO: &str = "foundations.density";
const DENSITY_PARAM: &str = "density.preset";
const GLASS_PARAM: &str = "shell.background.material";
/// The icon pack the modules inherit (`modules.<type>.icon.pack` follow it).
const ICONS_PARAM: &str = "icons.pack";
const ACCENT_PARAM: &str = "palette.primary.500";
/// The width of the border of the surfaces, unless one sets its own.
const BORDER_WIDTH_PARAM: &str = "material.border.width";
/// How visible that border is.
const BORDER_OPACITY_PARAM: &str = "material.border.opacity";
/// The border of the surfaces, under the corners of Frame: the settings the Bars, the
/// Docks and the popups follow, in the order the panel shows them.
pub const FRAME_BORDER_PARAMS: [&str; 2] = [BORDER_WIDTH_PARAM, BORDER_OPACITY_PARAM];
/// What Frame sets: the steps of the shape scale its corners move (the pill is never scaled), and
/// the border of the surfaces.
const FRAME_ANCHORS: [&str; 5] = [
    "shape.radius",
    "shape.radius-sm",
    "shape.radius-lg",
    BORDER_WIDTH_PARAM,
    BORDER_OPACITY_PARAM,
];

/// The five decisions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DecisionKind {
    Accent,
    /// The corners and the border of the surfaces.
    Frame,
    Density,
    Material,
    /// The icon pack of the modules' glyphs: chosen in a modal, not unfolded.
    Icons,
}

impl DecisionKind {
    /// In the order the recipe shows them.
    pub const ALL: [DecisionKind; 5] = [
        Self::Accent,
        Self::Frame,
        Self::Density,
        Self::Material,
        Self::Icons,
    ];

    /// The name on the row.
    pub fn label(self) -> &'static str {
        match self {
            // The accent is its anchor; the whole palette is set under it.
            Self::Accent => "Palette",
            Self::Frame => "Frame",
            Self::Density => "Density",
            Self::Material => "Material",
            Self::Icons => "Icons",
        }
    }

    /// The name of its section on the `Theme` page: the words of the redesign,
    /// over the same decision.
    pub fn theme_label(self) -> &'static str {
        match self {
            Self::Accent => "Colors",
            Self::Frame => "Frame",
            Self::Density => "Density",
            Self::Material => "Background",
            Self::Icons => "Icons",
        }
    }

    /// The setting whose value the row reads.
    pub fn param_id(self) -> &'static str {
        match self {
            Self::Accent => ACCENT_PARAM,
            Self::Frame => "shape.radius",
            Self::Density => DENSITY_PARAM,
            Self::Material => GLASS_PARAM,
            Self::Icons => ICONS_PARAM,
        }
    }
}

/// What sets a section of the `Theme` page: a decision of the recipe, with its writer and
/// its panel, or one setting of the Theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lever {
    Decision(DecisionKind),
    Setting(&'static str),
}

/// The text size of every module (`modules.common.text-size`): what the modules of the Bars
/// and the Docks read their text at, unless a module sets its own.
pub const TEXT_SIZE_PARAM: &str = "modules.common.text-size";

/// The global levers of the `Theme` page, in the order of its sections: `Colors`
/// (the accent and the palette under it, `Text` among it), `Background` (the material of the shared
/// background and its transparency), `Frame` (the corners and
/// the border of the surfaces), `Density`, `Text size`, `Icons`. Each is an existing
/// setting or macro of the registry, under the words of the redesign: none is new.
pub const THEME_LEVERS: [(&str, Lever); 6] = [
    ("Colors", Lever::Decision(DecisionKind::Accent)),
    ("Background", Lever::Decision(DecisionKind::Material)),
    ("Frame", Lever::Decision(DecisionKind::Frame)),
    ("Density", Lever::Decision(DecisionKind::Density)),
    ("Text size", Lever::Setting(TEXT_SIZE_PARAM)),
    ("Icons", Lever::Decision(DecisionKind::Icons)),
];

/// An object of the desktop, as the recipe lists it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ObjectEntry {
    /// The Theme node the object opens (`dock`).
    pub node: &'static str,
    pub label: &'static str,
}

/// The `Objects` group of the recipe. `Wallpaper` is not part of the Theme and is reached by Pick.
pub const OBJECTS: [ObjectEntry; 4] = [
    ObjectEntry {
        node: "bar",
        label: "Bar",
    },
    ObjectEntry {
        node: "dock",
        label: "Dock",
    },
    ObjectEntry {
        node: "surfaces",
        label: "Popups",
    },
    ObjectEntry {
        node: "modules",
        label: "Modules",
    },
];

/// The object a setting belongs to (`dock.frame.radius` → `Dock`), `None` for the foundations.
pub fn object_label(id: &str) -> Option<&'static str> {
    let root = id.split('.').next()?;
    OBJECTS
        .iter()
        .find(|object| object.node == root)
        .map(|object| object.label)
}

/// The label of an object node or of any place: `bar` → `Status bar`, `dock.items` → `Items`.
pub fn node_label(registry: &Registry, id: &str) -> String {
    match OBJECTS.iter().find(|object| object.node == id) {
        Some(object) => object.label.to_owned(),
        None => label_of(registry, id),
    }
}

/// What a setting reaches, from its place ([`only_phrase`]): `Only the Flyout`, but `All Docks`,
/// `All popups`, `Every Battery` and `In Docks`: what applies to all of them, or to a whole kind of
/// place, is not "only" anything.
pub fn only_words(phrase: &str) -> String {
    if let Some(rest) = phrase.strip_prefix("all ") {
        return format!("All {rest}");
    }
    if let Some(rest) = phrase.strip_prefix("every ") {
        return format!("Every {rest}");
    }
    match phrase.strip_prefix("in ") {
        Some(rest) => format!("In {rest}"),
        None => format!("Only {phrase}"),
    }
}

/// The place a setting lives in, as the sentence after a gesture says it. It is the level the key
/// writes, the one the page names (`All Docks`, `Every Battery`), never a narrower word: `all Status
/// bars`, `all Docks`, `all popups`, `all modules`, `every Battery`, and `the Flyout` for a popup of
/// its own.
pub fn only_phrase(registry: &Registry, id: &str) -> String {
    let mut segments = id.split('.');
    // A variation of a module setting for one kind of object (`dock.modules.separator.width`) is
    // the level `In Docks` of its root.
    if let (Some(object @ ("bar" | "dock")), Some(root)) =
        (id.split('.').next(), registry.param(id))
        && root
            .generated_from
            .as_deref()
            .is_some_and(|from| from.starts_with("modules."))
    {
        return format!("in {}s", object_label(object).unwrap_or(object));
    }
    match (segments.next(), segments.next(), segments.next()) {
        (Some(object @ ("bar" | "dock")), ..) => {
            format!("all {}s", object_label(object).unwrap_or(object))
        }
        (Some("surfaces"), Some("common"), _) => "all popups".to_owned(),
        (Some("surfaces"), Some(kind), _) => {
            format!("the {}", label_of(registry, &format!("surfaces.{kind}")))
        }
        (Some("modules"), Some("common"), _) => "all modules".to_owned(),
        // The chip of a type is the type's: every Battery, as the page says.
        (Some("modules"), Some(kind), _) => {
            format!(
                "every {}",
                module_noun(&label_of(registry, &format!("modules.{kind}")))
            )
        }
        _ => match id.rsplit_once('.') {
            Some((parent, _)) => format!("the {}", label_of(registry, parent)),
            None => format!("the {}", label_of(registry, id)),
        },
    }
}

/// The objects a shared setting reaches, as `Affects …` says them: `the Status bar`, `the Dock`,
/// `popups`. They come from the heirs of the setting, however deep, **and** from the slices that read
/// it or one of its heirs directly: `shell.neon.*` has one heir but is read by the bar and the
/// popups. The shared glass (`material`) is not an object. Empty when nothing reads it.
pub fn affected_places(registry: &Registry, id: &str) -> Vec<String> {
    const PLACES: [(&str, &str); 3] = [
        ("bar", "the Bar"),
        ("dock", "the Dock"),
        ("popup", "popups"),
    ];
    let mut reached: Vec<&str> = Vec::new();
    let mut seen: Vec<&str> = vec![id];
    let mut queue: Vec<&str> = vec![id];
    while let Some(at) = queue.pop() {
        if let Some(param) = registry.param(at) {
            reached.extend(param.consumers.iter().map(String::as_str));
        }
        for heir in registry.heirs_of(at) {
            let heir = heir.as_str();
            if seen.contains(&heir) {
                continue;
            }
            seen.push(heir);
            let Some(param) = registry.param(heir) else {
                continue;
            };
            if !param.in_theme_editor() || param.derived {
                continue;
            }
            reached.push(match heir.split('.').next() {
                Some("surfaces") => "popup",
                Some(root) => root,
                None => heir,
            });
            queue.push(heir);
        }
    }
    PLACES
        .iter()
        .filter(|(slice, _)| reached.contains(slice))
        .map(|(_, place)| (*place).to_owned())
        .collect()
}

/// A setting that no longer follows a decision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Exception {
    pub id: String,
    /// The object: `Dock`, `Popups`.
    pub place: String,
    /// The setting: `Border color`.
    pub setting: String,
    /// The value the edited document writes: `Raised at 23%`.
    pub reading: Reading,
    /// A free value where a source or tiers exist (the chip `Custom`).
    pub custom: bool,
    /// The active layer above that also writes the setting (`▤ Frosted dock`).
    pub layer: Option<String>,
    /// It stands for the four sides or corners of its block, which hold the same value.
    pub block: bool,
}

impl Exception {
    /// The line as it starts: `Dock · Border color`.
    pub fn title(&self) -> String {
        format!("{} · {}", self.place, self.setting)
    }
}

/// A decision of the recipe.
#[derive(Clone, Debug, PartialEq)]
pub struct Decision {
    pub kind: DecisionKind,
    pub label: &'static str,
    /// What the decision is worth: `#ca90d3`, `10 px`, `Normal`, `Windows Blur`.
    pub reading: Reading,
    /// What its row says: the reading, and for Frame the border after the radius (`10 px, 1 px
    /// border`).
    pub summary: String,
    /// At most [`EXCEPTIONS_SHOWN`] exceptions, in key order.
    pub exceptions: Vec<Exception>,
    /// How many more there are (`More exceptions`).
    pub more: usize,
    /// The exceptions after the first [`EXCEPTIONS_SHOWN`], for the expanded list.
    pub more_list: Vec<Exception>,
    /// Palette: the steps of the scale set by hand. They are shown on the scale, not in the
    /// list, but light the disc.
    pub hand_steps: Vec<&'static str>,
}

impl Decision {
    /// The row carries the disc: the decision has exceptions.
    pub fn has_exceptions(&self) -> bool {
        !self.exceptions.is_empty() || !self.hand_steps.is_empty()
    }
}

/// An active layer above the edited document that writes something.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayerOnTop {
    pub id: String,
    pub name: String,
}

/// The root of the Look face.
#[derive(Clone, Debug, PartialEq)]
pub struct Recipe {
    pub decisions: [Decision; 5],
    pub objects: Vec<ObjectEntry>,
    /// `Layers on top: Frosted dock`.
    pub layers_on_top: Vec<LayerOnTop>,
}

impl Recipe {
    /// The recipe of the edited document.
    ///
    /// # Cost
    ///
    /// Four readings and, per decision, one walk of the closure of its anchors in `reach` plus one
    /// check per key the document writes (a map lookup, and a short reference walk for those in the
    /// closure). A few hundred microseconds; the view caches it by draft version.
    pub fn build(input: &LookInput<'_>, reach: &ReachIndex) -> Self {
        let decisions = DecisionKind::ALL.map(|kind| decision(input, reach, kind));
        Self {
            decisions,
            objects: OBJECTS.to_vec(),
            layers_on_top: input
                .layers_on_top()
                .into_iter()
                .map(|(id, name)| LayerOnTop {
                    id: id.to_owned(),
                    name: name.to_owned(),
                })
                .collect(),
        }
    }

    pub fn decision(&self, kind: DecisionKind) -> &Decision {
        &self.decisions[DecisionKind::ALL
            .iter()
            .position(|candidate| *candidate == kind)
            .unwrap_or_default()]
    }
}

fn decision(input: &LookInput<'_>, reach: &ReachIndex, kind: DecisionKind) -> Decision {
    let registry = input.registry();
    let id = kind.param_id();
    let raw = input.raw(id).unwrap_or_default();
    let reading = read_value(registry, input.stacked(), id, raw);
    let mut exceptions = match kind {
        DecisionKind::Density => density_exceptions(input),
        DecisionKind::Icons => icon_exceptions(input, reach),
        _ => reference_exceptions(input, reach, kind),
    };
    // The desktop's order (Status bar, Dock, Popups, Modules), then the key's.
    exceptions.sort_by_cached_key(|exception| {
        let root = exception.id.split('.').next().unwrap_or_default();
        let position = OBJECTS.iter().position(|object| object.node == root);
        (position.unwrap_or(OBJECTS.len()), exception.id.clone())
    });
    fold_equal_blocks(registry, &mut exceptions);
    // Two settings of one place that share a label take the name of their node.
    let places: Vec<String> = exceptions.iter().map(|e| e.place.clone()).collect();
    for place in places.iter().collect::<std::collections::BTreeSet<_>>() {
        let at: Vec<usize> = (0..exceptions.len())
            .filter(|&i| exceptions[i].place == *place)
            .collect();
        let ids: Vec<&str> = at.iter().map(|&i| exceptions[i].id.as_str()).collect();
        let labels = unique_labels(registry, &ids);
        for (i, label) in at.into_iter().zip(labels) {
            let block = block_label(registry, &exceptions[i]);
            exceptions[i].setting = block.unwrap_or(label);
        }
    }
    let more_list = exceptions.split_off(exceptions.len().min(EXCEPTIONS_SHOWN));
    Decision {
        kind,
        label: kind.label(),
        summary: match kind {
            DecisionKind::Frame => frame_summary(input, &reading),
            _ => reading.text.clone(),
        },
        reading,
        more: more_list.len(),
        more_list,
        exceptions,
        hand_steps: match kind {
            DecisionKind::Accent => super::accent::hand_steps(input),
            _ => Vec::new(),
        },
    }
}

/// Four sides or corners that all left the decision for the same value are one exception, the block's
/// (`Dock · Radius`, `Bar · Border width`), under the id of its first member, the one the page of the
/// object draws the block at.
fn fold_equal_blocks(registry: &Registry, exceptions: &mut Vec<Exception>) {
    let blocks: std::collections::BTreeSet<String> = exceptions
        .iter()
        .filter_map(|exception| exception.id.rsplit_once('.'))
        .filter(|(block, _)| {
            registry
                .node(block)
                .is_some_and(|node| node.compose.is_some())
        })
        .map(|(block, _)| block.to_owned())
        .collect();
    for block in blocks {
        let is_member = |id: &str| {
            id.rsplit_once('.')
                .is_some_and(|(parent, _)| parent == block)
        };
        let members: Vec<&str> = registry
            .params()
            .iter()
            .map(|param| param.id.as_str())
            .filter(|id| is_member(id))
            .collect();
        let held: Vec<&Exception> = exceptions
            .iter()
            .filter(|exception| is_member(&exception.id))
            .collect();
        let alike = held.windows(2).all(|pair| {
            pair[0].reading == pair[1].reading
                && pair[0].custom == pair[1].custom
                && pair[0].layer == pair[1].layer
        });
        if held.len() < members.len() || !alike {
            continue;
        }
        let first = members[0].to_owned();
        exceptions.retain(|exception| !is_member(&exception.id) || exception.id == first);
        for exception in exceptions.iter_mut().filter(|e| e.id == first) {
            exception.block = true;
        }
    }
}

/// The name of a block (`Radius`, `Border width`): the part of a frame it belongs to comes first
/// when it does not say it (`Width` of the Bar's border).
fn block_name(registry: &Registry, block: &str) -> String {
    let name = label_of(registry, block);
    let part = block
        .rsplit_once('.')
        .filter(|(part, _)| part.ends_with(".border"))
        .map(|(part, _)| label_of(registry, part));
    match part {
        Some(part) if !name.to_lowercase().contains(&part.to_lowercase()) => {
            format!("{part} {}", name.to_lowercase())
        }
        _ => name,
    }
}

/// The name of one side or corner of a block with the block's before it (`Border width top`, `Radius
/// top left`): under Frame, which holds both, `Top` alone does not say of what. `None` for a setting
/// that is no member of a block. An exception that stands for its whole block has the block's name.
fn block_label(registry: &Registry, exception: &Exception) -> Option<String> {
    let (block, _) = exception.id.rsplit_once('.')?;
    registry.node(block)?.compose?;
    let name = block_name(registry, block);
    if exception.block {
        return Some(name);
    }
    let member = row_label(registry, &exception.id);
    Some(format!("{name} {}", member.to_lowercase()))
}

/// The radius, then the border: `10 px, 1 px border`, `10 px, no border`.
fn frame_summary(input: &LookInput<'_>, radius: &Reading) -> String {
    let raw = input.raw(BORDER_WIDTH_PARAM).unwrap_or_default();
    let width = read_value(input.registry(), input.stacked(), BORDER_WIDTH_PARAM, raw).text;
    match width.as_str() {
        "0 px" => format!("{}, no border", radius.text),
        _ => format!("{}, {width} border", radius.text),
    }
}

/// The ids a reference-based decision sets: its settings, not what follows them.
fn anchors_of(registry: &Registry, kind: DecisionKind) -> Vec<&str> {
    match kind {
        DecisionKind::Accent => registry
            .params()
            .iter()
            .filter(|param| param.id.starts_with("palette.primary."))
            .map(|param| param.id.as_str())
            .collect(),
        DecisionKind::Frame => FRAME_ANCHORS.to_vec(),
        DecisionKind::Material => vec![GLASS_PARAM],
        DecisionKind::Icons => vec![ICONS_PARAM],
        DecisionKind::Density => Vec::new(),
    }
}

/// The keys the document writes whose default reaches the decision and whose value no longer does.
fn reference_exceptions(
    input: &LookInput<'_>,
    reach: &ReachIndex,
    kind: DecisionKind,
) -> Vec<Exception> {
    let registry = input.registry();
    let anchors = anchors_of(registry, kind);
    let reached = reach.closure(&anchors);
    input
        .values()
        .iter()
        .filter(|(id, _)| reached.contains(id.as_str()))
        .filter(|(_, raw)| !follows(input, raw, &anchors, true))
        .filter_map(|(id, raw)| exception_of(input, id, raw))
        .collect()
}

/// The modules that do not follow the pack of Foundations: those with a pack of their own, and those
/// with a free icon (`modules.<type>.icon`), which is not a heir of `icons.pack` but leaves it
/// all the same. A module with a free icon is one exception, whatever its pack key says.
fn icon_exceptions(input: &LookInput<'_>, reach: &ReachIndex) -> Vec<Exception> {
    use super::module_icons::{ICON_MODULES, ModuleIcon, module_icon};
    let mut exceptions = reference_exceptions(input, reach, DecisionKind::Icons);
    for kind in ICON_MODULES {
        if !matches!(module_icon(input.values(), kind), ModuleIcon::Free(_)) {
            continue;
        }
        let (free, pack) = (
            format!("modules.{kind}.icon"),
            format!("modules.{kind}.icon.pack"),
        );
        exceptions.retain(|exception| exception.id != pack);
        if let Some(exception) = input
            .values()
            .get(&free)
            .and_then(|raw| exception_of(input, &free, raw))
        {
            exceptions.push(exception);
        }
    }
    exceptions
}

/// The targets of the preset macro that the document writes with another value than the current
/// preset's.
fn density_exceptions(input: &LookInput<'_>) -> Vec<Exception> {
    let registry = input.registry();
    let Some(density) = registry.macro_by_id(DENSITY_MACRO) else {
        return Vec::new();
    };
    let current = input.effective(DENSITY_PARAM).unwrap_or_default();
    let Some(preset) = density
        .presets
        .iter()
        .find(|preset| preset.value == current)
    else {
        return Vec::new();
    };
    input
        .values()
        .iter()
        .filter(|(id, raw)| {
            preset.writes.iter().any(|(target, expected)| {
                target == *id
                    && engine::effective_value_of(registry, input.values(), id)
                        .map_or_else(|_| raw.as_str() != expected, |value| value != *expected)
            })
        })
        .filter_map(|(id, raw)| exception_of(input, id, raw))
        .collect()
}

fn exception_of(input: &LookInput<'_>, id: &str, raw: &str) -> Option<Exception> {
    let registry = input.registry();
    let param = registry.param(id)?;
    // The Look face edits `simple` settings: an advanced one is for Every value alone.
    if !param.in_theme_editor() || param.level != "simple" || dead_lever(input, id).is_some() {
        return None;
    }
    Some(Exception {
        id: id.to_owned(),
        place: object_label(id).map_or_else(
            || {
                label_of(
                    registry,
                    id.rsplit_once('.').map_or(id, |(parent, _)| parent),
                )
            },
            str::to_owned,
        ),
        setting: row_label(registry, id),
        reading: read_value(registry, input.stacked(), id, raw),
        custom: provenance(input, id).detached,
        layer: input.layer_over(id).map(|(_, name)| name.to_owned()),
        block: false,
    })
}

// ---------------------------------------------------------------------------------------------
// The writers of the decisions
// ---------------------------------------------------------------------------------------------

/// Accent color: the primary scale generated from `anchor` (`#rrggbb`), and the status colors when
/// `with_status` (`Harmonize status colors`). The values of the document after the write.
pub fn accent_writes(
    registry: &Registry,
    values: &Values,
    anchor: &str,
    with_status: bool,
) -> EngineResult<Values> {
    let mut next = values.clone();
    for (id, value) in palette_writes_scoped(registry, anchor, with_status) {
        next = engine::set_value(registry, &next, &id, &value)?;
    }
    Ok(next)
}

/// The corners of Frame: the default radius in pixels, the small and large steps by the registry's ratios.
pub fn roundness_writes(registry: &Registry, values: &Values, radius: f64) -> EngineResult<Values> {
    engine::apply_scale(registry, values, ROUNDNESS_MACRO, radius)
}

/// Density: one of `compact`, `normal`, `airy`.
pub fn density_writes(registry: &Registry, values: &Values, preset: &str) -> EngineResult<Values> {
    engine::apply_preset(registry, values, DENSITY_MACRO, preset)
}

/// Icons: the pack of the modules' glyphs (`gloof`, `lucide`, `fluent`, `phosphor`). One setting, which
/// the modules' own packs follow unless they are written.
pub fn icons_writes(registry: &Registry, values: &Values, pack: &str) -> EngineResult<Values> {
    engine::set_value(registry, values, ICONS_PARAM, pack)
}

/// The groups of Material, unfolded, in order: the node each one gathers and, for a stage the
/// material can turn on, the switch that does. Their settings leave the plain lines of
/// [`glass_rows`]: ten lines of Custom Glass in a row read as one wall.
const GLASS_GROUPS: [(&str, &str); 4] = [
    // Not `Refraction`, the name of its first line.
    ("Lens", "shell.background.custom-glass"),
    ("Grain", "shell.background.grain"),
    ("Neon contours", "shell.neon"),
    ("Chromatic motion", "shell.chromatic-motion"),
];

/// A simple setting of the Theme that a line of Material may edit: no derived value, no
/// orphan one (the Glass preset is a macro selector, which writing alone would not apply).
fn glass_editable(param: &crate::registry::Param) -> bool {
    param.document == "theme"
        && param.level == "simple"
        && !param.derived
        && param.status != "orphan"
}

/// The lines Material shows once it is unfolded: the simple settings of the shared
/// background, which every Status bar, Dock and popup follows (`Affects the Status bar, the Dock and
/// popups`). The material itself is the decision's control, and a setting with no effect here (a blur
/// radius without Custom Blur) is left out. The settings of a group ([`glass_groups`]) are under its
/// head, not here. The three settings of the veil are one line, `Veil`, where its color is.
pub fn glass_rows(input: &LookInput<'_>) -> Vec<RowModel> {
    let registry = input.registry();
    let grouped = |id: &str| {
        GLASS_GROUPS.iter().any(|(_, node)| {
            id.strip_prefix(node)
                .is_some_and(|rest| rest.starts_with('.'))
        })
    };
    registry
        .params()
        .iter()
        .filter(|param| {
            param.id.starts_with("shell.background.")
                && param.id != GLASS_PARAM
                && !grouped(&param.id)
                && glass_editable(param)
        })
        .filter_map(|param| match veil_node_of(registry, &param.id) {
            Some(node) => veil_keys(registry, &node)
                .is_some_and(|[color, ..]| color == param.id)
                .then(|| build_veil_row(input, &param.id))
                .flatten(),
            None => build_row(input, &param.id),
        })
        .filter(|row| row.dead.is_none())
        .collect()
}

/// A group of Material, unfolded: `Lens` and `Grain` fold under their head; `Neon contours`
/// and `Chromatic motion` are stages of Custom Glass that a switch turns on, and their settings show
/// under it only while it is on.
#[derive(Clone, Debug, PartialEq)]
pub struct GlassGroup {
    /// The node it gathers (`shell.neon`), which also names it in the view.
    pub node: &'static str,
    pub title: &'static str,
    /// The line of the node's switch (`shell.neon.enabled`), the head of the group. `None` for a
    /// group that folds.
    pub switch: Option<RowModel>,
    /// The settings under the head: for a stage, empty while its switch is off.
    pub rows: Vec<RowModel>,
}

impl GlassGroup {
    /// The stage is on, or the group has no switch.
    pub fn is_on(&self) -> bool {
        self.switch
            .as_ref()
            .is_none_or(|switch| matches!(switch.value.trim(), "1" | "true"))
    }
}

/// The groups Material shows under its plain lines, in order, each with the settings that have an effect
/// with the material of the edited values: a group with nothing left is not shown, and the
/// stages of Custom Glass are there only under Custom Glass.
///
/// The cost is one [`build_row`] per simple setting of the four nodes (about twenty), when Material is
/// unfolded.
pub fn glass_groups(input: &LookInput<'_>) -> Vec<GlassGroup> {
    let registry = input.registry();
    GLASS_GROUPS
        .iter()
        .filter_map(|&(title, node)| {
            let toggle = registry.node(node).and_then(|node| node.toggle.clone());
            let switch = match &toggle {
                Some(id) => Some(build_row(input, id).filter(|row| row.dead.is_none())?),
                None => None,
            };
            let mut group = GlassGroup {
                node,
                title,
                switch,
                rows: Vec::new(),
            };
            if group.is_on() {
                let prefix = format!("{node}.");
                group.rows = registry
                    .params()
                    .iter()
                    .filter(|param| {
                        param.id.starts_with(&prefix)
                            && Some(&param.id) != toggle.as_ref()
                            && glass_editable(param)
                    })
                    .filter_map(|param| build_row(input, &param.id))
                    .filter(|row| row.dead.is_none())
                    .collect();
            }
            (group.switch.is_some() || !group.rows.is_empty()).then_some(group)
        })
        .collect()
}

/// Material: the material of the shared background (`wallpaper`, `blur`, `custom-glass`…).
pub fn glass_writes(registry: &Registry, values: &Values, material: &str) -> EngineResult<Values> {
    engine::set_value(registry, values, GLASS_PARAM, material)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registry() -> Registry {
        Registry::from_value(&serde_json::json!({
            "facets": [], "roots": [], "nodes": [
                { "id": "surfaces.flyout", "label": "Flyout", "facet": "frame" },
                { "id": "modules.bat", "label": "Battery", "facet": "frame" },
                { "id": "dock", "label": "Dock", "facet": "frame" }
            ], "macros": [],
            "params": [
                { "id": "dock.modules.separator.width", "label": "Width", "kind": "length", "default": "{modules.separator.width}", "document": "theme", "level": "simple", "generated_from": "modules.separator.width", "object": "dock" },
                { "id": "bar.modules.separator.width", "label": "Width", "kind": "length", "default": "{modules.separator.width}", "document": "theme", "level": "simple", "generated_from": "modules.separator.width", "object": "bar" }
            ]
        }))
        .unwrap()
    }

    #[test]
    fn objects_are_named_by_their_first_segment() {
        assert_eq!(object_label("bar.frame.radius"), Some("Bar"));
        assert_eq!(object_label("surfaces.common.frame.radius"), Some("Popups"));
        assert_eq!(object_label("modules.bat.chip.enabled"), Some("Modules"));
        assert_eq!(object_label("palette.primary.500"), None);
        let registry = registry();
        assert_eq!(node_label(&registry, "bar"), "Bar");
        assert_eq!(node_label(&registry, "surfaces.flyout"), "Flyout");
    }

    #[test]
    fn only_is_never_said_of_all() {
        assert_eq!(only_words("the Flyout"), "Only the Flyout");
        assert_eq!(only_words("all popups"), "All popups");
        assert_eq!(only_words("all modules"), "All modules");
        assert_eq!(only_words("all Docks"), "All Docks");
        assert_eq!(only_words("every Battery"), "Every Battery");
        assert_eq!(only_words("in Docks"), "In Docks");
    }

    #[test]
    fn the_only_phrase_names_the_level_the_key_writes() {
        let registry = registry();
        let only = |id: &str| only_words(&only_phrase(&registry, id));
        // What the page says in its fourth zone, never a narrower word.
        assert_eq!(only("dock.background.grain.opacity"), "All Docks");
        assert_eq!(only("bar.background.grain.opacity"), "All Bars");
        assert_eq!(only("bar.modules.tray.gap"), "All Bars");
        assert_eq!(
            only("surfaces.common.background.grain.opacity"),
            "All popups"
        );
        assert_eq!(
            only("surfaces.flyout.background.grain.opacity"),
            "Only the Flyout"
        );
        assert_eq!(only("modules.bat.chip.background.color"), "Every Battery");
        assert_eq!(only("modules.common.chip.enabled"), "All modules");
        assert_eq!(only("modules.bat.icon.size"), "Every Battery");
        // A variation is the level `In Docks` of its root.
        assert_eq!(only("dock.modules.separator.width"), "In Docks");
        assert_eq!(only("bar.modules.separator.width"), "In Bars");
    }

    #[test]
    fn affects_reads_the_readers_the_compiled_registry_declares() {
        let registry = Registry::from_value(&loof_registry::Registry.to_json())
            .expect("the compiled registry");
        for id in ["shell.background.grain.opacity", "shell.neon.enabled"] {
            assert_eq!(
                affected_places(&registry, id),
                ["the Bar", "the Dock", "popups"],
                "{id}"
            );
        }
    }

    #[test]
    fn affects_reads_the_heirs_and_the_readers_of_a_shared_setting() {
        let registry = Registry::from_value(&serde_json::json!({
            "facets": [], "roots": [], "nodes": [], "macros": [],
            "params": [
                { "id": "shell.background.grain.opacity", "label": "Glass highlight", "kind": "number", "default": "1", "document": "theme", "level": "simple" },
                { "id": "bar.background.grain.opacity", "label": "Glass highlight", "kind": "number", "default": "{shell.background.grain.opacity}", "document": "theme", "level": "simple" },
                { "id": "dock.background.grain.opacity", "label": "Glass highlight", "kind": "number", "default": "{shell.background.grain.opacity}", "document": "theme", "level": "simple" },
                { "id": "surfaces.common.background.grain.opacity", "label": "Glass highlight", "kind": "number", "default": "{shell.background.grain.opacity}", "document": "theme", "level": "simple" },
                { "id": "shell.neon.intensity", "label": "Intensity", "kind": "number", "default": "1", "document": "theme", "level": "simple", "consumers": ["bar", "popup", "material"] },
                { "id": "dock.neon.intensity", "label": "Intensity", "kind": "number", "default": "{shell.neon.intensity}", "document": "theme", "level": "simple", "consumers": ["dock"] },
                { "id": "shell.custom-glass.blur", "label": "Blur", "kind": "number", "default": "1", "document": "theme", "level": "simple" }
            ]
        }))
        .unwrap();
        // Three heirs, popups included: the popups were forgotten by the fixed list.
        assert_eq!(
            affected_places(&registry, "shell.background.grain.opacity"),
            ["the Bar", "the Dock", "popups"]
        );
        // One heir, but the bar and the popups read the setting themselves; `material` is no object.
        assert_eq!(
            affected_places(&registry, "shell.neon.intensity"),
            ["the Bar", "the Dock", "popups"]
        );
        assert!(affected_places(&registry, "shell.custom-glass.blur").is_empty());
    }

    #[test]
    fn every_lever_of_the_theme_page_is_an_existing_setting_or_macro() {
        let registry = Registry::from_value(&loof_registry::Registry.to_json())
            .expect("the compiled registry");
        let sections: Vec<&str> = THEME_LEVERS.iter().map(|(section, _)| *section).collect();
        assert_eq!(
            sections,
            [
                "Colors",
                "Background",
                "Frame",
                "Density",
                "Text size",
                "Icons"
            ]
        );
        for (section, lever) in THEME_LEVERS {
            match lever {
                Lever::Decision(kind) => {
                    // The section is named as the decision reads on the page.
                    assert_eq!(kind.theme_label(), section);
                    let param = registry
                        .param(kind.param_id())
                        .unwrap_or_else(|| panic!("{section}: {}", kind.param_id()));
                    assert_eq!(param.document, "theme", "{section}");
                }
                Lever::Setting(id) => {
                    let param = registry
                        .param(id)
                        .unwrap_or_else(|| panic!("{section}: {id}"));
                    assert_eq!(param.document, "theme", "{section}");
                }
            }
        }
        // The corners of Frame and Density are written by the macros of the registry.
        assert!(registry.macro_by_id(ROUNDNESS_MACRO).is_some());
        assert!(registry.macro_by_id(DENSITY_MACRO).is_some());
        // The transparency of `Background` is a setting of the shared background, under the
        // material.
        assert!(
            registry
                .params()
                .iter()
                .any(|param| param.id.starts_with("shell.background.")
                    && param.id.contains("opacity")),
            "a transparency of the shared background"
        );
        // Every decision has its section, and no section is said twice.
        for kind in DecisionKind::ALL {
            assert_eq!(
                THEME_LEVERS
                    .iter()
                    .filter(|(_, lever)| *lever == Lever::Decision(kind))
                    .count(),
                1,
                "{kind:?}"
            );
        }
    }

    #[test]
    fn the_five_decisions_are_named_as_the_recipe_says() {
        let labels: Vec<&str> = DecisionKind::ALL.iter().map(|kind| kind.label()).collect();
        assert_eq!(labels, ["Palette", "Frame", "Density", "Material", "Icons"]);
        let params: Vec<&str> = DecisionKind::ALL
            .iter()
            .map(|kind| kind.param_id())
            .collect();
        assert_eq!(
            params,
            [
                "palette.primary.500",
                "shape.radius",
                "density.preset",
                "shell.background.material",
                "icons.pack"
            ]
        );
    }
}
