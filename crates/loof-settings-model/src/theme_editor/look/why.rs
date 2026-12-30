//! `Why this value`: the answer to "why does this line read like this", its chain and
//! the one action that changes it.
//!
//! ```text
//! Daylight set this border to Raised, so it doesn't follow the accent.
//!   Set by Daylight    Raised #ffffff26 at Border opacity (23 %)
//!   Default            Primary at Border opacity
//!   Your accent        #ca90d3
//! [Follow the accent]
//! ```
//!
//! The chain is at most four lines: who wrote the value, what is under it (when a layer is on top),
//! the registry's formula, and what the formula points to. The actions are the Inherit of the line,
//! which no longer lives on the row: `Follow the accent`, `Follow <source> again`, `Edit <layer>` or
//! `Turn on for <module>`; on a narrower level `Follow All popups`; and `Move to <place>` when a
//! step wider keeps the same value ([`scope_of`]). In a copy, "follow" removes the key
//! ([`apply_why_action`]).
//!
//! [`link_of`] is the same reading, reduced to the one fact a row shows: the value is written
//! at the level the page edits and does not follow a link it has, a setting the registry default
//! refers to (`Shared background`) or the parent level (`All Status bars`). The row draws it as a
//! discreet hint, and its tooltip says what the link would give.
//!
//! # Performance
//!
//! One provenance, two readings, one cascade (the layers of the composition, a clone of the draft)
//! and, for the chip notice, a walk up the ancestors. Built when Why opens, never on the paint path.

use super::accent;
use super::level::{NarrowOf, level_key, narrow_of};
use super::reach::{follows, references_in};
use super::reading::{Reading, read_value};
use super::row::row_label;
use super::scope::scope_of;
use super::source::{Author, LookInput, provenance, source_label};
use crate::carve::Reach;
use crate::engine::{self, Values};
use crate::inherit_mark::{GLOOF_DEFAULT, use_value_of};
use crate::registry::{Param, Registry, pure_alias};
use crate::theme_editor::hierarchy::{label_of, parent_id_of};

/// The two ids that mean "your accent".
const ACCENT_IDS: [&str; 2] = ["palette.primary.500", "palette.accent.rest"];

/// A line of the chain: `Set by Daylight` and what it wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WhyLine {
    pub label: String,
    pub value: String,
}

/// What Why offers to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WhyAction {
    /// `Follow the accent`: the key is removed and the registry's formula reads the accent again.
    FollowAccent,
    /// `Follow Shared background again`: the key is removed.
    FollowAgain { source: String },
    /// `Use the default`: the key is removed, for a default that follows nothing (a literal radius, a
    /// plane of the palette), so there is no link to speak of.
    UseDefault,
    /// `Follow the accent again`: a step of the scale takes the value the accent gives it.
    /// Written, not removed: the step's default is the default accent's.
    FollowAccentAgain { value: String },
    /// `Match the accent again`: the four status colors take the values the accent gives them.
    MatchAccent,
    /// `Edit Frosted dock`: opens the layer on the same selection. Writes nothing.
    EditLayer { id: String, name: String },
    /// `Turn on for Battery`: writes the node's toggle.
    TurnOn { toggle: String, name: String },
    /// `Follow All popups`: a narrower level takes its parent's value again; the key is removed.
    FollowLevel { parent: String },
    /// `Move to Shared background`, `Move to All popups`: the value is written at `key` and removed
    /// from the setting, in one step ([`scope_of`]).
    MoveTo { key: String, place: String },
    /// `Move to All Status bars`: the style of an instance hands the value to the Theme, the same
    /// key in the other document, in one step ([`apply_move_to_parent`]).
    MoveToParent { place: String },
    /// `Reset to what the Theme ships`: the line takes back what the Theme being edited ships for it,
    /// its raw text (`value`), or no value at all when the Theme as it ships writes none. Offered by
    /// [`SettingsModel::why_at`](crate::SettingsModel::why_at) only while the draft differs from that.
    ResetToTheme { value: Option<String> },
}

/// The words of the action that brings back what the Theme ships, at every reach: one setting in
/// `Why this value`, an object or a part, or everything. It is not `Reset to the Theme`,
/// which on the page of an object removes the value set there.
pub const RESET_TO_THE_THEME: &str = "Reset to what the Theme ships";

