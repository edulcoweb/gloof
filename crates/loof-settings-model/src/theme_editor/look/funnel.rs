//! The funnel inspector: what the Look face shows for a [`Selection`],
//! as data.
//!
//! ```text
//! Theme › Dock › Items                       Every value        crumbs, then `Applies to`
//! Frosted dock writes part of this · Open                       band (only when a layer writes)
//! Set by Daylight · radius follows Default radius               phrase: one line, no counts
//! States  Rest · Attention                                      chips: Parts or States
//!   eight rows at most (the registry `summary`, the dead levers left out)
//! Effects  Dock app response · On here  Edit ›                       footer
//! ```
//!
//! [`Funnel::build`] reads the selection and the edited document ([`LookInput`]) and answers a
//! [`FunnelView`] the GPUI inspector draws without deciding anything.
//!
//! # What the funnel shows at each level
//!
//! | Level  | Chips                                                    | Rows                                        |
//! | ------ | -------------------------------------------------------- | ------------------------------------------- |
//! | object | `Parts` of the object, `+ Add module` on a Status bar or a Dock | the node's `summary`                  |
//! | part   | `States` when the part declares some; `Parts` for a popup surface (`Flyout`) or a part of a module that has some (`Indicators`) | the part's `summary` |
//! | second part | none (`Flyout › Background`, `Indicators › Open window`) | the sub-part's `summary`               |
//! | state  | the same `States`, the state selected                    | the state's own `summary`, its phrase       |
//!
//! - **Parts** are the child nodes that have at least one visible simple setting, minus the
//!   `composed` and `motion` nodes. The Dock and the Status bar have no module among them: their
//!   modules are the module's own page.
//! - The page of a module **placed** in an object lists what that object reads, and nothing else
//!   ([`read_by`]): in a Dock no `Chip` and no size `In a Bar`, in a Bar nothing `In a Dock`. Its
//!   `Flyout` is a popup, which has one value for the whole desktop: the part carries the selection of
//!   the module type's page and writes the Theme ([`written_in_theme`], [`PartChip::writes`]).
//! - The Status bar ends its parts with **`Module slots`**, which is not one of its
//!   nodes: what all the modules share, set from the Status bar. The part carries the selection of
//!   that page (`target`), so that its lines are the ones of that page's funnel
//!   ([`FunnelView::slots`]), and `Writes All modules.` ([`PartChip::writes`]). The chip is not one
//!   of these lines: it is the part `Chip` of that page, under `Module slots` as on the page,
//!   and its switch (`modules.common.chip.enabled`) is in its title. The Dock keeps no such
//!   part: its `Items` list the one line of the shared look it wears, `Hover color`
//!   (`dock.modules.common.hover.color`, in the `summary` of `dock.items`).
//! - **What all the modules share** (`Shared by all modules`, `modules.common`) is a page of its
//!   own with no level to choose: its `Radius`, `Padding` and `Hover color` on the page,
//!   `Chip`, `In a Status bar`, as its only part, its switch in its title, and what a Dock wears instead
//!   ([`FunnelView::lead`]). What differs on an object is a layer, which the page says
//!   ([`DIFFERENT_ON_SOME`]).
//! - A **module type** (`modules.bat`, placed or not on the desktop) lifts its `chip` part: the type
//!   *is* `Battery chip` for the Theme (step 6.2). A module that has more lists its own parts,
//!   then the ones the Dock and the Status bar keep for it (`dock.modules.<type>`,
//!   `bar.modules.<type>`; [`module_parts`]), each with its word: `Applications` reads `Adaptive icon
//!   contrast · Icons · Indicators · Window list · Size · Chip`, `Indicators` being `In a Dock` and
//!   `Size` `In a Status bar`. A node of those with settings only is one part, titled `Size` when they
//!   are all lengths and by its label otherwise; one with nodes below it is a part for each of them,
//!   and its own page lists their `Parts` and the settings it holds itself.
//! - A node with **no `summary`** (`bar.frame`) falls back to the simple settings of its subtree, in
//!   registry order, a `compose` node (four corners or sides) collapsed into one row
//!   ([`FunnelRow::block`]), and the same cap of eight.
//!
//! # The phrase
//!
//! One line, no counts, built from who wrote what ([`provenance`]) on the rows shown:
//!
//! | Situation                                              | Phrase                                                        |
//! | ------------------------------------------------------ | ------------------------------------------------------------- |
//! | a setting of the list is dead for want of a choice     | `Blur radius needs Custom Blur or Custom Glass`               |
//! | a state is selected                                    | the registry's phrase of the state                            |
//! | a document writes most of the rows                     | `Set by Daylight · material follows Shared background`       |
//! | …and some of them break a link               | `Set by Daylight · glass doesn't follow Shared background`    |
//! | …or keep a value of their own in a narrower level      | `Set by Daylight · main keeps its own background color`       |
//! | …and a layer above writes some                         | `Set by Daylight · Frosted dock sets its glass and border`    |
//! | most rows follow another setting                       | `Follows All popups · glass and border set by Daylight`      |
//! | …and the only rows written break that link             | `Follows Shared background · except background color`        |
//! | nobody wrote anything                                  | `Built-in defaults · Density changes them`                    |
//!
//! The exception comes before the rule, and the phrase never says that a line follows when it does
//! not: the layer above first, then the lines that break a link ([`RowModel::broken`]), then the
//! lines that follow. `glass` stands for the lines it names when all of them break the same link;
//! otherwise the phrase names each line.
//!
//! The chip of a module (`Battery chip`) starts it with `Status bar only`, and a page that lists
//! chip lines only with `Chip: Status bar only`: a Dock never draws it. A part the Dock or the
//! Status bar keeps for a module starts it with its word, `In a Dock` or `In a Status bar`, and so
//! does the chip of All modules.
//!
//! The Effects footer of `Applications` also names the Effects of the Dock that draw its marks, which
//! stay on the Dock too ([`effects_footer`]). The page of `Open window` says when the indicator is off
//! in `Options` ([`SettingsModel::hidden_note`]).
//!
//! # The crumbs
//!
//! `Theme › Dock › Items`, and for a module `Theme › Modules › Battery chip`: the `Modules` crumb leads
//! to the list of the modules (`Object::Modules`), a page with no funnel, and the trail of
//! a module type or of what all the modules share (`Theme › Modules › Shared by all modules`) already
//! goes through it.
//!
//! # Cost
//!
//! [`Funnel::build`] is meant to run **once per version of the draft** (and of the selection): the
//! view keeps the [`FunnelView`] until either changes. It reads the registry in three passes at most
//! (the parts: one scan of the nodes and an early-exit scan of the settings per candidate part, about
//! ten; the subtree of the current node: one scan of the settings; the opposite parts of a popup: the
//! same as the first), builds at most eight rows ([`build_row`]: tens of microseconds each, see its
//! cost) and reads one provenance per alias of the subtree for the phrase. On the compiled registry
//! (about 1,500 nodes and settings) that is well under a millisecond in release, a few milliseconds in
//! debug, and never touches the stacked values beyond the rows. The Effects footer is separate
//! ([`effects_footer`], [`FunnelView::with_effects`]): the Effects draft changes on its own, and its
//! catalog is parsed from the draft, so the view refreshes it without rebuilding the rest.

use std::ops::Deref;

use super::dead::{DeadReason, dead_lever};
use super::level::{feeds, level_key, level_of, owned_at, popup_only, reach_levels, read_by};
use super::row::{RowMark, RowModel, build_row, unique_labels};
use super::source::LookInput;
use super::tiers::TierSet;
use super::veil::{build_veil_row, veil_node_of, veil_under};
use crate::carve::{
    Level, Object, Reach, Selection, placed_parent, placed_sub_parts, registry_module_segment,
};
use crate::effects::{Assignment, Catalog, EffectInfo, EffectState, Target};
use crate::engine::{js_number_to_string, number_of};
use crate::nav::ObjectKind;
use crate::options::Target as OptionsTarget;
use crate::registry::{Compose, Node, Param, Registry, pure_alias};
use crate::state::SettingsModel;
use loof_style::popup_motion::PresentationKind;
use serde_json::Value;

/// The cap of a short list.
pub const MAX_ROWS: usize = 8;
/// The tile of the applications of a Dock, which a module wears too.
const DOCK_ITEMS: &str = "dock.items";

/// The funnel inspector. See the [module documentation](self).
pub struct Funnel;