/// The line of the chain that says what `Reset to what the Theme ships` gives: `As it ships  50%`.
pub const AS_IT_SHIPS: &str = "As it ships";

/// What the line says after it: `As the Theme ships it · Undo`.
pub const RESET_TO_THE_THEME_DONE: &str = "As the Theme ships it";

impl WhyAction {
    /// The button.
    pub fn label(&self) -> String {
        match self {
            // One wording for every return to what is inherited.
            Self::FollowAccent | Self::FollowAccentAgain { .. } => use_value_of("the accent"),
            Self::FollowAgain { source } => use_value_of(source),
            Self::UseDefault => use_value_of(GLOOF_DEFAULT),
            Self::MatchAccent => "Match the accent again".to_owned(),
            Self::EditLayer { name, .. } => format!("Edit {name}"),
            Self::TurnOn { name, .. } => format!("Turn on for {name}"),
            Self::FollowLevel { parent } => use_value_of(parent),
            Self::MoveTo { place, .. } | Self::MoveToParent { place } => {
                format!("Move to {place}")
            }
            Self::ResetToTheme { .. } => RESET_TO_THE_THEME.to_owned(),
        }
    }
}

/// Which answer [`Why::answer`] is, as data: what the row window ([`crate::row_window`]) builds its
/// blocks from, so that it never reads a sentence back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WhyCase {
    /// A layer above the Theme sets the value: `Frosted dock sets this border, on top of the Theme.`
    Layer { name: String },
    /// A narrower level keeps its own value: `Flyout has its own radius, so it doesn't follow All
    /// popups.` `name` is the level, `parent` the one it leaves.
    Level { name: String, parent: String },
    /// The value follows `source`: `This border follows Shared background.`
    Follows { source: String },
    /// The value is written and no longer follows `source`. `by_you`: the copy wrote it, not a Theme.
    Leaves { source: String, by_you: bool },
    /// The value is written and has no source to follow: `You set this radius to 8px.`
    Set { by_you: bool },
    /// The part is off in this Theme: `Module chips are off in this Theme.`
    Off,
    /// The registry default, which follows nothing: `This color is at its default.`
    AtDefault,
    /// A step of the scale or a status color that is what the accent gives.
    AccentFollows,
    /// A step of the scale or a status color that is not what the accent gives.
    AccentLeaves,
}

/// The answer to "why".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Why {
    /// Which answer it is, as data.
    pub case: WhyCase,
    /// One line: `Daylight set this border to Raised, so it doesn't follow the accent.`
    pub answer: String,
    /// Four lines at most.
    pub chain: Vec<WhyLine>,
    /// What Why offers, the main one first: follow, then move.
    pub actions: Vec<WhyAction>,
    /// What a move leaves out: `Popups keep their own glass highlight (34 %) · Daylight`. Empty
    /// without a move.
    pub keeps: Vec<String>,
}

impl Why {
    /// The first action, the one that undoes the exception.
    pub fn action(&self) -> Option<&WhyAction> {
        self.actions.first()
    }
}

/// Where a registry default gets its value from: the first setting its formula refers to.
struct DefaultSource {
    id: String,
    /// `the accent`, `Shared background`, `Large radius`.
    phrase: String,
    accent: bool,
}

fn is_accent(id: &str) -> bool {
    ACCENT_IDS.contains(&id)
}

/// How a sentence names a setting that is followed.
fn phrase_of(registry: &Registry, id: &str) -> String {
    if is_accent(id) {
        "the accent".to_owned()
    } else {
        source_label(registry, id)
    }
}

fn default_source(registry: &Registry, param: &Param) -> Option<DefaultSource> {
    let id = references_in(&param.default).next()?;
    Some(DefaultSource {
        id: id.to_owned(),
        phrase: phrase_of(registry, id),
        accent: is_accent(id),
    })
}

/// `Border color` → `border`, `Glass highlight` → `glass highlight`, `Radius` → `radius`.
fn thing_of(label: &str) -> String {
    let lower = label.to_lowercase();
    match lower.strip_suffix(" color") {
        Some(rest) if !rest.is_empty() => rest.to_owned(),
        _ => lower,
    }
}

/// The value as a name in a sentence: `Raised at 23%` → `Raised`, `Pill` → `Pill`.
fn ref_of(reading: &Reading) -> String {
    if reading.detail.is_some() {
        match reading.text.split_once(" at ") {
            Some((head, _)) => head.to_owned(),
            None => reading.text.clone(),
        }
    } else {
        reading.text.clone()
    }
}

/// The formula of a reading without its numbers: `Primary #ca90d3 at Border opacity (23 %)` →
/// `Primary at Border opacity`.
fn formula_of(reading: &Reading) -> String {
    match &reading.detail {
        // The parenthesis is the number of what the value follows (`(23 %)`): it goes whole.
        Some(detail) => detail
            .split(" (")
            .next()
            .unwrap_or_default()
            .split(' ')
            .filter(|word| !word.starts_with('#'))
            .collect::<Vec<_>>()
            .join(" "),
        None => reading.text.clone(),
    }
}

fn long_form(reading: &Reading) -> String {
    reading
        .detail
        .clone()
        .unwrap_or_else(|| reading.text.clone())
}

/// The nearest ancestor node whose `toggle` is off: `(node, toggle)`.
fn switched_off(input: &LookInput<'_>, id: &str) -> Option<(String, String)> {
    // The opacity of a pinned application with no window sits with the icons, but the switch of the
    // Icon treatment does not govern it.
    if id.ends_with(".icons.idle-opacity") {
        return None;
    }
    let registry = input.registry();
    let mut ancestor = id.rfind('.').map(|dot| id[..dot].to_owned());
    while let Some(node_id) = ancestor {
        if let Some(toggle) = registry
            .node(&node_id)
            .and_then(|node| node.toggle.as_deref())
            .filter(|toggle| !toggle.is_empty() && *toggle != id)
        {
            let off = input
                .effective(toggle)
                .is_some_and(|value| matches!(value.trim(), "0" | "false" | ""));
            return off.then(|| (node_id, toggle.to_owned()));
        }
        ancestor = node_id.rfind('.').map(|dot| node_id[..dot].to_owned());
    }
    None
}

/// The name that wrote the text `raw` in the document `label` of the cascade: the Theme the draft is
/// a copy of when it holds the same text, else the document itself.
fn author_in_cascade(input: &LookInput<'_>, id: &str, label: &str, raw: &str) -> String {
    match input.source() {
        Some(source)
            if label == input.document_name()
                && source.values.get(id).map(String::as_str) == Some(raw) =>
        {
            source.name.clone()
        }
        _ => label.to_owned(),
    }
}