impl Funnel {
    /// What the inspector shows for `selection`. The root and the Launcher have no Theme node: their
    /// view only holds the `Theme` crumb. Cost: see the module documentation.
    pub fn build(input: &LookInput<'_>, selection: &Selection) -> FunnelView {
        let registry = input.registry();
        let Some(object_node) = selection.object().theme_node() else {
            return FunnelView::empty(selection);
        };
        let lifted = lifted_chip(registry, selection);
        // `All popups` is the page of the Popups themselves.
        let part = selection
            .part()
            .filter(|part| *part != ALL_POPUPS)
            .map(str::to_owned)
            .or_else(|| lifted.clone());
        let node_id = part.clone().unwrap_or_else(|| object_node.clone());
        let node = registry.node(&node_id);
        let state = part
            .as_deref()
            .and_then(|part| registry.node(part))
            .zip(selection.state())
            .filter(|(_, key)| !key.eq_ignore_ascii_case(REST))
            .and_then(|(node, key)| node.states.iter().find(|state| state.id == key));

        let layer_kind = input.layer().map(|facts| facts.kind);
        let chips = chips_of(registry, selection, &object_node, part.as_deref());
        // A part of a module that has parts of its own (`Indicators`) lists the settings it holds
        // itself: the others are on the page of each part.
        let direct_only = selection.object().module_type_key().is_some()
            && part
                .as_deref()
                .is_some_and(|part| !sub_parts(registry, part).is_empty());
        // A part of a part (`Indicators › Counter`) is the last level: no other page lists what its
        // cap would leave out, so it has none.
        let last_level = selection.object().module_type_key().is_some()
            && node_id.rsplit_once('.').is_some_and(|(parent, _)| {
                sub_parts(registry, parent)
                    .iter()
                    .any(|(node, _)| *node == node_id)
            });
        let mut subtree = subtree_of(registry, &node_id);
        // What the template generated below a node of the Dock or of the Status bar
        // (`bar.modules.applications.icons`) is the module's own setting at the level of the
        // object: not a setting of this page.
        if node_id.starts_with("dock.modules.") || node_id.starts_with("bar.modules.") {
            subtree.retain(|param| param.generated_from.is_none());
        }
        // A module placed in an object has no row that the object never reads, even when its layer
        // holds a value for it.
        if let Object::Module { kind, .. } = selection.object() {
            let feeding = feeds(registry, *kind);
            subtree.retain(|param| popup_only(param) || read_by(registry, &feeding, *kind, param));
        }
        // `Icon color` leads the page of All modules and of a module that draws an icon in one
        // ink, after the `Icons` line the view puts first.
        // `Text size` follows it on the page of All modules and of a module that draws text.
        // A type whose only part is its chip is one page, whether the chip is named or not.
        let own_page = selection.part().is_none_or(|part| {
            lifted_chip_of(registry, selection.object()).as_deref() == Some(part)
        });
        let leads: Vec<String> = if own_page {
            [
                super::module_icons::icon_color_of(registry, selection.object()),
                text_size_of(registry, selection.object()),
            ]
            .into_iter()
            .flatten()
            .collect()
        } else {
            Vec::new()
        };
        let shown = shown_rows(
            input,
            node,
            &node_id,
            &subtree,
            state.map(|s| &s.summary),
            Lines {
                reach: level_of(selection, layer_kind).as_ref(),
                direct_only,
                leads,
                cap: if last_level { usize::MAX } else { MAX_ROWS },
            },
        );
        let layer = layer_over_node(input, &subtree);

        let crumbs = crumbs_of(registry, selection, lifted.as_deref(), state);
        let last_crumb = crumbs.last().map(|crumb| crumb.label.clone());
        // A module type is named by its crumb (`Battery chip`), and so is the page of a kind of popup
        // (`Flyout`); anything else by its node.
        let title = state
            .map(|state| state.label.clone())
            .or_else(|| {
                let module = selection.object().module_type_key().is_some()
                    || (matches!(selection.object(), Object::Popups)
                        && part.is_none()
                        && selection.reach() != &Reach::Parent);
                match node {
                    Some(node) if !module => Some(node.label.clone()),
                    _ => last_crumb.clone(),
                }
            })
            .unwrap_or_default();
        // A part with nothing below it says what is missing; a container says who wrote it.
        let leaf = part.is_some() && !matches!(chips, Chips::Parts { .. });
        let mut phrase = phrase_of(&shown, state, leaf);
        // The page of a chip, or of a part the Dock or the Status bar keeps for a module, says it; All
        // modules lists the chip settings first and then the parts Docks share, so there the words
        // name what they are about.
        let chip_note = if let Some(word) = part_word(registry, &node_id) {
            Some(word.to_owned())
        } else if !shown.rows.is_empty()
            && shown
                .rows
                .iter()
                .all(|row| status_bar_only(registry, &row.row.id))
        {
            Some(format!("Chip: {STATUS_BAR_ONLY}"))
        } else {
            None
        };
        if let Some(note) = chip_note {
            phrase = if phrase.is_empty() {
                note
            } else {
                format!("{note} · {phrase}")
            };
        }
        let every_scope = Some(EveryScope {
            node: node_id.clone(),
            label: last_crumb.unwrap_or_default(),
        });
        let levels = levels_view(input, selection, &subtree, node.map_or("", |n| &n.label));
        let (slots, lead) = shared_extras(selection, &shown.rows);
        FunnelView {
            title,
            node: Some(node_id),
            crumbs,
            band: layer.as_ref().map(LayerWrites::band),
            phrase,
            levels,
            chips,
            rows: shown.rows,
            effects: Vec::new(),
            every_scope,
            slots,
            lead,
        }
    }
}

impl SettingsModel {
    /// The funnel of `selection` on the edited Theme, with the Effects footer: [`Funnel::build`]
    /// and [`FunnelView::with_effects`] on the draft. The caller caches it by draft version.
    pub fn funnel(&self, selection: &Selection) -> FunnelView {
        let input = self.look_input_at(selection);
        // The Effects the Theme carries are read from it and from the layers.
        let catalog = self.effects_catalog();
        let mut view = Funnel::build(&input, selection).with_effects(
            selection,
            &catalog,
            &self.effect_assignments(),
        );
        // An Effect with nothing to play on this object is not listed (owner's review of 5 Dec).
        view.effects.retain(|line| {
            catalog
                .effect(&line.effect_id)
                .is_none_or(|effect| self.effect_fits(effect, selection.object()))
        });
        view
    }

    /// What the page of `selection` says when what it sets is not drawn because of an option of the
    /// module: `Hidden: Open window is off in Options.`, with the write that
    /// turns it on. Read from the configuration, which the funnel's cache does not follow, so it is
    /// asked for each frame; `None` on any other page, and where the option does not apply (a module
    /// in a Status bar).
    pub fn hidden_note(&self, selection: &Selection) -> Option<HiddenNote> {
        let part = selection.part()?;
        let (_, module_type, key) = HIDDEN_BY.iter().find(|(node, ..)| *node == part)?;
        let target = module_options_target(selection, module_type)?;
        let field = crate::options::field_in(
            self.registry(),
            self.config_schema(),
            self.config().draft(),
            &target,
            key,
        )?;
        let on = field.explicit.as_ref().or(field.inherited.as_ref());
        if on.is_some_and(|value| crate::objects::loosely_equal(value, &Value::Bool(true))) {
            return None;
        }
        Some(HiddenNote {
            text: format!("Hidden: {} is off on its page.", field.label),
            action: "Turn on",
            write: crate::options::committed_value(&field, Value::Bool(true)),
            target,
            key: (*key).to_owned(),
        })
    }
}

/// Where the options of the module of type `module_type` that `selection` is the page of are written:
/// its place in an instance, or the defaults of its type. `None` on any other page.
pub(super) fn module_options_target(
    selection: &Selection,
    module_type: &str,
) -> Option<OptionsTarget> {
    match selection.object() {
        Object::Module {
            kind,
            instance,
            zone,
            index,
            module_type: placed,
        } if placed == module_type => Some(OptionsTarget::Occurrence {
            kind: *kind,
            name: instance.clone(),
            zone: *zone,
            index: *index,
        }),
        Object::ModuleType {
            module_type: placed,
        } if placed == module_type => Some(OptionsTarget::ModuleDefaults(placed.clone())),
        _ => None,
    }
}

/// The page of a part that is not drawn while an option of the module is off: its node, the module
/// type and the key of the option, in the configuration.
const HIDDEN_BY: [(&str, &str, &str); 2] = [
    (
        "dock.modules.applications.indicators.open-window",
        "applications",
        "show_open_indicator",
    ),
    (
        "dock.modules.applications.indicators.counter",
        "applications",
        "show_window_counter",
    ),
];

/// The style of the window counter (`window_counter`) that does not draw with the Theme setting
/// `key`: the size of the number says nothing of dots, nor the gap between dots of a number. `None`
/// for a setting both draw with (`Edge offset`, `Radius`), and for any other setting.
pub fn counter_style_without(key: &str) -> Option<&'static str> {
    let setting = key.strip_prefix("dock.modules.applications.indicators.counter.")?;
    match setting.split('.').next()? {
        "dot" => Some("number"),
        "background-color" | "text-color" | "number-size" | "padding" | "shadow" => Some("dots"),
        _ => None,
    }
}

/// `Hidden: Open window is off in Options.` and its `Turn on`.
#[derive(Clone, Debug, PartialEq)]
pub struct HiddenNote {
    pub text: String,
    /// The word that acts.
    pub action: &'static str,
    /// Where the option is written (the occurrence the page edits, or the defaults of the type) and
    /// its key.
    pub target: OptionsTarget,
    pub key: String,
    /// What to write: `true`, or nothing when the option then inherits it ([`crate::options::committed_value`]).
    pub write: Option<Value>,
}

const REST: &str = "rest";
/// The node of what every popup shares.
const ALL_POPUPS: &str = "surfaces.common";
/// What the page says of a module's chip: only the Status bar draws it.
pub const STATUS_BAR_ONLY: &str = "Bar only";
/// What the page of a part the Dock keeps for a module says.
pub const IN_A_DOCK: &str = "In a Dock";
/// What the page of a part the Status bar keeps for a module says.
pub const IN_A_STATUS_BAR: &str = "In a Bar";
/// The part of the Status bar that sets what all the modules share.
pub const MODULE_SLOTS: &str = "Module slots";
/// What `Module slots` says first, and the word that narrows it to the Status bars.
pub const WRITES_ALL_MODULES: &str = "Writes All modules.";
/// What the page of what all the modules share says last: where a difference is made.
pub const DIFFERENT_ON_SOME: &str = "Different on some objects? Open one and choose Only";
/// What the page of the Docks level says of the look of a module on a Dock, and the way to `Items`.
pub const DOCK_WEARS_ITEMS: &str = "On a Dock, a module wears the tile of Items.";
pub const OPEN_ITEMS: &str = "Open Items";
/// What all the modules share, its chip and the first line of it.
const SHARED: &str = "modules.common";

/// What the `Flyout` of a module placed in an object says first: where it writes.
pub const SAME_EVERYWHERE: &str = "The same on every Dock and Bar.";

/// `key` has one value for the whole desktop, whatever the page that shows it: a gesture on it writes
/// the Theme even while the page writes for this object only
/// ([`crate::state::SettingsModel::look_doc`]). It is what all the modules share (`modules.common.*`,
/// which a Bar lists as its `Module slots`), and the Flyout of a module, a popup that the layer of an
/// object never reaches.
pub fn written_in_theme(registry: &Registry, key: &str) -> bool {
    shared_by_all_modules(key)
        || (key.starts_with("modules.") && registry.param(key).is_some_and(popup_only))
}

/// `key` is a setting of what all the modules share.
fn shared_by_all_modules(key: &str) -> bool {
    key.strip_prefix(SHARED)
        .is_some_and(|rest| rest.starts_with('.'))
}
const SHARED_CHIP: &str = "modules.common.chip";
/// The setting that heads the line `Padding` of the shared look: a single-control module has a
/// padding on each side, and the line sets both, like the sides of a frame (`compose` needs four).
const PADDING_HEAD: &str = "modules.common.padding.right";

/// The words a part carries: `Status bar only` for the chip of a module, `In a Dock` or `In a
/// Status bar` for what the object keeps for a module, and `In a Status bar` for the shared chip.
fn part_word(registry: &Registry, node: &str) -> Option<&'static str> {
    // The chip of what all the modules share is set for a Status bar.
    if node == SHARED_CHIP {
        return Some(IN_A_STATUS_BAR);
    }
    if status_bar_only(registry, node) {
        return Some(STATUS_BAR_ONLY);
    }
    if node.starts_with("dock.modules.") {
        Some(IN_A_DOCK)
    } else if node.starts_with("bar.modules.") {
        Some(IN_A_STATUS_BAR)
    } else {
        None
    }
}