/// Why the line `id` reads as it does, or `None` for an id the registry does not know.
pub fn why_of(input: &LookInput<'_>, id: &str) -> Option<Why> {
    let registry = input.registry();
    let param = registry.param(id)?;
    let prov = provenance(input, id);
    let thing = thing_of(&row_label(registry, id));
    let raw = input.raw(id).unwrap_or_default().to_owned();
    let reading = read_value(registry, input.stacked(), id, &raw);
    // A step of the scale and a status color speak of the accent, whose generator is not a formula.
    if let Some(why) = accent_why(input, id, &prov) {
        return Some(why);
    }
    // Every setting a default refers to is set somewhere: Foundations has All settings.
    let full_source = default_source(registry, param);
    let source = full_source.as_ref();
    let default_reading = read_value(registry, input.stacked(), id, &param.default);
    let formula = match pure_alias(&param.default) {
        Some(target) => source_label(registry, target),
        None => formula_of(&default_reading),
    };
    let mut chain: Vec<WhyLine> = Vec::new();
    let mut action = None;
    let mut then_move = false;
    let builtin = builtin_level(input, id);

    let (answer, case) = match &prov.author {
        // A popup level written as a link to its parent follows it: there is nothing to reset.
        Author::Base { .. } | Author::Copy if super::level::links_to_parent(input, id) => {
            let parent = narrow_of(registry, id).map_or_else(String::new, |level| level.parent);
            (
                format!("This {thing} follows {parent}."),
                WhyCase::Follows { source: parent },
            )
        }
        // A popup level whose registry default is its own (the Overlay's radius): it is its own
        // from the start, as if it had written the value.
        Author::Registry if builtin.is_some() => {
            let (level, _) = builtin.as_ref().expect("checked by the guard");
            action = Some(WhyAction::FollowLevel {
                parent: level.parent.clone(),
            });
            let (have, its, they, does) = if level.name.ends_with('s') {
                ("have", "their", "they", "don't")
            } else {
                ("has", "its", "it", "doesn't")
            };
            (
                format!(
                    "{} {have} {its} own {thing}, so {they} {does} follow {}.",
                    level.name, level.parent
                ),
                WhyCase::Level {
                    name: level.name.clone(),
                    parent: level.parent.clone(),
                },
            )
        }
        Author::Layer { id: layer_id, name } => {
            chain.push(WhyLine {
                label: format!("Set by {name}"),
                value: long_form(&reading),
            });
            // The document under the winning layer, from the cascade: the entry before the winner
            // that is not the registry default.
            let entries = engine::cascade_of(registry, &input.cascade(), id).unwrap_or_default();
            if let Some(entry) = entries
                .iter()
                .rev()
                .skip(1)
                .find(|entry| !entry.label.starts_with("Default"))
            {
                chain.push(WhyLine {
                    label: format!(
                        "Under it, {}",
                        author_in_cascade(input, id, &entry.label, &entry.raw)
                    ),
                    value: long_form(&read_value(registry, input.stacked(), id, &entry.raw)),
                });
            }
            action = Some(WhyAction::EditLayer {
                id: layer_id.clone(),
                name: name.clone(),
            });
            (
                format!("{name} sets this {thing}, on top of the Theme."),
                WhyCase::Layer { name: name.clone() },
            )
        }
        Author::Base { .. } | Author::Copy => {
            let (name, subject) = match &prov.author {
                Author::Base { name, .. } => (name.clone(), name.clone()),
                _ => (prov.author_name.clone(), "You".to_owned()),
            };
            chain.push(WhyLine {
                label: format!("Set by {name}"),
                value: long_form(&reading),
            });
            let written = input.values().contains_key(id);
            let level = level_of_line(input, id).filter(|_| written);
            if written {
                action = Some(match (&level, source) {
                    (Some(level), _) => WhyAction::FollowLevel {
                        parent: level.parent.clone(),
                    },
                    (None, Some(source)) if source.accent => WhyAction::FollowAccent,
                    (None, Some(source)) => WhyAction::FollowAgain {
                        source: source.phrase.clone(),
                    },
                    (None, None) => WhyAction::UseDefault,
                });
                then_move = !matches!(prov.author, Author::Layer { .. }) && !input.in_layer();
            }
            if let Some(level) = &level {
                // A narrower level that keeps a value of its own.
                let plural = level.name.ends_with('s');
                let (have, its, they, does) = if plural {
                    ("have", "their", "they", "don't")
                } else {
                    ("has", "its", "it", "doesn't")
                };
                (
                    format!(
                        "{} {have} {its} own {thing}, so {they} {does} follow {}.",
                        level.name, level.parent
                    ),
                    WhyCase::Level {
                        name: level.name.clone(),
                        parent: level.parent.clone(),
                    },
                )
            } else {
                let by_you = matches!(prov.author, Author::Copy);
                match source {
                    None => (
                        format!("{subject} set this {thing} to {}.", ref_of(&reading)),
                        WhyCase::Set { by_you },
                    ),
                    Some(source) => {
                        if follows_source(input, source, &raw) {
                            let followed = references_in(&raw).next().map_or_else(
                                || source.phrase.clone(),
                                |id| phrase_of(registry, id),
                            );
                            (
                                format!("This {thing} follows {followed}."),
                                WhyCase::Follows { source: followed },
                            )
                        } else {
                            (
                                format!(
                                    "{subject} set this {thing} to {}, so it doesn't follow {}.",
                                    ref_of(&reading),
                                    source.phrase
                                ),
                                WhyCase::Leaves {
                                    source: source.phrase.clone(),
                                    by_you,
                                },
                            )
                        }
                    }
                }
            }
        }
        Author::Registry => {
            if let Some((node, toggle)) = switched_off(input, id) {
                let owner = parent_id_of(registry, &node).unwrap_or_else(|| node.clone());
                action = Some(WhyAction::TurnOn {
                    toggle,
                    name: label_of(registry, &owner),
                });
                if node.ends_with(".chip") {
                    (
                        "Module chips are off in this Theme.".to_owned(),
                        WhyCase::Off,
                    )
                } else {
                    (
                        format!("{} is off in this Theme.", label_of(registry, &node)),
                        WhyCase::Off,
                    )
                }
            } else {
                match source {
                    Some(source) => (
                        format!("This {thing} follows {}.", source.phrase),
                        WhyCase::Follows {
                            source: source.phrase.clone(),
                        },
                    ),
                    None => (
                        format!("This {thing} is at its default."),
                        WhyCase::AtDefault,
                    ),
                }
            }
        }
    };

    // A value that still follows its source has nothing to follow again: written with another
    // alpha or the like, it points at the source all the same. One cannot follow and offer
    // to follow.
    if matches!(case, WhyCase::Follows { .. }) {
        action = None;
    }

    // A value a layer owns is read against its type, which is what it no longer follows: the Theme
    // under the layer, not the Theme the shell draws, which holds the layer's own value.
    let type_line = input
        .layer()
        .filter(|_| input.in_layer() && input.values().contains_key(id))
        .and_then(|facts| {
            let raw = input.raw_below(id)?;
            Some(WhyLine {
                label: format!("All {}", facts.kind.plural()),
                value: read_value(registry, input.stacked(), id, raw).text,
            })
        });
    if let Some(line) = type_line {
        chain.push(line);
    } else {
        chain.push(WhyLine {
            label: "Default".to_owned(),
            value: formula,
        });
        if let Some(source) = &full_source {
            if source.accent {
                if let Some(accent) = input.effective("palette.primary.500") {
                    chain.push(WhyLine {
                        label: "Your accent".to_owned(),
                        value: accent,
                    });
                }
            } else if let Some(source_raw) = input.raw(&source.id) {
                let source_reading = read_value(registry, input.stacked(), &source.id, source_raw);
                chain.push(WhyLine {
                    label: "which is".to_owned(),
                    value: source_reading.text,
                });
            }
        }
    }
    chain.truncate(4);
    let mut actions: Vec<WhyAction> = action.into_iter().collect();
    let mut keeps = Vec::new();
    // A layer hands a value to the Theme of its type.
    if let Some(facts) = input.layer().filter(|_| input.in_layer())
        && input.values().contains_key(id)
    {
        actions.push(WhyAction::MoveToParent {
            place: format!("All {}", facts.kind.plural()),
        });
    }
    // A move to the next step wider that keeps the same value, in one step.
    if then_move
        && let Some(view) = scope_of(input, id)
        && let Some(at) = view.current()
        && let Some(rung) = view.rungs.iter().skip(at + 1).find(|rung| rung.moves())
    {
        // The parent of a narrower level goes by its own words (`Every Separator`, not `Width`).
        let place = match narrow_of(registry, id) {
            Some(level) if level_key(registry, &Reach::Parent, id) == rung.key => level.parent,
            _ => rung.name.clone(),
        };
        actions.push(WhyAction::MoveTo {
            key: rung.key.clone(),
            place,
        });
        keeps = rung.keeps.clone();
    }
    Some(Why {
        case,
        answer,
        chain,
        actions,
        keeps,
    })
}

/// Why a step of the scale or a status color reads as it does, or `None` for any other
/// line, the accent itself, and a value a layer above sets (which the general answer names).
fn accent_why(input: &LookInput<'_>, id: &str, prov: &super::source::Provenance) -> Option<Why> {
    if id == accent::ACCENT || matches!(prov.author, Author::Layer { .. }) {
        return None;
    }
    let step = accent::STEPS.contains(&id);
    if !step && !accent::STATUS.contains(&id) {
        return None;
    }
    let gives = accent::accent_gives(input, id)?;
    let value = input.effective(id)?;
    let name = row_label(input.registry(), id);
    let author = match &prov.author {
        Author::Base { name, .. } => Some((name.clone(), name.clone())),
        Author::Copy => Some((prov.author_name.clone(), "You".to_owned())),
        _ => None,
    };
    let mut chain = Vec::new();
    if let Some((name, _)) = &author {
        chain.push(WhyLine {
            label: format!("Set by {name}"),
            value: value.clone(),
        });
    }
    chain.push(WhyLine {
        label: "The accent gives".to_owned(),
        value: gives.clone(),
    });
    if let Some(accent) = input.effective(accent::ACCENT) {
        chain.push(WhyLine {
            label: "Your accent".to_owned(),
            value: accent,
        });
    }
    if accent::follows_accent(input, id) {
        let thing = thing_of(&name);
        return Some(Why {
            case: WhyCase::AccentFollows,
            answer: format!("The accent gives this {thing}."),
            chain,
            actions: Vec::new(),
            keeps: Vec::new(),
        });
    }
    let set = match &author {
        Some((_, subject)) => format!("{subject} set {name} to {value}"),
        None => format!("{name} is at its default"),
    };
    let (answer, action) = if step {
        (
            format!("{set}, so it doesn't follow the accent."),
            WhyAction::FollowAccentAgain { value: gives },
        )
    } else {
        (
            format!("{set}, so status colors don't match the accent."),
            WhyAction::MatchAccent,
        )
    };
    Some(Why {
        case: WhyCase::AccentLeaves,
        answer,
        chain,
        actions: vec![action],
        keeps: Vec::new(),
    })
}