/// The chip of a module, as a node (`modules.bat.chip`) or as one of its settings
/// (`modules.common.chip.radius`): the registry has the Status bar alone read `modules.common.chip.*`
/// (`consumers`), a Dock never wraps a module in a chip.
fn status_bar_only(registry: &Registry, node: &str) -> bool {
    let Some((_, part)) = node
        .strip_prefix("modules.")
        .and_then(|rest| rest.split_once('.'))
    else {
        return false;
    };
    if part != "chip" && !part.starts_with("chip.") {
        return false;
    }
    let common = format!("modules.common.{part}");
    let prefix = format!("{common}.");
    let mut consumers = registry
        .params()
        .iter()
        .filter(|param| param.id == common || param.id.starts_with(&prefix))
        .flat_map(|param| param.consumers.iter())
        .peekable();
    consumers.peek().is_some() && consumers.all(|consumer| consumer == "bar")
}

// ---------------------------------------------------------------------------------------------
// The view
// ---------------------------------------------------------------------------------------------

/// Everything the inspector draws.
#[derive(Clone, Debug, PartialEq)]
pub struct FunnelView {
    /// The title: the label of the object, the part or the state.
    pub title: String,
    /// The Theme node the rows hang from (the object's, or the part's); `None` at the root.
    pub node: Option<String>,
    /// `Theme › Dock › Items`, each with the selection a click leads to.
    pub crumbs: Vec<FunnelCrumb>,
    /// `Frosted dock writes part of this · Open`: only when an active layer writes a key of the node.
    pub band: Option<LayerBand>,
    /// The state phrase: one line, no counts. Empty when there is nothing to say.
    pub phrase: String,
    /// `Applies to`: the level the rows write and the ones the page offers.
    pub levels: LevelsView,
    pub chips: Chips,
    /// At most [`MAX_ROWS`] lines, dead levers left out and labels unique (P12, P13). A part of a
    /// part (`Indicators › Counter`) lists them all.
    pub rows: Vec<FunnelRow>,
    /// The Effects footer. Empty until [`FunnelView::with_effects`] fills it.
    pub effects: Vec<EffectLine>,
    /// What `Every value` is bounded to when opened from here (spec step 2.11).
    pub every_scope: Option<EveryScope>,
    /// On the page of what all the modules share, at the parent: the lines the Status bar shows as its
    /// `Module slots` (the page's own lines; its chip is the part `Chip`). Empty on any other page.
    pub slots: Vec<FunnelRow>,
    /// A sentence of the page and the word that leads from it: on `Docks`, what a module wears on a
    /// Dock and `Open Items`. `None` on any other page.
    pub lead: Option<Lead>,
}

impl FunnelView {
    fn empty(selection: &Selection) -> Self {
        let crumbs = vec![FunnelCrumb {
            label: "Theme".to_owned(),
            target: Selection::root().with_face(selection.face()),
            current: true,
        }];
        Self {
            title: "Theme".to_owned(),
            node: None,
            crumbs,
            band: None,
            phrase: String::new(),
            levels: LevelsView::default(),
            chips: Chips::None,
            rows: Vec::new(),
            effects: Vec::new(),
            every_scope: None,
            slots: Vec::new(),
            lead: None,
        }
    }

    /// The footer for this view's selection ([`effects_footer`]).
    #[must_use]
    pub fn with_effects(
        mut self,
        selection: &Selection,
        catalog: &Catalog,
        assignments: &[Assignment],
    ) -> Self {
        self.effects = effects_footer(selection, catalog, assignments);
        self
    }
}

/// A link of the breadcrumb.
#[derive(Clone, Debug, PartialEq)]
pub struct FunnelCrumb {
    pub label: String,
    /// What a click selects.
    pub target: Selection,
    /// The last crumb: where we are.
    pub current: bool,
}

/// `<layer> writes part of this · Open`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayerBand {
    pub layer_id: String,
    pub layer_name: String,
    /// `Frosted dock writes part of this`.
    pub text: String,
    /// The action next to the text; it opens the layer for editing.
    pub action: &'static str,
}

/// `Applies to`: the level the rows of the page write, and the levels it offers. The
/// parent is on the left and is where a page opens; the segment changes the level, never the object.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LevelsView {
    /// `[All popups][Flyout][Overlay][Panel]`, parent first. Empty when nothing narrower exists
    /// here: the page says it ([`LevelsView::says`]) or says nothing.
    pub segments: Vec<LevelSegment>,
    /// What the page says in place of the segment: `Geometry is set on each popup`. Empty otherwise.
    pub says: String,
}

/// A segment of `Applies to`.
#[derive(Clone, Debug, PartialEq)]
pub struct LevelSegment {
    /// A stable key for the control: `parent`, or the key of the narrower level.
    pub key: String,
    pub reach: Reach,
    pub label: String,
    /// The current level.
    pub selected: bool,
    /// A narrower level with values of its own: the `●`.
    pub owned: bool,
    /// The selection the segment leads to: the same object and part, the level changed.
    pub target: Selection,
}