/// The link a step of the scale breaks: written at the level the page edits, and no longer
/// what the accent gives. A status color has no hint: `Match the accent` says it.
fn accent_link(input: &LookInput<'_>, id: &str) -> Option<BrokenLink> {
    if !accent::STEPS.contains(&id) || id == accent::ACCENT {
        return None;
    }
    if accent::follows_accent(input, id) {
        return None;
    }
    Some(BrokenLink {
        source: "the accent".to_owned(),
        gives: accent::accent_gives(input, id)?,
        level: None,
    })
}

/// The popup level `id` that carries a default of its own worth another value than its parent's:
/// the level and what following the parent would give, in words. `None` when something is written
/// there, in a layer, and for a level that follows its parent.
pub(super) fn builtin_level(input: &LookInput<'_>, id: &str) -> Option<(NarrowOf, String)> {
    if input.in_layer() || input.values().contains_key(id) {
        return None;
    }
    let registry = input.registry();
    let parent = super::level::builtin_own_parent(registry, id)?;
    let level = narrow_of(registry, id)?;
    let mine = read_value(registry, input.stacked(), id, input.raw(id)?).text;
    let theirs = read_value(registry, input.stacked(), &parent, input.raw(&parent)?).text;
    (mine != theirs).then_some((level, theirs))
}

/// The level a written line is narrower than: the layer the page writes first, a level
/// under the type of its object, else the popup or the object of a module setting.
fn level_of_line(input: &LookInput<'_>, id: &str) -> Option<NarrowOf> {
    match input.layer().filter(|_| input.in_layer()) {
        Some(facts) => Some(NarrowOf {
            name: facts.name.clone(),
            parent: format!("All {}", facts.kind.plural()),
        }),
        None => narrow_of(input.registry(), id),
    }
}

/// The text `raw` still follows the setting the registry default refers to: it refers to it, or to a
/// setting that does. A tier of the shape scale counts as following Roundness.
fn follows_source(input: &LookInput<'_>, source: &DefaultSource, raw: &str) -> bool {
    let anchors = anchors_of(input.registry(), source);
    let anchors: Vec<&str> = anchors.iter().map(String::as_str).collect();
    let tier = super::tiers::Tier::from_param_id(&source.id).is_some();
    follows(input, raw, &anchors, tier)
}

/// A link the value of a line does not follow: the line shows it as a discreet hint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrokenLink {
    /// What the line no longer follows, as the screen names it: `Shared background`, `All Status
    /// bars`, `Large radius`.
    pub source: String,
    /// What following it again would give, in words: `Thin`, `Primary at 3%`.
    pub gives: String,
    /// The narrower level that keeps a value of its own (`main`, `Flyout`) when the link is to a
    /// parent level; `None` when it is to a setting the registry default refers to.
    pub level: Option<String>,
}

impl BrokenLink {
    /// The tooltip of the hint: `Doesn't follow Shared background, which gives Thin · Why this value`.
    pub fn tooltip(&self) -> String {
        format!("{} · Why this value", self.says())
    }

    /// The tooltip where no row opens Why (the page of a Bar, a Dock or a placed module):
    /// `Doesn't follow Shared background, which gives Thin`.
    pub fn says(&self) -> String {
        format!("Doesn't follow {}, which gives {}", self.source, self.gives)
    }
}

/// The link the line `id` breaks, if it breaks one: its value is written at the level the
/// page edits (by the Theme it comes from, by the copy, or in the layer of the object) and either
/// leaves the parent level or no longer follows the setting its registry default refers to. `None`
/// for an inherited value, a value a layer above sets, a literal default of the registry (there is
/// nothing to follow) and a value that still follows its source.
///
/// # Cost
///
/// One provenance, at most one walk of the references of the value (eight hops at most) and one
/// reading: tens of microseconds, the same as [`build_row`](super::row::build_row).
pub fn link_of(input: &LookInput<'_>, id: &str) -> Option<BrokenLink> {
    let param = input.registry().param(id)?;
    link_with(input, param, &provenance(input, id))
}

/// [`link_of`] with the provenance of the line already read.
pub(super) fn link_with(
    input: &LookInput<'_>,
    param: &Param,
    prov: &super::source::Provenance,
) -> Option<BrokenLink> {
    if super::level::links_to_parent(input, &param.id) {
        return None;
    }
    if !prov.written {
        // Nothing written, but a level of its own by its default: it does not follow the parent.
        return builtin_level(input, &param.id).map(|(level, gives)| BrokenLink {
            source: level.parent,
            gives,
            level: Some(level.name),
        });
    }
    if !matches!(prov.author, Author::Base { .. } | Author::Copy) {
        return None;
    }
    let registry = input.registry();
    let id = param.id.as_str();
    if let Some(level) = level_of_line(input, id) {
        // Following the parent again takes its value: the Theme under the layer, or the registry
        // default of the narrower key, which refers to the parent's.
        let gives = if input.in_layer() {
            read_value(registry, input.stacked(), id, input.raw_below(id)?).text
        } else {
            references_in(&param.default).next()?;
            read_value(registry, input.stacked(), id, &param.default).text
        };
        return Some(BrokenLink {
            source: level.parent,
            gives,
            level: Some(level.name),
        });
    }
    if let Some(link) = accent_link(input, id) {
        return Some(link);
    }
    let source = default_source(registry, param)?;
    if follows_source(input, &source, input.raw(id).unwrap_or_default()) {
        return None;
    }
    Some(BrokenLink {
        source: source_label(registry, &source.id),
        gives: read_value(registry, input.stacked(), id, &param.default).text,
        level: None,
    })
}

/// The settings whose reach counts as following `source`: the whole primary scale for the accent.
fn anchors_of(registry: &Registry, source: &DefaultSource) -> Vec<String> {
    if source.accent {
        registry
            .params()
            .iter()
            .filter(|param| param.id.starts_with("palette.primary."))
            .map(|param| param.id.clone())
            .collect()
    } else {
        vec![source.id.clone()]
    }
}

/// The draft after the action of Why, in a copy of the document. `None` when the action writes
/// nothing (`Edit <layer>` opens a place).
///
/// "Follow" removes the key: the line is the registry's again.
pub fn apply_why_action(input: &LookInput<'_>, id: &str, action: &WhyAction) -> Option<Values> {
    match action {
        WhyAction::FollowAccent | WhyAction::FollowAgain { .. } | WhyAction::UseDefault => {
            Some(engine::reset(input.values(), id))
        }
        WhyAction::FollowAccentAgain { value } => {
            engine::set_value(input.registry(), input.values(), id, value).ok()
        }
        WhyAction::MatchAccent => accent::status_writes(input, true).ok(),
        WhyAction::TurnOn { toggle, .. } => {
            engine::set_value(input.registry(), input.values(), toggle, "1").ok()
        }
        WhyAction::FollowLevel { .. } => {
            match super::level::builtin_own_parent(input.registry(), id) {
                // A level with a default of its own follows by a link, whatever it holds now.
                Some(parent) => engine::set_value(
                    input.registry(),
                    input.values(),
                    id,
                    &format!("{{{parent}}}"),
                )
                .ok(),
                None => Some(engine::reset(input.values(), id)),
            }
        }
        WhyAction::MoveTo { key, .. } => {
            let view = scope_of(input, id)?;
            let at = view.rungs.iter().position(|rung| rung.key == *key)?;
            view.choose_rung(at)
        }
        // The raw text the Theme ships, as it ships it: never normalized away, so that the draft
        // and the Theme as it ships read the same afterwards.
        WhyAction::ResetToTheme { value } => {
            let mut next = input.values().clone();
            match value {
                Some(value) => next.insert(id.to_owned(), value.clone()),
                None => next.remove(id),
            };
            Some(next)
        }
        WhyAction::EditLayer { .. } | WhyAction::MoveToParent { .. } => None,
    }
}