/// The chip row under the phrase.
#[derive(Clone, Debug, PartialEq)]
pub enum Chips {
    None,
    /// `Parts  Background · Frame · Items · Applications · Tray · + Add module`.
    Parts {
        parts: Vec<PartChip>,
        /// `+ Add module`: a Status bar or a Dock, at the object level. The action itself is the
        /// Options face's (`Add`).
        add_module: bool,
    },
    /// `States  Rest · Attention`.
    States(Vec<StateChip>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct PartChip {
    /// The Theme node of the part.
    pub node: String,
    pub label: String,
    /// The selection a click leads to.
    pub target: Selection,
    /// The part is the current one (a module type with several parts).
    pub selected: bool,
    /// What the part is for, beside its title: `Status bar only` (the chip of a module), `In a
    /// Dock`, `In a Status bar` (what the object keeps for a module).
    pub word: Option<&'static str>,
    /// What an unfolded part says before its lines when it sets what another page holds (`Module
    /// slots`, and the `Flyout` of a placed module): where it writes.
    pub writes: Option<&'static str>,
}

/// A sentence and the word that leads from it to the selection it speaks of: `Writes All modules.`
/// and `On a Dock, a module wears the tile of Items.` and `Open Items`.
#[derive(Clone, Debug, PartialEq)]
pub struct Lead {
    pub text: &'static str,
    /// The word that acts.
    pub action: &'static str,
    /// What the word opens.
    pub target: Selection,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StateChip {
    /// The key of the state; `rest` for the implicit one.
    pub key: String,
    pub label: String,
    pub target: Selection,
    pub selected: bool,
}

/// A line of the short list: a setting, or a `compose` block shown as one line.
#[derive(Clone, Debug, PartialEq)]
pub struct FunnelRow {
    /// The line. For a block, the first member's, with the block's label, reading and mark.
    pub row: RowModel,
    /// Set for a `compose` node (four corners or sides): the members the control edits together.
    pub block: Option<ComposeBlock>,
}

impl Deref for FunnelRow {
    type Target = RowModel;
    fn deref(&self) -> &RowModel {
        &self.row
    }
}

/// A `compose` node shown as one row.
#[derive(Clone, Debug, PartialEq)]
pub struct ComposeBlock {
    /// The compose node (`bar.frame.padding`).
    pub node: String,
    pub kind: Compose,
    /// The settings of its four sides or corners, in registry order.
    pub members: Vec<String>,
    /// One row per member, in the order of `members`, each labelled with its own side or corner
    /// (`Top`, `Bottom left`): what a per-side editor draws. Empty on a candidate not yet built.
    pub rows: Vec<RowModel>,
    /// The members' effective values are not all equal. The head row then keeps reading the values
    /// joined (`0 · 0 · 1 · 0 px`), and the view disables the shared control: its value and its first
    /// edit would be those of the first member alone. Equal values behind different written texts
    /// (`{shape.radius}` and `8px`) are not a split.
    pub split: bool,
}

/// The node `Every value` is bounded to, and how the view names it (`Dock · every key, with its
/// source`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EveryScope {
    pub node: String,
    pub label: String,
}

/// `Effects  Dock app response · On here  Edit ›`: an Effect that applies to this kind of object.
#[derive(Clone, Debug, PartialEq)]
pub struct EffectLine {
    /// The id `Edit ›` opens.
    pub effect_id: String,
    pub name: String,
    pub state: EffectState,
    /// The state in words: `On here`, `On in Flyouts and Panels` (all the popups), `Off`.
    pub text: String,
}

impl EffectLine {
    /// `Dock app response · On here`.
    pub fn line(&self) -> String {
        format!("{} · {}", self.name, self.text)
    }
}

// ---------------------------------------------------------------------------------------------
// Effects
// ---------------------------------------------------------------------------------------------

/// The Effects that apply to the kind of object `selection` is on (the Dock, the Status bar, a popup
/// surface: [`related_effects_target`](crate::theme_editor::flow::related_effects_target)), each
/// with its state here. Empty for any other object.
///
/// « Here » is the object that was designated: on a Dock, the Effects that reach that Dock. An Effect
/// scoped to one other Dock reads `Not applied to this Dock`, not `On here`. Only the type (no
/// instance) reads `On here` as soon as one object of the kind has it.
///
/// The page of `Applications` lists the Effects of the Dock that draw its marks as well
/// ([`MODULE_EFFECTS`]): they stay on the Dock, and « here » is the Dock it sits in.
pub fn effects_footer(
    selection: &Selection,
    catalog: &Catalog,
    assignments: &[Assignment],
) -> Vec<EffectLine> {
    if let Some(ids) = module_effects(selection) {
        let kind = Some(ObjectKind::Dock);
        let instance = match selection.object() {
            Object::Module {
                kind: ObjectKind::Dock,
                instance,
                ..
            } => Some(instance.as_str()),
            _ => None,
        };
        return ids
            .iter()
            .filter_map(|id| catalog.effects.iter().find(|effect| effect.id == *id))
            .map(|effect| {
                let assignment = assignments.iter().find(|a| a.effect == effect.id);
                let state = catalog.state(effect, assignment);
                EffectLine {
                    effect_id: effect.id.clone(),
                    name: effect.name.clone(),
                    state,
                    text: object_text(kind, instance, catalog, effect, assignment, state),
                }
            })
            .collect();
    }
    if matches!(selection.object(), Object::Popups) {
        return popups_effects(selection, catalog, assignments);
    }
    let Some(object) = effects_object(selection) else {
        return Vec::new();
    };
    let Some((target, presentation)) = crate::theme_editor::flow::related_effects_target(&object)
    else {
        return Vec::new();
    };
    catalog
        .effects
        .iter()
        .filter(|effect| {
            effect
                .targets
                .iter()
                .any(|candidate| candidate.wire() == target)
        })
        .map(|effect| {
            let assignment = assignments.iter().find(|a| a.effect == effect.id);
            let state = catalog.state(effect, assignment);
            let text = match presentation {
                Some(kind) => presentation_text(assignment, kind, state),
                None => {
                    let instance = match selection.object() {
                        Object::Instance { name, .. } => Some(name.as_str()),
                        _ => None,
                    };
                    let kind = selection.object().kind();
                    object_text(kind, instance, catalog, effect, assignment, state)
                }
            };
            EffectLine {
                effect_id: effect.id.clone(),
                name: effect.name.clone(),
                state,
                text,
            }
        })
        .collect()
}

/// The Effects of the Dock that draw the marks of a module, by module type: they are the module's
/// to name besides the Dock's. A short table: only `Applications` draws on the Dock
/// icons with Effects of the Dock's.
const MODULE_EFFECTS: [(&str, &[&str]); 1] = [("applications", &["gloof-dock-app-response"])];

/// The Effects `selection` names besides those of its object, when it is a module that has some.
fn module_effects(selection: &Selection) -> Option<&'static [&'static str]> {
    let module_type = selection.object().module_type_key()?;
    MODULE_EFFECTS
        .iter()
        .find_map(|(module, ids)| (*module == module_type).then_some(*ids))
}

/// The node `related_effects_target` is asked about: `dock`, `bar`, `surfaces.flyout`…
fn effects_object(selection: &Selection) -> Option<String> {
    match selection.object() {
        Object::Type { kind } | Object::Instance { kind, .. } => Some(kind.theme_node().to_owned()),
        _ => None,
    }
}

/// The popup surface a page of the Popups is about: the Flyout, the Panel or the Overlay when a part
/// of it is open (`surfaces.flyout.background`) or when its level is entered; `None` for all the
/// popups (the page itself, or `All popups`).
pub fn popup_kind(selection: &Selection) -> Option<PresentationKind> {
    let named = |word: &str| {
        PresentationKind::ALL
            .into_iter()
            .find(|kind| kind.name() == word)
    };
    // A part of one kind names it; a part every popup shares is at the level of the page.
    let of_part = selection.part().and_then(|part| {
        let mut segments = part.split('.');
        match (segments.next(), segments.next()) {
            (Some("surfaces"), Some(word)) => named(word),
            _ => None,
        }
    });
    of_part.or_else(|| match selection.reach() {
        Reach::Narrow(key) => named(key),
        Reach::Parent => None,
    })
}

/// The Effects of the page of the Popups: those that target the popup surfaces, as the pages
/// of the Dock and of the Bar list theirs, each with its state in words. On a popup (a part of it, or
/// its level) the state is that popup's; on all of them it names the popups the Effect applies to.
fn popups_effects(
    selection: &Selection,
    catalog: &Catalog,
    assignments: &[Assignment],
) -> Vec<EffectLine> {
    let kind = popup_kind(selection);
    catalog
        .effects
        .iter()
        .filter(|effect| {
            effect
                .targets
                .iter()
                .any(|candidate| candidate.wire() == "surfaces")
        })
        .map(|effect| {
            let assignment = assignments.iter().find(|a| a.effect == effect.id);
            let state = catalog.state(effect, assignment);
            let text = match kind {
                Some(kind) => presentation_text(assignment, kind, state),
                None => popups_text(assignment, state),
            };
            // An Effect on for the Docks alone is not active on the popups: it is not counted there.
            let reaches = assignment.is_some_and(|assignment| {
                PresentationKind::ALL
                    .into_iter()
                    .filter(|candidate| kind.is_none_or(|kind| kind == *candidate))
                    .any(|candidate| assignment.applies_to_presentation(candidate))
            });
            let state = if state.is_applied() && !reaches {
                EffectState::EnabledWithoutSurface
            } else {
                state
            };
            EffectLine {
                effect_id: effect.id.clone(),
                name: effect.name.clone(),
                state,
                text,
            }
        })
        .collect()
}

/// The state of an Effect on all the popups: `Off`, `On in Flyouts and Panels`, or that it is on
/// and applies to none of them.
fn popups_text(assignment: Option<&Assignment>, state: EffectState) -> String {
    let Some(assignment) = assignment.filter(|assignment| assignment.enabled) else {
        return "Off".to_owned();
    };
    let names: Vec<String> = PresentationKind::ALL
        .into_iter()
        .filter(|kind| assignment.applies_to_presentation(*kind))
        .map(|kind| format!("{}s", capitalized(kind.name())))
        .collect();
    match names.as_slice() {
        [] if state.is_applied() => "Not applied to the popups".to_owned(),
        [] => "On, but it applies to no popup".to_owned(),
        [only] => format!("On in {only}"),
        [head @ .., last] => format!("On in {} and {last}", head.join(", ")),
    }
}

fn presentation_text(
    assignment: Option<&Assignment>,
    kind: PresentationKind,
    state: EffectState,
) -> String {
    let Some(assignment) = assignment.filter(|assignment| assignment.enabled) else {
        return "Off".to_owned();
    };
    // The page of one kind of popup says nothing of the others: its switch acts on it alone
    // (design review of 5 Dec).
    if assignment.applies_to_presentation(kind) {
        return "On here".to_owned();
    }
    if state.is_applied() {
        return format!("Not applied to {}s", capitalized(kind.name()));
    }
    "On, but it applies to no popup".to_owned()
}

fn object_text(
    kind: Option<ObjectKind>,
    instance: Option<&str>,
    catalog: &Catalog,
    effect: &EffectInfo,
    assignment: Option<&Assignment>,
    state: EffectState,
) -> String {
    let name = kind.map_or("surface", ObjectKind::singular);
    match (state, assignment) {
        (EffectState::Inactive, _) | (_, None) => "Off".to_owned(),
        (EffectState::EnabledWithoutSurface, _) => format!("On, but it applies to no {name}"),
        (EffectState::Applied { .. }, Some(assignment)) => {
            let target = match kind {
                Some(ObjectKind::Dock) => Target::Dock,
                Some(ObjectKind::StatusBar) => Target::Bar,
                None => return "On here".to_owned(),
            };
            // On an instance, « here » is that instance: an Effect scoped to another Dock does not
            // reach this one.
            let surfaces = catalog.effect_surfaces(effect, assignment);
            let of_kind = || surfaces.iter().filter(|surface| surface.kind == target);
            if of_kind().any(|surface| instance.is_none_or(|name| surface.id == name)) {
                "On here".to_owned()
            } else if instance.is_some() && of_kind().next().is_some() {
                format!("Not applied to this {name}")
            } else {
                format!("Not applied to the {name}")
            }
        }
    }
}

fn capitalized(word: &str) -> String {
    let mut chars = word.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------------------------
// The registry side: subtree, parts, rows
// ---------------------------------------------------------------------------------------------

/// A setting the funnel lists: simple, in the Theme, not orphan, not derived, and not under
/// a `composed` or `motion` node.
fn visible(param: &Param) -> bool {
    param.in_theme_editor()
        && param.level == "simple"
        && param.status != "orphan"
        && !param.derived
        && !excluded(&param.id)
        // The variation of an excluded key in a Dock or a Bar (`dock.modules.vol.icon`) is excluded
        // with it: the page of a Dock listed it as a raw text field once the `Icons` line of a
        // module placed in that Dock had written it (owner's review of 26 Nov).
        && !param.generated_from.as_deref().is_some_and(excluded)
}

/// `composed` and `motion` nodes are never parts, and nothing under them is listed.
fn excluded(id: &str) -> bool {
    // The icon keys have no line of their own. `icons.pack` is the `Icons` decision of the
    // recipe, and `modules.<type>.icon` with its `.pack` are the one `Icons` line of the module's
    // page, which opens the icon modal (`carve::look::module_icons`): the funnel lists neither, so
    // that the page shows one line and not the raw keys.
    // `modules.system-menu.action-icon.<id>` and `modules.start.icon` are in the same case.
    let mut segments = id.split('.');
    let icon_pack = id == "icons"
        || id.starts_with("icons.")
        || (segments.next() == Some("modules")
            && matches!(segments.nth(1), Some("icon" | "action-icon")));
    icon_pack
        || id
            .split('.')
            .any(|segment| matches!(segment, "composed" | "motion"))
}

/// The Theme settings under `node`, in registry order (any level: the band reads advanced keys too).
fn subtree_of<'a>(registry: &'a Registry, node: &str) -> Vec<&'a Param> {
    let prefix = format!("{node}.");
    registry
        .params()
        .iter()
        .filter(|param| param.in_theme_editor() && param.id.starts_with(&prefix))
        .collect()
}

/// The settings a page lists under `node` (simple, visible), in registry order.
fn visible_under<'a>(registry: &'a Registry, node: &str) -> impl Iterator<Item = &'a Param> {
    subtree_of(registry, node)
        .into_iter()
        .filter(|param| visible(param))
}

/// The settings a page lists under `node` (simple, visible), by id.
pub fn subtree_ids(registry: &Registry, node: &str) -> Vec<String> {
    visible_under(registry, node)
        .map(|param| param.id.clone())
        .collect()
}

/// The nodes one segment under `parent`, in registry order.
fn children_of<'a>(registry: &'a Registry, parent: &str) -> impl Iterator<Item = &'a Node> {
    let prefix = format!("{parent}.");
    registry.nodes().iter().filter(move |node| {
        node.id
            .strip_prefix(&prefix)
            .is_some_and(|rest| !rest.is_empty() && !rest.contains('.'))
    })
}

fn has_visible_param(registry: &Registry, node: &str) -> bool {
    let prefix = format!("{node}.");
    !excluded(node)
        && registry
            .params()
            .iter()
            .any(|param| param.id.starts_with(&prefix) && visible(param))
}