/// `Why this value` offers `Reset to what the Theme ships`: `shipped` is what the Theme being edited
/// ships for `id` (`None`: nothing, the key is not written as it ships), `written` what the draft
/// holds. Not when they are the same, when a layer above writes the line (the Theme would change
/// under it and the line would not), or when the Theme ships no value and an action of the line
/// already removes the key: that action is the same gesture under a name that says more.
pub fn theme_reset_of(
    why: &Why,
    shipped: Option<&String>,
    written: Option<&String>,
) -> Option<WhyAction> {
    if shipped == written {
        return None;
    }
    if why
        .actions
        .iter()
        .any(|action| matches!(action, WhyAction::EditLayer { .. }))
    {
        return None;
    }
    let removes = why.actions.iter().any(|action| {
        matches!(
            action,
            WhyAction::FollowAccent
                | WhyAction::FollowAgain { .. }
                | WhyAction::UseDefault
                | WhyAction::FollowLevel { .. }
        )
    });
    if shipped.is_none() && removes {
        return None;
    }
    Some(WhyAction::ResetToTheme {
        value: shipped.cloned(),
    })
}

/// `Move to All Status bars`: the value of the line leaves the layer and is written at the
/// same key of the Theme. The two documents after the move, the layer's first; `None` when the page is
/// not in layer mode or the layer holds no such value.
pub fn apply_move_to_parent(input: &LookInput<'_>, id: &str) -> Option<(Values, Values)> {
    let theme = input.outer()?;
    let raw = input.values().get(id)?;
    let moved = engine::set_value(input.registry(), theme.values(), id, raw).ok()?;
    Some((engine::reset(input.values(), id), moved))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(text: &str, detail: Option<&str>) -> Reading {
        Reading {
            text: text.to_owned(),
            detail: detail.map(str::to_owned),
            ..Reading::default()
        }
    }

    #[test]
    fn a_thing_is_the_label_without_its_color() {
        assert_eq!(thing_of("Border color"), "border");
        assert_eq!(thing_of("Tint color"), "tint");
        assert_eq!(thing_of("Radius"), "radius");
        assert_eq!(thing_of("Glass highlight"), "glass highlight");
        assert_eq!(thing_of("Color"), "color");
    }

    #[test]
    fn the_formula_keeps_the_names_and_drops_the_numbers() {
        let accent = reading(
            "Primary at 23 %",
            Some("Primary #ca90d3 at Border opacity (23 %)"),
        );
        assert_eq!(formula_of(&accent), "Primary at Border opacity");
        assert_eq!(formula_of(&reading("Pill", None)), "Pill");
        assert_eq!(ref_of(&accent), "Primary");
        assert_eq!(ref_of(&reading("24 px", None)), "24 px");
    }

    #[test]
    fn actions_say_what_they_do() {
        assert_eq!(
            WhyAction::FollowAccent.label(),
            "Use the value of the accent"
        );
        assert_eq!(
            WhyAction::FollowAgain {
                source: "Shared background".into()
            }
            .label(),
            "Use the value of Shared background"
        );
        assert_eq!(
            WhyAction::EditLayer {
                id: "frost".into(),
                name: "Frosted dock".into()
            }
            .label(),
            "Edit Frosted dock"
        );
        assert_eq!(
            WhyAction::FollowLevel {
                parent: "All popups".into()
            }
            .label(),
            "Use the value of All popups"
        );
        assert_eq!(
            WhyAction::MoveTo {
                key: "shell.background.grain.opacity".into(),
                place: "Shared background".into()
            }
            .label(),
            "Move to Shared background"
        );
        assert_eq!(
            WhyAction::TurnOn {
                toggle: "modules.bat.chip.enabled".into(),
                name: "Battery".into()
            }
            .label(),
            "Turn on for Battery"
        );
    }
}