/// The parts under `parent`: its children with a visible setting. The modules of a Dock or of a
/// Status bar (`dock.modules`) are no part of it: they are the module's.
fn parts_under(registry: &Registry, parent: &str) -> Vec<(String, String)> {
    let modules = format!("{parent}.modules");
    children_of(registry, parent)
        .filter(|child| child.id != modules)
        .filter(|child| !excluded(&child.id) && has_visible_param(registry, &child.id))
        .map(|child| (child.id.clone(), child.label.clone()))
        .collect()
}

/// The parts of the page of a module, `(node, title)`: its own, then the ones the Dock
/// and the Status bar keep for it, so that a module is set in one place whatever the object it sits
/// in. The order is that of what the module draws: its icons, the marks on them, what a hover opens,
/// the Status bar's sizes, and last the chip, which only a Status bar draws.
///
/// A node of the Dock or of the Status bar that has nodes below it is a container, and each of them
/// is a part (`Indicators`); one that has settings only is a part itself ([`leaf_title`]).
/// What the template generated from the module's own nodes (`dock.modules.applications.icons`) is a
/// level of `Applies to` and no part.
fn module_parts(registry: &Registry, segment: &str) -> Vec<(String, String)> {
    let chip = format!("modules.{segment}.chip");
    let (own, chips): (Vec<_>, Vec<_>) = parts_under(registry, &format!("modules.{segment}"))
        .into_iter()
        .partition(|(node, _)| *node != chip);
    let (mut dock, mut bar) = (Vec::new(), Vec::new());
    for (object, group) in [("dock", &mut dock), ("bar", &mut bar)] {
        let base = format!("{object}.modules.{segment}");
        let Some(node) = registry.node(&base).filter(|n| n.generated_from.is_none()) else {
            continue;
        };
        let below: Vec<(String, String)> = children_of(registry, &base)
            .filter(|child| child.generated_from.is_none() && !excluded(&child.id))
            .filter(|child| has_visible_param(registry, &child.id))
            .map(|child| (child.id.clone(), child.label.clone()))
            .collect();
        if !below.is_empty() {
            group.extend(below);
        } else if has_visible_param(registry, &base) {
            group.push((base.clone(), leaf_title(registry, node)));
        }
    }
    // What a hover opens follows what is drawn on the icons, so it comes after the Dock's marks.
    let (late, mut parts): (Vec<_>, Vec<_>) = own
        .into_iter()
        .partition(|(node, _)| LATE.contains(&node.as_str()));
    parts.extend(dock);
    parts.extend(late);
    parts.extend(bar);
    parts.extend(chips);
    parts
}

/// The parts the page of `object` lists for the module of `module_type`: [`module_parts`], without the
/// icon treatment on the page of the type, whose `Defaults` are those of the module and not of an
/// object it is placed in, and on the page of a placed module without the parts its
/// object never reads.
fn module_parts_of(
    registry: &Registry,
    object: &Object,
    module_type: &str,
) -> Vec<(String, String)> {
    let mut parts = module_parts(registry, registry_module_segment(module_type));
    match object {
        Object::ModuleType { .. } => {
            parts.retain(|(node, _)| !super::icon_treatment::is_treatment_part(node));
        }
        Object::Module { kind, .. } => {
            let feeding = feeds(registry, *kind);
            parts.retain(|(node, _)| {
                visible_under(registry, node)
                    .any(|param| popup_only(param) || read_by(registry, &feeding, *kind, param))
            });
        }
        _ => {}
    }
    parts
}

/// The parts of a module that come after the marks the Dock draws on its icons.
const LATE: [&str; 1] = ["modules.applications.previews"];

/// The title of a node of the Dock or of the Status bar that holds settings only
/// (`bar.modules.applications`, `dock.modules.tray`): `Size` when they are all lengths (a size, a
/// spacing), its label otherwise. The word beside it says in which object.
fn leaf_title(registry: &Registry, node: &Node) -> String {
    let prefix = format!("{}.", node.id);
    let mut settings = registry
        .params()
        .iter()
        .filter(|param| {
            // Its own: what the template generated below it (`…applications.icons.tint`) is not.
            param
                .id
                .strip_prefix(&prefix)
                .is_some_and(|rest| !rest.contains('.'))
                && visible(param)
        })
        .peekable();
    if settings.peek().is_some() && settings.all(|param| param.kind == "length") {
        "Size".to_owned()
    } else {
        node.label.clone()
    }
}

/// How the funnel names a part (`Size` for `bar.modules.applications`): the label of the node, except
/// for a node of the Dock or of the Status bar that holds settings only ([`leaf_title`]).
pub fn part_label(registry: &Registry, node: &str) -> Option<String> {
    let found = registry.node(node)?;
    let leaf = of_leaf_module(node)
        && found.generated_from.is_none()
        && children_of(registry, node).all(|child| child.generated_from.is_some());
    Some(if leaf {
        leaf_title(registry, found)
    } else {
        found.label.clone()
    })
}

/// A node `dock.modules.<segment>` or `bar.modules.<segment>` (three segments).
fn of_leaf_module(node: &str) -> bool {
    let segments: Vec<&str> = node.split('.').collect();
    matches!(segments.as_slice(), ["dock" | "bar", "modules", _])
}

/// The parts below a first-level part of a module's page (`Indicators`: `Open window`, `Focus`,
/// `Counter`): the nodes under it that have a visible setting, in the order the selection lists them.
/// None for a part that is not a node of the Dock or of the Status bar, or that is already a second
/// level.
fn sub_parts(registry: &Registry, part: &str) -> Vec<(String, String)> {
    let segments: Vec<&str> = part.split('.').collect();
    if !matches!(segments.as_slice(), ["dock" | "bar", "modules", _, _]) {
        return Vec::new();
    }
    let mut below: Vec<(String, String)> = children_of(registry, part)
        .filter(|child| child.generated_from.is_none() && !excluded(&child.id))
        .filter(|child| has_visible_param(registry, &child.id))
        .map(|child| (child.id.clone(), child.label.clone()))
        .collect();
    // In the order the selection lists them (`Open window`, `Focus`, `Counter`), not the file's.
    let order = placed_sub_parts(part);
    below.sort_by_key(|(node, _)| order.iter().position(|sub| sub == node));
    below
}

/// The parts of what all the modules share: its chip, which a Status bar draws and a Dock
/// never does, so that `Docks` has none. The other lines of the node (`Radius`, `Padding`, `Hover
/// color`) are on the page itself.
fn shared_parts(registry: &Registry) -> Vec<(String, String)> {
    parts_under(registry, SHARED)
        .into_iter()
        .filter(|(node, _)| node == SHARED_CHIP)
        .collect()
}

/// `Module slots`, the last part of a Status bar: the page of what all the modules share, with its
/// lines (the funnel of that page lists them, [`FunnelView::slots`]) and the way to the Status bars.
fn module_slots() -> PartChip {
    let all = Selection::new(Object::AllModules);
    PartChip {
        node: SHARED.to_owned(),
        label: MODULE_SLOTS.to_owned(),
        word: None,
        selected: false,
        writes: Some(WRITES_ALL_MODULES),
        target: all,
    }
}

/// What the page of what all the modules share adds to its funnel: the lines
/// the Status bar shows as its `Module slots`, and the sentence that leads to `Items`, which a Dock
/// wears in place of the chip. The chip is not one of these lines: it is the part `Chip` of the
/// page ([`shared_parts`]), whose switch is in its title, there and under `Module slots`.
fn shared_extras(selection: &Selection, rows: &[FunnelRow]) -> (Vec<FunnelRow>, Option<Lead>) {
    if !matches!(selection.object(), Object::AllModules) || selection.part().is_some() {
        return (Vec::new(), None);
    }
    // `Icon color` is a line of the page, not one of the Status bar's module slots.
    let rows: Vec<FunnelRow> = rows
        .iter()
        .filter(|row| !super::module_icons::is_icon_color(&row.row.id))
        .cloned()
        .collect();
    let mut items = Selection::new(Object::Type {
        kind: ObjectKind::Dock,
    });
    items.descend_part(DOCK_ITEMS);
    let lead = Lead {
        text: DOCK_WEARS_ITEMS,
        action: OPEN_ITEMS,
        target: items,
    };
    (rows, Some(lead))
}

/// The chip a module type lifts: `modules.bat.chip`, for a module type (or a module) with no part
/// chosen yet **and no other part**. A type with more (`Applications` has its icons and its window
/// list) is a level of its own, with its parts as chips.
fn lifted_chip(registry: &Registry, selection: &Selection) -> Option<String> {
    if selection.part().is_some() {
        return None;
    }
    lifted_chip_of(registry, selection.object())
}

/// The chip a module type's page stands for when it is the type's only part, whatever the page
/// names: the type itself, or the chip as its part, which is the same place.
fn lifted_chip_of(registry: &Registry, object: &Object) -> Option<String> {
    let module_type = object.module_type_key()?;
    let chip = format!("modules.{module_type}.chip");
    let parts = module_parts_of(registry, object, module_type);
    matches!(parts.as_slice(), [(only, _)] if *only == chip).then_some(chip)
}

fn chips_of(
    registry: &Registry,
    selection: &Selection,
    object_node: &str,
    part: Option<&str>,
) -> Chips {
    // The Flyout of a placed module is the one of its type, set from here: its lines are those of the
    // page of the type, which reads and writes the Theme.
    let of_the_type = |node: &str| match selection.object() {
        Object::Module { module_type, .. } if visible_under(registry, node).all(popup_only) => {
            Some(Selection::new(Object::module_type(module_type)))
        }
        _ => None,
    };
    let target_of = |node: &str| {
        let mut target = of_the_type(node).unwrap_or_else(|| selection.clone());
        if target.descend_part(node) {
            target
        } else {
            selection.clone()
        }
    };
    let parts_chips =
        |parts: Vec<(String, String)>, selected: Option<&str>, add_module: bool| Chips::Parts {
            parts: parts
                .into_iter()
                .map(|(node, label)| PartChip {
                    selected: selected == Some(node.as_str()),
                    word: part_word(registry, &node),
                    target: target_of(&node),
                    writes: of_the_type(&node).map(|_| SAME_EVERYWHERE),
                    label,
                    node,
                })
                .collect(),
            add_module,
        };

    let Some(part) = part else {
        // The object: its parts, and `+ Add module` on a Status bar or a Dock. The surfaces of the
        // Popups choose their level in `Applies to` ([`levels_view`]): the parts are those of `All popups`.
        let under = if matches!(selection.object(), Object::Popups) {
            ALL_POPUPS
        } else {
            object_node
        };
        let parts = match selection.object().module_type_key() {
            Some(module_type) => module_parts_of(registry, selection.object(), module_type),
            None if matches!(selection.object(), Object::AllModules) => shared_parts(registry),
            None => {
                let mut parts = parts_under(registry, under);
                // The page of a kind of popup also holds what only that kind has (`Geometry` of the
                // Flyouts): one page per kind, like a Dock, with no page of its own beside it.
                if let (Object::Popups, Reach::Narrow(kind)) =
                    (selection.object(), selection.reach())
                {
                    let own = format!("surfaces.{kind}");
                    parts.extend(parts_under(registry, &own).into_iter().filter(|(node, _)| {
                        let rest = node.strip_prefix(own.as_str()).unwrap_or_default();
                        registry.node(&format!("{ALL_POPUPS}{rest}")).is_none()
                    }));
                }
                parts
            }
        };
        if parts.is_empty() {
            return Chips::None;
        }
        let add_module = matches!(
            selection.object(),
            Object::Type { .. } | Object::Instance { .. }
        );
        let mut chips = parts_chips(parts, None, add_module);
        // A Status bar ends its parts with the look it gives its modules.
        if let Chips::Parts { parts, .. } = &mut chips
            && matches!(
                selection.object(),
                Object::Type {
                    kind: ObjectKind::StatusBar
                } | Object::Instance {
                    kind: ObjectKind::StatusBar,
                    ..
                }
            )
        {
            parts.push(module_slots());
        }
        return chips;
    };

    // A module type with several parts: they are chips (a lone chip is the lifted level itself). A
    // part with parts of its own (`Indicators`) has them as chips instead.
    if let Some(module_type) = selection.object().module_type_key() {
        // A sub-part (`Open window`) is the last level, like `Flyout › Background`.
        if placed_parent(part).is_some() {
            return Chips::None;
        }
        let below = sub_parts(registry, part);
        if !below.is_empty() {
            return parts_chips(below, None, false);
        }
        let parts = module_parts_of(registry, selection.object(), module_type);
        if parts.len() < 2 {
            return Chips::None;
        }
        return parts_chips(parts, Some(part), false);
    }

    // A part with states.
    if let Some(node) = registry.node(part)
        && !node.states.is_empty()
    {
        let current = selection
            .state()
            .filter(|key| node.states.iter().any(|state| state.id == *key));
        let mut chips = vec![StateChip {
            key: REST.to_owned(),
            label: "Rest".to_owned(),
            target: {
                let mut rest = selection.clone();
                if rest.state().is_some() {
                    rest.up();
                }
                rest
            },
            selected: current.is_none(),
        }];
        chips.extend(node.states.iter().map(|state| {
            let mut target = selection.clone();
            target.descend_state(&state.id);
            StateChip {
                key: state.id.clone(),
                label: state.label.clone(),
                target,
                selected: current == Some(state.id.as_str()),
            }
        }));
        return Chips::States(chips);
    }

    // A popup surface goes down a second time: Background · Frame · Geometry · Items.
    if matches!(selection.object(), Object::Popups) && part.split('.').count() == 2 {
        let parts = parts_under(registry, part);
        if !parts.is_empty() {
            return parts_chips(parts, None, false);
        }
    }
    Chips::None
}

/// `Applies to` for the page: the levels it offers, what the current one costs, and what a narrower
/// level keeps for itself.
fn levels_view(
    input: &LookInput<'_>,
    selection: &Selection,
    subtree: &[&Param],
    node_label: &str,
) -> LevelsView {
    let registry = input.registry();
    let levels = reach_levels(registry, selection, subtree);
    if levels.is_empty() {
        // Nothing narrower here: a popup says why, anything else says nothing.
        let says = if matches!(selection.object(), Object::Popups)
            && subtree.iter().any(|param| visible(param))
        {
            format!("{node_label} is set on each popup")
        } else {
            String::new()
        };
        return LevelsView {
            says,
            ..LevelsView::default()
        };
    }
    let current = selection.reach();
    // A level is its own where something is written that is not a link to the parent, or where its
    // default is already another value: the same definition as the row, the window and the
    // kept block.
    let written = |key: &str| {
        (input.values().contains_key(key) && !super::level::links_to_parent(input, key))
            || super::why::builtin_level(input, key).is_some()
    };
    let segments: Vec<LevelSegment> = levels
        .iter()
        .map(|level| LevelSegment {
            key: level.reach.key().unwrap_or("parent").to_owned(),
            reach: level.reach.clone(),
            label: level.label.clone(),
            selected: level.reach == *current,
            owned: level.reach != Reach::Parent
                && !owned_at(registry, &level.reach, subtree, &written).is_empty(),
            target: selection.clone().with_reach(level.reach.clone()),
        })
        .collect();
    LevelsView {
        segments,
        says: String::new(),
    }
}

// ---------------------------------------------------------------------------------------------
// Crumbs
// ---------------------------------------------------------------------------------------------

fn crumbs_of(
    registry: &Registry,
    selection: &Selection,
    lifted: Option<&str>,
    state: Option<&crate::registry::NodeState>,
) -> Vec<FunnelCrumb> {
    let label_of = |id: &str| part_label(registry, id);
    let module = matches!(
        selection.object(),
        Object::Module { .. } | Object::ModuleType { .. }
    );
    let mut crumbs: Vec<FunnelCrumb> = Vec::new();
    for crumb in selection.breadcrumb_with(&label_of) {
        match crumb.level {
            Level::Root => crumbs.push(link("Theme", crumb.target)),
            Level::Object => match crumb.target.object() {
                // The Theme styles a type: an instance is just « the Dock », and a placed module
                // is its type.
                Object::Instance { .. } if matches!(selection.object(), Object::Module { .. }) => {}
                Object::Type { kind } | Object::Instance { kind, .. } => {
                    crumbs.push(link(kind.singular(), crumb.target.clone()));
                }
                // A placed module goes up to its instance, which the Theme skips, so its `Modules`
                // is the list's link; a module type already has the list above it in the trail.
                Object::Module { .. } => {
                    crumbs.push(link("Modules", Selection::new(Object::Modules)));
                    crumbs.push(link(&crumb.label, crumb.target.clone()));
                }
                _ => crumbs.push(link(&crumb.label, crumb.target.clone())),
            },
            Level::Part => crumbs.push(link(&crumb.label, crumb.target)),
            Level::State => {
                let label = state.map_or(crumb.label, |state| state.label.clone());
                crumbs.push(link(&label, crumb.target));
            }
        }
    }
    // `Battery › Chip` is one place for the Theme: `Battery chip`.
    if module && lifted.is_some() {
        if let Some(last) = crumbs.last_mut() {
            last.label = format!("{} chip", last.label);
        }
    } else if module && let Some(chip) = selection.part().filter(|part| part.ends_with(".chip")) {
        let at = crumbs
            .iter()
            .position(|c| c.target.part() == Some(chip) && c.target.state().is_none());
        if let Some(at) = at.filter(|at| *at > 0) {
            crumbs[at].label = format!("{} chip", crumbs[at - 1].label);
            crumbs.remove(at - 1);
        }
    }
    let last = crumbs.len().saturating_sub(1);
    for (position, crumb) in crumbs.iter_mut().enumerate() {
        crumb.current = position == last;
    }
    crumbs
}

fn link(label: &str, target: Selection) -> FunnelCrumb {
    FunnelCrumb {
        label: label.to_owned(),
        target,
        current: false,
    }
}

// ---------------------------------------------------------------------------------------------
// Rows
// ---------------------------------------------------------------------------------------------

/// The rows of a node, and the settings of its list that are dead here, which the phrase may
/// explain.
struct Shown {
    rows: Vec<FunnelRow>,
    dropped: Vec<RowModel>,
}

/// What a candidate line is: a setting, the block of a `compose` node, or the veil, whose
/// `id` is the key of its color.
struct Candidate {
    id: String,
    block: Option<ComposeBlock>,
    veil: bool,
}

impl Candidate {
    fn setting(id: String) -> Self {
        Self {
            id,
            block: None,
            veil: false,
        }
    }

    /// The line edits `key`: its own setting, a member of its block, or a setting of its veil.
    fn covers(&self, registry: &Registry, key: &str) -> bool {
        self.id == key
            || self
                .block
                .as_ref()
                .is_some_and(|block| block.members.iter().any(|member| member == key))
            || (self.veil && veil_node_of(registry, &self.id) == veil_node_of(registry, key))
    }
}

/// The line of the veil goes where its settings would be, and stands for the three of
/// them: after the material, which decides whether it shows, when the list names none of them. The
/// veil is the node's own (`dock.background.veil` on `dock.background`), or, on a page that lists the
/// material of one of its parts, that part's (`bar.background.veil` on the page of the Bar, whose
/// summary names `bar.background.material`: owner's review).
fn with_veil(registry: &Registry, node_id: &str, mut candidates: Vec<Candidate>) -> Vec<Candidate> {
    let of_material = || {
        candidates.iter().find_map(|candidate| {
            let part = candidate.id.strip_suffix(".material")?;
            veil_under(registry, part)
        })
    };
    let Some(node) = veil_under(registry, node_id).or_else(of_material) else {
        return candidates;
    };
    let prefix = format!("{node}.");
    let listed = candidates
        .iter()
        .position(|candidate| candidate.id.starts_with(&prefix));
    candidates.retain(|candidate| !candidate.id.starts_with(&prefix));
    let at = listed.unwrap_or_else(|| {
        candidates
            .iter()
            .position(|candidate| candidate.id.ends_with(".material"))
            .map_or(candidates.len(), |material| material + 1)
    });
    candidates.insert(
        at.min(candidates.len()),
        Candidate {
            id: format!("{prefix}color"),
            block: None,
            veil: true,
        },
    );
    candidates
}

/// What decides which lines of a node a page lists, besides the node itself.
struct Lines<'a> {
    /// The level the page writes, when it is on one.
    reach: Option<&'a Reach>,
    /// Only the settings the node holds itself, not those of its parts.
    direct_only: bool,
    /// The lines that come first whatever the node lists, in order (`Icon color`; `Text
    /// size`).
    leads: Vec<String>,
    /// How many lines are listed at most, the ones the level writes itself aside.
    cap: usize,
}

/// The key of `Text size` the page of `object` lists: `All modules`'s own, or the one of a
/// module type that draws text (the `types` of the base). None for any other page, and for a
/// module placed in a Dock: only a Bar reads it.
fn text_size_of(registry: &Registry, object: &Object) -> Option<String> {
    let segment = match object {
        Object::AllModules => "common",
        Object::Module {
            kind: ObjectKind::Dock,
            ..
        } => return None,
        other => registry_module_segment(other.module_type_key()?),
    };
    registry
        .param(&format!("modules.{segment}.text-size"))
        .map(|param| param.id.clone())
}

fn shown_rows(
    input: &LookInput<'_>,
    node: Option<&Node>,
    node_id: &str,
    subtree: &[&Param],
    state_summary: Option<&Vec<String>>,
    lines: Lines<'_>,
) -> Shown {
    let Lines {
        reach,
        direct_only,
        leads,
        cap,
    } = lines;
    let registry = input.registry();
    // A state lists what it consumes, and nothing else; a node lists its `summary`, or its subtree
    // (or the settings it holds itself, when its parts hold the others).
    let curated: Option<&Vec<String>> =
        state_summary.or_else(|| node.map(|node| &node.summary).filter(|ids| !ids.is_empty()));
    let candidates: Vec<Candidate> = match curated {
        Some(ids) => ids
            .iter()
            .take(cap)
            .map(|id| Candidate {
                id: id.clone(),
                block: head_block(registry, id),
                veil: false,
            })
            .collect(),
        None if direct_only => {
            let prefix = format!("{node_id}.");
            let direct: Vec<&Param> = subtree
                .iter()
                .copied()
                .filter(|param| {
                    param
                        .id
                        .strip_prefix(prefix.as_str())
                        .is_some_and(|rest| !rest.contains('.'))
                })
                .collect();
            fallback_candidates(registry, &direct)
        }
        None => fallback_candidates(registry, subtree),
    };
    let mut candidates = with_veil(registry, node_id, candidates);
    candidates.retain(|candidate| !leads.contains(&candidate.id));
    for (at, lead) in leads.into_iter().enumerate() {
        candidates.insert(at, Candidate::setting(lead));
    }

    // The lines of the level the page writes, not of the node it lists.
    // A page outside the families keeps the keys the registry lists for it.
    let mut candidates: Vec<Candidate> = match reach {
        Some(reach) => candidates
            .into_iter()
            .map(|candidate| at_level(registry, reach, candidate))
            .collect(),
        None => candidates,
    };
    let mut seen: Vec<String> = Vec::new();
    candidates.retain(|candidate| {
        let new = !seen.contains(&candidate.id);
        seen.push(candidate.id.clone());
        new
    });
    // A value the level writes itself is never hidden, past the cap of the short list.
    let mut own: Vec<String> = Vec::new();
    if let Some(reach) = reach.filter(|reach| **reach != Reach::Parent) {
        for param in subtree.iter().filter(|param| visible(param)) {
            let key = level_key(registry, reach, &param.id);
            if key != level_key(registry, &Reach::Parent, &param.id)
                && input.values().contains_key(&key)
                && !candidates
                    .iter()
                    .any(|candidate| candidate.covers(registry, &key))
            {
                own.push(key.clone());
                let block = block_candidate(registry, subtree, param, |id| {
                    level_key(registry, reach, id)
                });
                candidates.push(block.unwrap_or_else(|| Candidate::setting(key)));
            }
        }
    }

    // A layer never hides a value of its own either.
    if input.in_layer() {
        for param in subtree.iter().filter(|param| visible(param)) {
            let listed = candidates
                .iter()
                .any(|candidate| candidate.covers(registry, &param.id));
            if input.values().contains_key(&param.id) && !listed {
                own.push(param.id.clone());
                let block = block_candidate(registry, subtree, param, str::to_owned);
                candidates.push(block.unwrap_or_else(|| Candidate::setting(param.id.clone())));
            }
        }
    }

    let mut kept: Vec<(RowModel, Option<ComposeBlock>)> = Vec::new();
    let mut dropped = Vec::new();
    for candidate in candidates {
        let row = if candidate.veil {
            build_veil_row(input, &candidate.id)
        } else {
            build_row(input, &candidate.id)
        };
        let Some(mut row) = row else {
            continue;
        };
        // A block stands for all its members, not for the first one: its row is dead only when every
        // member is (`Border color` of a Bar whose top has no border). The members that are
        // dead say why in the modal of the block.
        if row.dead.is_some()
            && candidate.block.as_ref().is_some_and(|block| {
                block
                    .members
                    .iter()
                    .any(|member| dead_lever(input, member).is_none())
            })
        {
            row.dead = None;
        }
        let owned = own.iter().any(|key| candidate.covers(registry, key));
        if row.dead.is_some() {
            // The veil only shows with Acrylic or Thin, like a blur radius with Custom Blur; the
            // phrase names what it needs, as for the other lines, so a material without it does not
            // hide that it exists (owner's review).
            dropped.push(row);
        } else if kept.len() < cap || owned {
            kept.push((row, candidate.block));
        }
    }
    let ids: Vec<&str> = kept.iter().map(|(row, _)| row.id.as_str()).collect();
    let labels = unique_labels(registry, &ids);
    let mut rows: Vec<FunnelRow> = kept
        .into_iter()
        .zip(labels)
        .map(|((mut row, block), label)| {
            // The veil is named after its node, not after its color.
            if row.veil.is_none() {
                row.label = label;
            }
            match block {
                Some(block) => block_row(input, row, block, node_id),
                None => FunnelRow { row, block: None },
            }
        })
        .collect();
    // The dropped lines keep their own label for the phrase.
    let kept_labels: Vec<&str> = dropped.iter().map(|row| row.id.as_str()).collect();
    let dropped_labels = unique_labels(registry, &kept_labels);
    for (row, label) in dropped.iter_mut().zip(dropped_labels) {
        row.label = label;
    }
    // The cap leaves out the lines that follow, never the ones the level writes.
    let mut room = cap;
    rows.retain(|row| {
        if own
            .iter()
            .any(|id| row.members().any(|member| member == id))
        {
            return true;
        }
        let keep = room > 0;
        room = room.saturating_sub(1);
        keep
    });
    Shown { rows, dropped }
}

/// The block a `summary` line heads: the padding of a single-control module, both sides on one line
/// (`Padding`), the first one standing for the pair; or the first member of a `compose` node, which
/// stands for its four sides or corners (`Radius` of the Dock).
fn head_block(registry: &Registry, id: &str) -> Option<ComposeBlock> {
    let (node, member) = id.rsplit_once('.')?;
    let kind = match registry.node(node).and_then(|node| node.compose) {
        Some(kind) if id == PADDING_HEAD => kind,
        Some(kind @ Compose::Sides) if member == "top" => kind,
        Some(kind @ Compose::Corners) if member == "top-left" => kind,
        None if id == PADDING_HEAD => Compose::Sides,
        _ => return None,
    };
    let prefix = format!("{node}.");
    let members: Vec<String> = registry
        .params()
        .iter()
        .filter(|param| param.id.starts_with(&prefix) && visible(param))
        .map(|param| param.id.clone())
        .collect();
    Some(ComposeBlock {
        node: node.to_owned(),
        kind,
        members,
        rows: Vec::new(),
        split: false,
    })
}

/// A candidate line at the level `reach`: its key, and the keys of its block.
fn at_level(registry: &Registry, reach: &Reach, mut candidate: Candidate) -> Candidate {
    candidate.id = level_key(registry, reach, &candidate.id);
    if let Some(block) = candidate.block.as_mut() {
        for member in &mut block.members {
            *member = level_key(registry, reach, member);
        }
    }
    candidate
}

/// The lines of a node with no `summary`: its simple settings in registry order, a `compose` node's
/// members collapsed into one candidate placed where the first of them is.
fn fallback_candidates(registry: &Registry, subtree: &[&Param]) -> Vec<Candidate> {
    let mut candidates: Vec<Candidate> = Vec::new();
    for param in subtree.iter().filter(|param| visible(param)) {
        let owner = param
            .id
            .rsplit_once('.')
            .and_then(|(parent, _)| registry.node(parent))
            .filter(|node| node.compose.is_some());
        match owner {
            Some(node) => {
                if candidates
                    .iter()
                    .any(|c| c.block.as_ref().is_some_and(|b| b.node == node.id))
                {
                    continue;
                }
                let prefix = format!("{}.", node.id);
                let members: Vec<String> = subtree
                    .iter()
                    .filter(|p| visible(p) && p.id.starts_with(&prefix))
                    .map(|p| p.id.clone())
                    .collect();
                candidates.push(Candidate {
                    id: param.id.clone(),
                    block: node.compose.map(|kind| ComposeBlock {
                        node: node.id.clone(),
                        kind,
                        members,
                        rows: Vec::new(),
                        split: false,
                    }),
                    veil: false,
                });
            }
            None => candidates.push(Candidate::setting(param.id.clone())),
        }
    }
    candidates
}

/// The line of the `compose` block `param` is a member of, at the keys `key` gives: a member the
/// level writes shows as its block, where the part that holds the block lists it, never as a line of
/// its own.
fn block_candidate(
    registry: &Registry,
    subtree: &[&Param],
    param: &Param,
    key: impl Fn(&str) -> String,
) -> Option<Candidate> {
    let node = param
        .id
        .rsplit_once('.')
        .and_then(|(parent, _)| registry.node(parent))?;
    let kind = node.compose?;
    let prefix = format!("{}.", node.id);
    let members: Vec<String> = subtree
        .iter()
        .filter(|member| visible(member) && member.id.starts_with(&prefix))
        .map(|member| key(&member.id))
        .collect();
    Some(Candidate {
        id: members.first()?.clone(),
        block: Some(ComposeBlock {
            node: node.id.clone(),
            kind,
            members,
            rows: Vec::new(),
            split: false,
        }),
        veil: false,
    })
}

/// The row of a block: the first member's, named after the block, reading the four values together.
fn block_row(
    input: &LookInput<'_>,
    mut row: RowModel,
    mut block: ComposeBlock,
    current_node: &str,
) -> FunnelRow {
    let registry = input.registry();
    let members: Vec<RowModel> = block
        .members
        .iter()
        .filter_map(|id| build_row(input, id))
        .collect();
    if let Some(node) = registry.node(&block.node) {
        row.label = block_label(registry, node, current_node);
    }
    let texts: Vec<&str> = members.iter().map(|m| m.reading.text.as_str()).collect();
    row.reading.text = if texts.windows(2).all(|pair| pair[0] == pair[1]) {
        texts
            .first()
            .map_or(String::new(), |text| (*text).to_owned())
    } else {
        join_values(&texts)
    };
    row.mark = if members.iter().any(|m| m.mark == RowMark::Unsaved) {
        RowMark::Unsaved
    } else if members.iter().any(|m| m.mark == RowMark::Changed) {
        RowMark::Changed
    } else {
        RowMark::None
    };
    row.inherited = members.iter().all(|m| m.inherited);
    block.split = !same_values(&members);
    row.tiers = block_tiers(&members);
    block.rows = members;
    FunnelRow {
        row,
        block: Some(block),
    }
}

/// The effective values of the members are all the same: numbers compare by value (`0` and `0px`
/// differ only by their unit, which a block shares), anything else by text.
fn same_values(members: &[RowModel]) -> bool {
    let Some(first) = members.first() else {
        return true;
    };
    members.iter().all(
        |member| match (number_of(&first.value), number_of(&member.value)) {
            (Some((a, _)), Some((b, _))) => (a - b).abs() < 1e-9,
            _ => first.value.trim() == member.value.trim(),
        },
    )
}

/// The tiers of a block: offered when every member offers them, the cards they all share, and chosen
/// when every member is written as the alias of that card.
fn block_tiers(members: &[RowModel]) -> Option<TierSet> {
    let sets: Vec<&TierSet> = members
        .iter()
        .map(|member| member.tiers.as_ref())
        .collect::<Option<_>>()?;
    let first = sets.first()?;
    let options: Vec<_> = first
        .options
        .iter()
        .filter(|option| {
            sets.iter()
                .all(|set| set.options.iter().any(|other| other.tier == option.tier))
        })
        .cloned()
        .collect();
    let current = options
        .iter()
        .find(|option| {
            members
                .iter()
                .all(|member| member.raw.trim() == option.alias)
        })
        .map(|option| option.tier);
    Some(TierSet { options, current })
}

/// What makes the members of a block equal, as `(member id, written text)` pairs, every member
/// included (the caller writes them in one undo step).
///
/// Every side takes the largest of the effective values, written as a literal in the unit of the
/// first member (`1px`); when every member that holds the largest value follows the same reference
/// (`{shape.radius-lg}`) that reference is written instead, so a followed step stays followed. A
/// block of colors, or of values that are not numbers, takes the first member's written text.
pub fn equal_writes(block: &ComposeBlock) -> Vec<(String, String)> {
    let all = |text: &str| -> Vec<(String, String)> {
        block
            .members
            .iter()
            .map(|id| (id.clone(), text.to_owned()))
            .collect()
    };
    let Some(first) = block.rows.first() else {
        return Vec::new();
    };
    let numbers: Option<Vec<(f64, String)>> =
        block.rows.iter().map(|row| number_of(&row.value)).collect();
    let (Some(numbers), false) = (numbers, first.kind == "color") else {
        return all(&first.raw);
    };
    let largest = numbers
        .iter()
        .map(|(number, _)| *number)
        .fold(f64::NEG_INFINITY, f64::max);
    let holders: Vec<&RowModel> = block
        .rows
        .iter()
        .zip(&numbers)
        .filter(|(_, (number, _))| (number - largest).abs() < 1e-9)
        .map(|(row, _)| row)
        .collect();
    let reference = holders.first().map(|row| row.raw.trim()).filter(|raw| {
        pure_alias(raw).is_some() && holders.iter().all(|row| row.raw.trim() == *raw)
    });
    match reference {
        Some(raw) => all(raw),
        None => all(&format!("{}{}", js_number_to_string(largest), numbers[0].1)),
    }
}

/// `Padding` under the node being listed, `Border color` under another.
fn block_label(registry: &Registry, node: &Node, current_node: &str) -> String {
    let parent = node.id.rsplit_once('.').map(|(parent, _)| parent);
    match parent.filter(|parent| *parent != current_node) {
        Some(parent) => {
            let name = super::super::hierarchy::label_of(registry, parent);
            if node.label.to_lowercase().contains(&name.to_lowercase()) {
                node.label.clone()
            } else {
                format!("{name} {}", node.label.to_lowercase())
            }
        }
        None => node.label.clone(),
    }
}

/// `4 · 12 · 4 · 12 px`: the values of a block that differ, the unit said once.
fn join_values(texts: &[&str]) -> String {
    if !texts.is_empty() && texts.iter().all(|text| text.ends_with(" px")) {
        let bare: Vec<&str> = texts
            .iter()
            .map(|text| text.trim_end_matches(" px"))
            .collect();
        return format!("{} px", bare.join(" · "));
    }
    texts.join(" · ")
}

// ---------------------------------------------------------------------------------------------
// Layers and the phrase
// ---------------------------------------------------------------------------------------------

/// The highest active layer that writes a key under the node, and the keys it writes there.
struct LayerWrites {
    id: String,
    name: String,
}

impl LayerWrites {
    fn band(&self) -> LayerBand {
        LayerBand {
            layer_id: self.id.clone(),
            layer_name: self.name.clone(),
            text: format!("{} writes part of this", self.name),
            action: "Open",
        }
    }
}

fn layer_over_node(input: &LookInput<'_>, subtree: &[&Param]) -> Option<LayerWrites> {
    let layers = input.layers_on_top();
    if layers.is_empty() {
        return None;
    }
    let writers: Vec<(&str, &str)> = subtree
        .iter()
        .filter_map(|param| {
            input
                .layer_over(&param.id)
                .map(|layer| (layer, param.id.as_str()))
        })
        .map(|((id, _), key)| (id, key))
        .collect();
    let (id, name) = layers
        .into_iter()
        .find(|(id, _)| writers.iter().any(|(writer, _)| writer == id))?;
    Some(LayerWrites {
        id: id.to_owned(),
        name: name.to_owned(),
    })
}

fn phrase_of(shown: &Shown, state: Option<&crate::registry::NodeState>, leaf: bool) -> String {
    if let Some(state) = state {
        return state.phrase.clone();
    }
    // A setting that is not there for want of a choice: say which choice (spec step 4.3).
    if let Some(sentence) = shown.dropped.iter().filter(|_| leaf).find_map(|row| {
        let words = match row.dead.as_ref()? {
            reason @ DeadReason::Needs { .. } => reason.words(),
            _ => return None,
        };
        let (first, rest) = words.split_at(1);
        Some(format!("{} {}{rest}", row.label, first.to_lowercase()))
    }) {
        return sentence;
    }
    // No page says who wrote what or what follows what at its head: the window of each row does,
    // row by row, and a line that comes and goes moved the page.
    String::new()
}

impl FunnelRow {
    /// The settings this line edits: its own id, the members of its block, or the three settings of
    /// its veil.
    pub fn members(&self) -> impl Iterator<Item = &str> {
        match (&self.block, &self.row.veil) {
            (Some(block), _) => block.members.iter().map(String::as_str).collect::<Vec<_>>(),
            (None, Some(veil)) => veil.keys().to_vec(),
            (None, None) => vec![self.row.id.as_str()],
        }
        .into_iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_values_of_a_block_say_their_unit_once() {
        assert_eq!(
            join_values(&["4 px", "12 px", "4 px", "12 px"]),
            "4 · 12 · 4 · 12 px"
        );
        assert_eq!(join_values(&["Raised", "Accent"]), "Raised · Accent");
        assert_eq!(join_values(&[]), "");
    }

    #[test]
    fn only_visible_simple_theme_settings_are_listed() {
        let param = |level: &str, status: &str, id: &str, derived: bool| Param {
            id: id.to_owned(),
            document: "theme".to_owned(),
            level: level.to_owned(),
            status: status.to_owned(),
            derived,
            ..Param::default()
        };
        assert!(visible(&param("simple", "active", "dock.items.gap", false)));
        assert!(!visible(&param(
            "advanced",
            "active",
            "dock.items.gap",
            false
        )));
        assert!(!visible(&param(
            "simple",
            "orphan",
            "dock.items.gap",
            false
        )));
        assert!(!visible(&param("simple", "active", "dock.items.gap", true)));
        assert!(!visible(&param(
            "simple",
            "active",
            "dock.motion.wave.x",
            false
        )));
        assert!(!visible(&param(
            "simple",
            "active",
            "dock.composed.text",
            false
        )));
    }

    /// The page of a Bar lists Liquid in its Effects band like any other Effect of the Bar:
    /// `On here` and counted as active on the Bar it is given, `Not applied to this Bar` on another.
    #[test]
    fn the_page_of_a_bar_lists_liquid_among_its_effects() {
        let draft = crate::drafts::EffectsDraft::adopt(&serde_json::json!({
            "available": true,
            "revision": "sha256:effects",
            "effects": [
                { "id": "gloof-liquid", "name": "Liquid", "version": "1.0.0",
                  "targets": ["bar", "dock", "surfaces"],
                  "zones": ["bar.body", "dock.icon.float", "surfaces.body"], "parameters": {} },
                { "id": "gloof-systray-organic-drag", "name": "Bar systray drag motion",
                  "version": "1.2.0", "targets": ["bar", "dock"],
                  "zones": ["module.systray.drag"], "parameters": {} }
            ],
            "assignments": [
                { "effect": "gloof-liquid", "enabled": true,
                  "scope": { "kind": "per_kind", "all": ["dock"], "ids": ["top"] } },
                { "effect": "gloof-systray-organic-drag", "enabled": true,
                  "scope": { "kind": "all_bars" } }
            ],
            "surfaces": [
                { "id": "top", "kind": "bar" }, { "id": "bottom", "kind": "bar" },
                { "id": "dock", "kind": "dock" }
            ]
        }));
        let catalog = draft.catalog(None);
        let assignments = draft.assignments();
        let band = |name: &str| -> Vec<String> {
            let selection = Selection::new(Object::instance(ObjectKind::StatusBar, name));
            effects_footer(&selection, &catalog, &assignments)
                .iter()
                .map(EffectLine::line)
                .collect()
        };
        assert_eq!(
            band("top"),
            ["Liquid · On here", "Bar systray drag motion · On here"]
        );
        assert_eq!(
            band("bottom"),
            [
                "Liquid · Not applied to this Bar",
                "Bar systray drag motion · On here"
            ]
        );
        // What the band counts on an instance: the Effects that follow there.
        let state = |name: &str| {
            crate::objects::instance_effects(
                draft.draft(),
                draft.baseline(),
                ObjectKind::StatusBar,
                name,
            )
            .into_iter()
            .find(|effect| effect.id == "gloof-liquid")
            .map(|effect| effect.state)
        };
        assert_eq!(state("top"), Some(crate::objects::EffectHere::Follows));
        assert_eq!(
            state("bottom"),
            Some(crate::objects::EffectHere::OutOfScope)
        );
    }
}
