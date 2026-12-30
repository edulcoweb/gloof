//! Pick in Carve: what the desktop chain means for the editor, and what
//! the editor does with a drag.
//!
//! The shell tells Settings which registry nodes lie under the pointer ([`Chain`], narrowest first,
//! `modules.cpu.chip[2:1]` › `modules.cpu.chip` › `modules.cpu` › `bar[main-bar]`). The model turns
//! it into [`Selection`]s and into what the shell must outline, and turns a drop into a write of the
//! configuration draft. Nothing here knows of IPC messages or windows; the view converts.
//!
//! # The funnel
//!
//! [`levels`] lists, **widest first**, the selections a chain stands for: the object (the Status bar,
//! the Dock, the popups), then the module placed in it, then the part (`dock.items`, the chip of a
//! module, `bar.frame`; in the popups `surfaces.flyout`, then `surfaces.flyout.background`). Each one
//! keeps the [`Target`] the shell must outline for it, which can be narrower than the selection (the
//! Dock item `firefox`, where the selection is the part `dock.items`). A first click takes level 0, the
//! object; a click inside the current selection goes one level narrower ([`funnel_level`]).
//!
//! | Link of the chain                            | Level                                        |
//! | -------------------------------------------- | -------------------------------------------- |
//! | `bar[n]`, `dock[n]`                          | [`Object::Instance`]                         |
//! | `bar.frame[n]`, `dock.items[k]`, …           | the instance and the part                    |
//! | `modules.cpu.chip[z:i]`, `modules.cpu[z:i]`  | [`Object::Module`], then its part (the chip) |
//! | `dock.modules.tray[z:i]`                     | [`Object::Module`], then its part (`Size`)   |
//! | `dock.modules.applications.indicators.open-window[z:i]` | [`Object::Module`], its part `…indicators`, then `…indicators.open-window` |
//! | `bar.modules.separator[z:i]`                 | [`Object::Module`] (a variation is a level, no part) |
//! | `surfaces.flyout.background`                 | [`Object::Popups`] and the part              |
//! | `launcher`                                   | [`Object::Launcher`]                         |
//! | grouping nodes, `modules.cpu` without an instance… | no level (the type as a whole is the *scope*, [`scope_targets`]) |
//!
//! The marks the Dock draws on the icons of its applications (the dot of an open window, the focus
//! indicator, the counter) are tagged with the slot of the `applications` module in the Dock, not
//! with an application: they are the module's, set in its page. The outline of
//! `Indicators` is the three of them (`outline_of` adds the sub-parts of a part).
//!
//! # Walking the levels
//!
//! The wheel and `↑` `↓` walk the levels under the pointer: [`walk`] goes one step toward
//! the child or the parent, from the narrowest (the level a hover shows) while nothing has been
//! walked, and never past either end. The links of the chain that [`levels`] does not know
//! (`dock.modules`, a module without a slot) are no level, so they are no stop. [`thread`] says the
//! way down to a level (`Dock › Applications › Indicators › Open window`, cut at its start when it is
//! long), and [`click_level`] is the level a click selects: the one walked to, else the funnel's.
//!
//! # Two names for a module type
//!
//! The desktop names a module by its **registry segment** (`modules.active-window.chip`,
//! `dock.modules.tray`), the configuration by its **type** (`active_window`, `systray`). The model
//! keeps the configuration's: a [`Selection`] and a [`DropRequest`] hold the type the draft holds
//! (what [`objects::occurrence_at`] compares), and the registry segment is only rebuilt where the
//! Theme is read or the shell is told what to outline ([`config_module_type`] and
//! [`registry_module_segment`] go from one to the other, [`dragged_module`] and the levels of a
//! chain through the first, [`outline_of`] and [`scope_targets`] through the second).
//!
//! A module is addressed by its **slot** `zone:index` ([`slot`], [`parse_slot`]): the zone is its
//! number along the surface (0 Start, 1 Center, 2 End; the keys `start`, `center` and `end` are read
//! too), the index its position in the zone. A link whose instance is not a slot (a Dock module that
//! still carries a bare slot number) gives no module level: the pointer falls back to the part or the
//! object.
//!
//! # The drop
//!
//! [`drop_plan`] writes a drag of a module into a configuration draft through
//! [`objects::move_module`], [`objects::move_module_across`], [`objects::set_module_standby`] and
//! [`objects::remove_module`], and says what it did in one sentence (`Battery moved to the Start zone`,
//! `Battery moved to the Start zone of Dock main`, `Battery put in standby on Dock main`, `Battery
//! removed from Dock main`). A module dragged to another Status bar or Dock goes where the
//! drop aimed, options kept, if that object takes it ([`objects::accepting_objects`], one truth with
//! the Add sheet and the Library: the Modules the object hosts, not installed, not held once
//! already) and the move is refused, with nothing written, if it does not. It refuses what it cannot
//! do safely: a stale place, an object that does not take the module, a removal that is not asked for
//! ([`Fate`]).
//!
//! # The place
//!
//! [`place_plan_with`] is the same for a click on a zone (Place): a new Module put on a zone, or
//! a Module in standby put on one and back on the bar. Nothing is written to the disk; the draft is.

use std::fmt;

use loof_ipc::pick::{Link, Target};
use serde_json::Value;

use crate::carve::{
    Object, Reach, Selection, config_module_type, placed_sub_parts, registry_module_segment,
};
use crate::catalog::ModuleLibrary;
use crate::config_schema::ConfigSchema;
use crate::cost::Cost;
use crate::nav::{ObjectKind, object_instances};
use crate::objects::{self, Zone};
use crate::options::Scope;
use crate::state::SettingsModel;

// ---------------------------------------------------------------------------------------------
// Slots
// ---------------------------------------------------------------------------------------------

/// The slot of a module as the shell names its instance: `zone:index`, the zone by number.
pub fn slot(zone: Zone, index: usize) -> String {
    let zone = match zone {
        Zone::Start => 0,
        Zone::Center => 1,
        Zone::End => 2,
    };
    format!("{zone}:{index}")
}

/// Reads a slot (`2:1`, `end:1`). `None` for anything else, a bare number included.
pub fn parse_slot(text: &str) -> Option<(Zone, usize)> {
    let (zone, index) = text.split_once(':')?;
    let zone = match zone {
        "0" => Zone::Start,
        "1" => Zone::Center,
        "2" => Zone::End,
        key => Zone::from_key(key)?,
    };
    Some((zone, index.parse().ok()?))
}

// ---------------------------------------------------------------------------------------------
// The levels of a chain
// ---------------------------------------------------------------------------------------------

/// One level of the funnel: what is selected, and what the shell outlines for it.
#[derive(Clone, Debug, PartialEq)]
pub struct PickLevel {
    pub selection: Selection,
    /// The place under the pointer for this level, exactly as the chain named it.
    pub outline: Target,
}

/// What a node of the chain is.
enum Node<'a> {
    Object(ObjectKind),
    /// A part of a Status bar or a Dock (`bar.frame`, `dock.items`).
    Part(ObjectKind, &'a str),
    /// A placed module; `part` when the node is below `modules.<type>` (the chip).
    Module {
        module_type: &'a str,
        part: bool,
    },
    Popups,
    Popup(&'a str),
    Launcher,
    /// A grouping node or a node Carve does not select.
    Skip,
}

fn classify(node: &str) -> Node<'_> {
    let object = |prefix: &str, kind| {
        let rest = node.strip_prefix(prefix)?.strip_prefix('.');
        Some(match rest {
            None => Node::Object(kind),
            Some("modules") => Node::Skip,
            Some(rest) => match rest.strip_prefix("modules.") {
                Some(rest) => match rest.split('.').next().unwrap_or_default() {
                    "" | "common" => Node::Skip,
                    // What the object keeps for the module: a part of its page, when it is one.
                    module_type => Node::Module {
                        module_type,
                        part: true,
                    },
                },
                None => Node::Part(kind, node),
            },
        })
    };
    if node == "bar" || node.starts_with("bar.") {
        return object("bar", ObjectKind::StatusBar).unwrap_or(Node::Skip);
    }
    if node == "dock" || node.starts_with("dock.") {
        return object("dock", ObjectKind::Dock).unwrap_or(Node::Skip);
    }
    if let Some(rest) = node.strip_prefix("modules.") {
        let mut segments = rest.split('.');
        return match segments.next().unwrap_or_default() {
            "" | "common" => Node::Skip,
            module_type => Node::Module {
                module_type,
                part: segments.next().is_some(),
            },
        };
    }
    match node {
        "surfaces" => Node::Popups,
        "launcher" => Node::Launcher,
        _ if node.starts_with("surfaces.") => Node::Popup(node),
        _ if node.starts_with("launcher.") => Node::Launcher,
        _ => Node::Skip,
    }
}

/// The object a chain is on: the Status bar or the Dock named by its widest link (or by `surface`),
/// the popups, the Launcher. `None` for a chain that names none.
fn object_of(surface: &str, chain: &[Link]) -> Option<(Object, Target)> {
    for link in chain.iter().rev() {
        let target = |node: &str| Target {
            node: node.to_owned(),
            instance: link.instance.clone(),
        };
        match classify(&link.node) {
            Node::Object(kind) | Node::Part(kind, _) => {
                // An item or a module is named by its own key: only the Status bar or the Dock
                // link carries the surface's name.
                let name = match classify(&link.node) {
                    Node::Object(_) => link.instance.as_deref().filter(|name| !name.is_empty()),
                    _ => None,
                };
                let name = name.unwrap_or(surface);
                let target = Target {
                    node: kind.theme_node().to_owned(),
                    instance: Some(name.to_owned()),
                };
                return Some((Object::instance(kind, name), target));
            }
            Node::Popups | Node::Popup(_) => {
                return Some((Object::Popups, target("surfaces")));
            }
            Node::Launcher => return Some((Object::Launcher, target("launcher"))),
            Node::Module { .. } | Node::Skip => {}
        }
    }
    None
}

/// The levels `link` adds under `object`: none, one, or two for the chip of a module, up to three for
/// a mark the Dock draws for one (`Applications`, `Indicators`, `Open window`).
fn levels_of(object: &Object, link: &Link) -> Vec<PickLevel> {
    let outline = Target {
        node: link.node.clone(),
        instance: link.instance.clone(),
    };
    let level = |selection: Selection| PickLevel {
        selection,
        outline: outline.clone(),
    };
    match classify(&link.node) {
        Node::Object(_) | Node::Popups | Node::Launcher => {
            vec![level(Selection::new(object.clone()))]
        }
        Node::Part(kind, node) => {
            let mut selection = Selection::new(object.clone());
            match object.kind() == Some(kind) && selection.descend_part(node) {
                true => vec![level(selection)],
                false => Vec::new(),
            }
        }
        Node::Popup(node) => {
            let mut selection = Selection::new(object.clone());
            match selection.descend_part(node) {
                true => vec![level(selection)],
                false => Vec::new(),
            }
        }
        Node::Module { module_type, part } => {
            let (Object::Instance { kind, name }, Some((zone, index))) =
                (object, link.instance.as_deref().and_then(parse_slot))
            else {
                return Vec::new();
            };
            let module = Selection::new(Object::module(
                *kind,
                name.clone(),
                zone,
                index,
                config_module_type(module_type),
            ));
            let mut levels = vec![level(module.clone())];
            if part {
                let mut with_part = module;
                if with_part.descend_part(&link.node) {
                    // A second-level part (`Open window`) comes after the first (`Indicators`).
                    let mut first = with_part.clone();
                    if first.up() && first.part().is_some() {
                        levels.push(level(first));
                    }
                    levels.push(level(with_part));
                }
            }
            levels
        }
        Node::Skip => Vec::new(),
    }
}

/// The levels of the funnel for a chain, widest first (the object, then each narrower part). Empty
/// for a chain that names no object. `surface` is the surface that reported the chain, used when the
/// chain does not name it.
///
/// Two consecutive levels that select the same thing are one level, the narrower outline kept
/// (`dock.items[firefox]` over `dock.items`).
pub fn levels(surface: &str, chain: &[Link]) -> Vec<PickLevel> {
    let Some((object, target)) = object_of(surface, chain) else {
        return Vec::new();
    };
    let mut levels = vec![PickLevel {
        selection: Selection::new(object.clone()),
        outline: target,
    }];
    for link in chain.iter().rev() {
        for next in levels_of(&object, link) {
            match levels.last_mut() {
                Some(last) if last.selection == next.selection => *last = next,
                _ => levels.push(next),
            }
        }
    }
    // A popup on the desktop is itself the object a click names: the Flyout, not the Popups.
    if object == Object::Popups && levels.len() > 1 {
        levels.remove(0);
    }
    levels
}

/// The level a click goes to: the object (0) for a first click, or one narrower when the click is
/// inside the current selection (`previous`, its face and state ignored); at the narrowest, it
/// stays. `levels` is the result of [`levels`].
pub fn funnel_level(levels: &[PickLevel], previous: Option<&Selection>) -> usize {
    let last = levels.len().saturating_sub(1);
    let within = previous.and_then(|previous| {
        levels.iter().position(|level| {
            level.selection.object() == previous.object()
                && level.selection.kept_part() == previous.kept_part()
        })
    });
    within.map_or(0, |at| (at + 1).min(last))
}

/// The level a click selects: the one the user has walked to (`walked`, an index of `levels`), else the
/// one the funnel goes to ([`funnel_level`]). Never past the narrowest.
pub fn click_level(
    levels: &[PickLevel],
    previous: Option<&Selection>,
    walked: Option<usize>,
) -> usize {
    match walked {
        Some(at) => at.min(levels.len().saturating_sub(1)),
        None => funnel_level(levels, previous),
    }
}

/// One step along `levels` from `at` (an index; `None` is the narrowest, where a hover stands): toward
/// the child when `narrower`, else toward the parent. It stays at either end.
pub fn walk(levels: &[PickLevel], at: Option<usize>, narrower: bool) -> usize {
    let last = levels.len().saturating_sub(1);
    let at = at.map_or(last, |at| at.min(last));
    if narrower {
        (at + 1).min(last)
    } else {
        at.saturating_sub(1)
    }
}

/// The most characters the thread of a pill holds, the ellipsis included.
pub const THREAD_MAX: usize = 44;

/// The ellipsis a thread starts with when its widest names were cut.
const THREAD_CUT: &str = "\u{2026} \u{203a} ";

/// The joint between the names of a thread.
const THREAD_JOINT: &str = " \u{203a} ";

/// The name of a level in the thread: the object by its kind (`Dock`, not which one), the module or
/// the part by its registry label (`label_of`, as for the breadcrumb).
pub fn level_label(level: &PickLevel, label_of: &dyn Fn(&str) -> Option<String>) -> String {
    match (level.selection.kept_part(), level.selection.object()) {
        (None, Object::Instance { kind, .. }) => kind.singular().to_owned(),
        _ => level.selection.title(label_of),
    }
}

/// The thread of `levels` down to `at`, widest first (`Dock › Applications › Indicators › Open
/// window`). Longer than [`THREAD_MAX`] characters, its widest names give way to an ellipsis; the level
/// itself is always there.
pub fn thread(
    levels: &[PickLevel],
    at: usize,
    label_of: &dyn Fn(&str) -> Option<String>,
) -> String {
    let names: Vec<String> = levels
        .iter()
        .take(at.saturating_add(1))
        .map(|level| level_label(level, label_of))
        .collect();
    let width = |names: &[String]| {
        let text: usize = names.iter().map(|name| name.chars().count()).sum();
        text + names.len().saturating_sub(1) * THREAD_JOINT.chars().count()
    };
    let mut from = 0;
    while from + 1 < names.len() {
        let cut = if from > 0 {
            THREAD_CUT.chars().count()
        } else {
            0
        };
        if width(&names[from..]) + cut <= THREAD_MAX {
            break;
        }
        from += 1;
    }
    let cut = if from > 0 { THREAD_CUT } else { "" };
    format!("{cut}{}", names[from..].join(THREAD_JOINT))
}

impl Selection {
    /// The selection a click on `chain` makes, at `level` of [`levels`] (0 the object, past the
    /// narrowest: the narrowest), on the `Look` face. The `Objects` root for a chain that names no
    /// object.
    pub fn from_chain(surface: &str, chain: &[Link], level: usize) -> Self {
        let levels = levels(surface, chain);
        levels
            .get(level.min(levels.len().saturating_sub(1)))
            .map_or_else(Self::root, |level| level.selection.clone())
    }
}

// ---------------------------------------------------------------------------------------------
// What the shell outlines
// ---------------------------------------------------------------------------------------------

fn at(node: impl Into<String>, instance: Option<String>) -> Target {
    Target {
        node: node.into(),
        instance,
    }
}

/// The nodes a module of this type (the configuration's) can be tagged with: its chip, the module
/// itself, and the node of the modules the Dock and the Status bar name apart (`dock.modules.tray`).
fn module_nodes(kind: Option<ObjectKind>, module_type: &str) -> Vec<String> {
    let module_type = registry_module_segment(module_type);
    let mut nodes = vec![
        format!("modules.{module_type}.chip"),
        format!("modules.{module_type}"),
    ];
    if let Some(kind) = kind {
        nodes.push(format!("{}.modules.{module_type}", kind.theme_node()));
    }
    nodes
}

/// The places `selection` stands for. `exact` keeps the instance (« this Dock »); otherwise every
/// place of the node answers (« all Docks »).
fn targets_of(selection: &Selection, exact: bool) -> Vec<Target> {
    let part = selection.part();
    let named = |instance: String| exact.then_some(instance);
    match selection.object() {
        Object::Root
        | Object::Launcher
        | Object::Modules
        | Object::Composition
        | Object::AllModules
        | Object::Effect { .. }
        | Object::Effects => Vec::new(),
        Object::Type { kind } => vec![at(part.unwrap_or(kind.theme_node()), None)],
        Object::Instance { kind, name } => {
            match part {
                None => vec![at(kind.theme_node(), named(name.clone()))],
                // The band and the background are tagged with the surface, the items with their key.
                Some(part) if part.ends_with(".frame") || part.ends_with(".background") => {
                    vec![at(part, named(name.clone()))]
                }
                Some(part) => vec![at(part, None)],
            }
        }
        Object::Module {
            kind,
            zone,
            index,
            module_type,
            ..
        } => {
            let slot = named(slot(*zone, *index));
            match part {
                Some(part) => with_sub_parts(part)
                    .into_iter()
                    .map(|node| at(node, slot.clone()))
                    .collect(),
                None if !exact => variation_nodes(module_type)
                    .into_iter()
                    .map(|node| at(node, None))
                    .collect(),
                None => module_nodes(Some(*kind), module_type)
                    .into_iter()
                    .map(|node| at(node, slot.clone()))
                    .collect(),
            }
        }
        Object::ModuleType { module_type } => match part {
            Some(part) => with_sub_parts(part)
                .into_iter()
                .map(|node| at(node, None))
                .collect(),
            None => variation_nodes(module_type)
                .into_iter()
                .map(|node| at(node, None))
                .collect(),
        },
        Object::Popups if exact => vec![at(part.unwrap_or("surfaces"), None)],
        Object::Popups => popup_nodes(part, selection.reach())
            .into_iter()
            .map(|node| at(node, None))
            .collect(),
    }
}

/// A part of a module and the boxes the desktop tags below it: `Indicators` is the dot, the focus and
/// the counter (`dock.modules.applications.indicators.<mark>`), none of which is tagged with the part
/// itself, so they come first (the one place to outline when no click named it is the first).
fn with_sub_parts(part: &str) -> Vec<String> {
    let mut nodes = placed_sub_parts(part);
    nodes.push(part.to_owned());
    nodes
}

/// The popups a gesture at the level `reach` changes, dashed: every popup at the parent, the one it
/// names at a narrower level. The part follows (`surfaces.flyout.background` →
/// `surfaces.panel.background`).
fn popup_nodes(part: Option<&str>, reach: &Reach) -> Vec<String> {
    let rest = part
        .and_then(|part| part.strip_prefix("surfaces."))
        .and_then(|rest| rest.split_once('.'))
        .map(|(_, rest)| rest);
    let kinds: Vec<&str> = match reach {
        Reach::Parent => vec!["flyout", "overlay", "panel"],
        Reach::Narrow(kind) => vec![kind.as_str()],
    };
    kinds
        .into_iter()
        .map(|kind| match rest {
            Some(rest) => format!("surfaces.{kind}.{rest}"),
            None => format!("surfaces.{kind}"),
        })
        .collect()
}

/// The nodes every module of this type is tagged with: its own, and the ones the Dock and the Status
/// bar keep for it.
fn variation_nodes(module_type: &str) -> Vec<String> {
    let segment = registry_module_segment(module_type);
    let mut nodes = module_nodes(None, module_type);
    nodes.extend(
        [ObjectKind::Dock, ObjectKind::StatusBar]
            .map(|kind| format!("{}.modules.{segment}", kind.theme_node())),
    );
    nodes
}

/// What the shell outlines (2 px) for `selection`: the object, or its part. The part is outlined
/// everywhere it appears except the band and the background, which belong to one surface. A module
/// is outlined by its slot, whichever of its candidate nodes the shell tagged. Use
/// [`PickLevel::outline`] for the narrower outline of the chain just clicked.
pub fn outline_of(selection: &Selection) -> Vec<Target> {
    targets_of(selection, true)
}

/// The places the value of `selection` applies to, dashed, for the scope tool: none under
/// [`Scope::Here`] (the selection is outlined already), every place of the node under [`Scope::All`]
/// (`All Docks`, `Every Battery`, the part in every Dock).
pub fn scope_targets(selection: &Selection, scope: Scope) -> Vec<Target> {
    match scope {
        Scope::Here => Vec::new(),
        Scope::All => targets_of(selection, false),
    }
}

/// The drop zones of an object, for a drag of a module: its three zones, in order. The Status bar
/// zones are `bar.start`, `bar.center` and `bar.end`; the Dock ones are named the same way.
pub fn zone_targets(kind: ObjectKind, surface: &str) -> Vec<Target> {
    Zone::ALL
        .into_iter()
        .map(|zone| {
            at(
                format!("{}.{}", kind.theme_node(), zone.key()),
                Some(surface.to_owned()),
            )
        })
        .collect()
}

/// For each module type the draft holds, the zones of every object that takes it: what the shell
/// aims a dragged module at besides its own object. The type is the registry segment the desktop names
/// the module by (`tray`, not `systray`); the objects are those of [`objects::accepting_objects`], so
/// the shell lights what the drop would accept and nothing else. Types in the order they first appear
/// in the configuration; a type no object takes (a once-only module the others hold already, an
/// installed one) has no entry.
pub fn accepts_table(
    config: &Value,
    schema: &ConfigSchema,
    installed: &ModuleLibrary,
) -> Vec<(String, Vec<Target>)> {
    let mut types: Vec<String> = Vec::new();
    for kind in [ObjectKind::StatusBar, ObjectKind::Dock] {
        for name in object_instances(config, kind) {
            for zone in Zone::ALL {
                for occurrence in objects::occurrences(config, kind, &name, zone) {
                    if !occurrence.module_type.is_empty()
                        && !types.contains(&occurrence.module_type)
                    {
                        types.push(occurrence.module_type);
                    }
                }
            }
        }
    }
    types
        .into_iter()
        .filter_map(|module_type| {
            let targets: Vec<Target> =
                objects::accepting_objects(config, schema, installed, &module_type)
                    .iter()
                    .flat_map(|(kind, name)| zone_targets(*kind, name))
                    .collect();
            (!targets.is_empty())
                .then(|| (registry_module_segment(&module_type).to_owned(), targets))
        })
        .collect()
}

/// The zone a drop target names (`bar.end`), `None` for any other node.
pub fn zone_of_target(target: &Target) -> Option<Zone> {
    let (object, zone) = target.node.split_once('.')?;
    matches!(object, "bar" | "dock")
        .then(|| Zone::from_key(zone))
        .flatten()
}

// ---------------------------------------------------------------------------------------------
// Tab
// ---------------------------------------------------------------------------------------------

/// The object `Tab` (`delta` 1) or `Shift+Tab` (-1) leads to: the Status bars in configuration
/// order, then the Docks, wrapping around, the Launcher left out. A selection that is not on one of
/// them (the root, a type, the popups) starts from the front for a step forward and from the back for
/// a step back. The face is kept; the part and the state are not. `None` when nothing is to go to
/// or the selection would not change.
pub fn cycle_object(config: &Value, selection: &Selection, delta: isize) -> Option<Selection> {
    let order: Vec<(ObjectKind, String)> = [ObjectKind::StatusBar, ObjectKind::Dock]
        .into_iter()
        .flat_map(|kind| {
            object_instances(config, kind)
                .into_iter()
                .map(move |name| (kind, name))
        })
        .collect();
    let count = isize::try_from(order.len())
        .ok()
        .filter(|count| *count > 0)?;
    if delta == 0 {
        return None;
    }
    let current = match selection.object() {
        Object::Instance { kind, name } => Some((*kind, name.as_str())),
        Object::Module { kind, instance, .. } => Some((*kind, instance.as_str())),
        _ => None,
    }
    .and_then(|(kind, name)| {
        order
            .iter()
            .position(|(other, other_name)| *other == kind && other_name == name)
    });
    let base = match current {
        Some(at) => isize::try_from(at).ok()?,
        None if delta > 0 => -1,
        None => count,
    };
    let (kind, name) = order.get((base + delta).rem_euclid(count) as usize)?;
    // The next object is designated the same way: its page writes for whom the page left did.
    let next = Selection::new(Object::instance(*kind, name.clone()))
        .with_face(selection.face())
        .with_scope(selection.scope());
    (next != *selection).then_some(next)
}

// ---------------------------------------------------------------------------------------------
// The drop
// ---------------------------------------------------------------------------------------------

/// A module dragged on the desktop, as the editor receives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DropRequest {
    /// The Status bar or the Dock the module comes from (its name).
    pub surface: String,
    /// The type of the module that was picked up, as the configuration names it (`systray`, not the
    /// registry's `tray`): a drop that finds another type at `from` is stale.
    pub module_type: String,
    /// Where the module was.
    pub from: (Zone, usize),
    /// Where it was dropped: a zone and the position it was dropped at **before** the move (the
    /// number of modules before the caret; the zone length for the end), as
    /// [`objects::move_module`] reads it. `None` outside every zone.
    pub to: Option<(Zone, usize)>,
    /// The Status bar or the Dock the zone `to` belongs to, when it is not `surface`: the module goes
    /// from an object to another, and `to.1` is a plain insertion position there. `None`: the
    /// zone is `surface`'s own.
    pub to_surface: Option<String>,
    /// What the drop does to the module. Anything but [`Fate::Zone`] has no zone in `to`.
    pub fate: Fate,
}

/// What becomes of a dragged module. A zone is named by `to`; the two others take the module off the
/// bar, one of them for good.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fate {
    /// Dropped on a zone: it moves there. With no zone in `to`, nothing was targeted.
    #[default]
    Zone,
    /// Dropped on the Standby tile: it stays declared at its place, not shown.
    Standby,
    /// Dropped on the Remove tile: the only case that removes the module.
    Remove,
}

impl DropRequest {
    /// [`DropRequest::from_chain_fate`] for the two fates that need no tile: a zone, or `outside` (the
    /// removal).
    pub fn from_chain(
        surface: &str,
        from: &[Link],
        to: Option<(&Target, usize)>,
        outside: bool,
    ) -> Result<Self, DropRefusal> {
        let fate = if outside { Fate::Remove } else { Fate::Zone };
        Self::from_chain_fate(surface, from, to, fate)
    }

    /// Builds the request from the chain of the dragged module (the widest link naming a slot gives
    /// the zone, index and type) and the drop zone it landed in (`to`: the zone target and the
    /// position in it). A zone of another object (its `instance` is not `surface`) is a move to
    /// that object; whether it takes the module is [`SettingsModel::apply_drop`]'s to say.
    pub fn from_chain_fate(
        surface: &str,
        from: &[Link],
        to: Option<(&Target, usize)>,
        fate: Fate,
    ) -> Result<Self, DropRefusal> {
        let (module_type, place) = dragged_module(from).ok_or(DropRefusal::NotAModule)?;
        let to_surface = to.and_then(|(target, _)| {
            target
                .instance
                .as_deref()
                .filter(|name| *name != surface)
                .map(str::to_owned)
        });
        let to = match to {
            None => None,
            Some((target, index)) => {
                Some((zone_of_target(target).ok_or(DropRefusal::NotAZone)?, index))
            }
        };
        Ok(Self {
            surface: surface.to_owned(),
            module_type,
            from: place,
            to,
            to_surface,
            fate,
        })
    }
}

/// The module a chain stands on: its type, as the configuration names it, and its slot. `None` when
/// no link is a placed module.
pub fn dragged_module(chain: &[Link]) -> Option<(String, (Zone, usize))> {
    chain.iter().find_map(|link| match classify(&link.node) {
        Node::Module { module_type, .. } => Some((
            config_module_type(module_type).to_owned(),
            parse_slot(link.instance.as_deref()?)?,
        )),
        _ => None,
    })
}

/// What a drop did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropAction {
    /// To another zone.
    Moved,
    /// Within its zone.
    Reordered,
    /// Put in standby: still declared, still at its place.
    Standby,
    Removed,
}

/// The write of a drop, and the words for it.
#[derive(Clone, Debug, PartialEq)]
pub struct DropPlan {
    pub kind: ObjectKind,
    pub surface: String,
    pub module_type: String,
    pub action: DropAction,
    pub from: (Zone, usize),
    /// Where the module is now; `None` once removed.
    pub placed: Option<(Zone, usize)>,
    /// The object it moved to, when it left `surface`: its kind and name. `None` otherwise.
    pub moved_to: Option<(ObjectKind, String)>,
    /// `Battery moved to the Start zone`, `Battery moved to the Start zone of Dock main`, `Battery
    /// put in standby on Dock main`, `Battery removed from Dock main`.
    pub sentence: String,
    /// A restart for the bare plan; [`SettingsModel::apply_drop`] lowers it to live when the
    /// running shell applies the draft without one.
    pub cost: Cost,
}

impl DropPlan {
    /// The sentence with its cost, as the toast and the recap show it: `Battery moved to the Start
    /// zone · restarts the shell`.
    pub fn line(&self) -> String {
        match self.cost {
            Cost::Restart => format!("{} · restarts the shell", self.sentence),
            Cost::Live | Cost::Immediate => self.sentence.clone(),
        }
    }

    /// The selection after the drop: the module at its new place, in the object it moved to, or the
    /// object it left.
    pub fn selection(&self) -> Selection {
        let (kind, surface) = match &self.moved_to {
            Some((kind, surface)) => (*kind, surface.clone()),
            None => (self.kind, self.surface.clone()),
        };
        match self.placed {
            Some((zone, index)) => Selection::new(Object::module(
                kind,
                surface,
                zone,
                index,
                self.module_type.clone(),
            )),
            None => Selection::new(Object::instance(kind, surface)),
        }
    }
}

/// Why a drop changed nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropRefusal {
    /// No Status bar or Dock of that name in the draft.
    UnknownObject,
    /// The module is no longer at that place (or is another module), or the position is past the end
    /// of the zone.
    Stale,
    /// Neither a zone, Standby nor Remove: nothing to do with the module.
    NoTarget,
    /// A zone and also Standby or Remove.
    Ambiguous,
    /// The module lands where it already is.
    Unchanged,
    /// The dragged chain holds no placed module.
    NotAModule,
    /// The drop target is not a zone.
    NotAZone,
    /// A Place from standby, and the module is not in standby.
    NotInStandby,
    /// A Place or a move of a module the object does not take (the Modules it hosts do not list it,
    /// it is installed, or the object has it already and takes it once).
    NotOffered,
}

impl fmt::Display for DropRefusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::UnknownObject => "That object is not in the configuration any more",
            Self::Stale => "That module is no longer where it was",
            Self::NoTarget => "Drop the module on a zone, Turn off or Remove",
            Self::Ambiguous => "A module is dropped on a zone, Turn off or Remove, not on several",
            Self::Unchanged => "The module stays where it is",
            Self::NotAModule => "That is not a module",
            Self::NotAZone => "That is not a zone",
            Self::NotInStandby => "That module is not off",
            Self::NotOffered => "That object does not take that module",
        })
    }
}

impl std::error::Error for DropRefusal {}

/// [`drop_plan_with`] with the module type spelled out as its label.
pub fn drop_plan(config: &mut Value, request: &DropRequest) -> Result<DropPlan, DropRefusal> {
    drop_plan_with(config, request, &|_| None)
}

/// Writes the drop into `config`, the configuration draft, and says what it did. `label_of` gives
/// the label of a module type (`bat` → « Battery »). On a refusal `config` is untouched.
///
/// - A zone: the module moves there, at the position dropped at. Within its zone it is reordered; the
///   position is read before the move, so a later one counts the module itself.
/// - A zone of another object (`to_surface`): the module leaves its place (zone and rank) for
///   the one aimed at, options kept; see [`drop_plan_ruled`] for what the destination must take.
/// - [`Fate::Standby`], with no zone: the module is put in standby, at its place.
/// - [`Fate::Remove`], with no zone: the module is removed. It is the only removal.
/// - A place that no longer holds that module, or a position past the end of the zone: refused.
pub fn drop_plan_with(
    config: &mut Value,
    request: &DropRequest,
    label_of: &dyn Fn(&str) -> Option<String>,
) -> Result<DropPlan, DropRefusal> {
    drop_plan_ruled(config, request, label_of, &|_, _, _, _| true, &|_, _, _| {
        true
    })
}

/// [`drop_plan_with`] under the rules of the Modules. `offered(config, kind, name, module_type)` says
/// whether the object a module moves to takes it ([`objects::addable_modules`]: its Modules list it, it
/// is not installed, it is not placed once already); `keeps(kind, module_type, option)` whether an
/// option of the module still means something on that kind of object. A module lands on an object that
/// takes it, or the move is refused with [`DropRefusal::NotOffered`] and nothing is written.
pub fn drop_plan_ruled(
    config: &mut Value,
    request: &DropRequest,
    label_of: &dyn Fn(&str) -> Option<String>,
    offered: &dyn Fn(&Value, ObjectKind, &str, &str) -> bool,
    keeps: &dyn Fn(ObjectKind, &str, &str) -> bool,
) -> Result<DropPlan, DropRefusal> {
    let name = request.surface.as_str();
    let kind_of = |config: &Value, name: &str| {
        [ObjectKind::Dock, ObjectKind::StatusBar]
            .into_iter()
            .find(|kind| objects::find_instance(config, *kind, name).is_some())
    };
    let kind = kind_of(config, name).ok_or(DropRefusal::UnknownObject)?;
    let (zone, index) = request.from;
    let here = objects::occurrence_at(config, kind, name, zone, index).ok_or(DropRefusal::Stale)?;
    if here.module_type != request.module_type {
        return Err(DropRefusal::Stale);
    }
    let label = label_of(&request.module_type).unwrap_or_else(|| humanize(&request.module_type));
    let mut next = config.clone();
    let mut moved_to = None;
    let (action, placed, sentence) = match (request.to, request.fate) {
        (Some(_), Fate::Standby | Fate::Remove) => return Err(DropRefusal::Ambiguous),
        (None, Fate::Zone) => return Err(DropRefusal::NoTarget),
        (None, Fate::Remove) => {
            objects::remove_module(&mut next, kind, name, zone, index);
            (
                DropAction::Removed,
                None,
                format!("{label} removed from {}", kind.title(name)),
            )
        }
        (None, Fate::Standby) => {
            if here.standby() {
                return Err(DropRefusal::Unchanged);
            }
            objects::set_module_standby(&mut next, kind, name, zone, index, true);
            (
                DropAction::Standby,
                Some(request.from),
                format!("{label} turned off on {}", kind.title(name)),
            )
        }
        (Some((to_zone, to_index)), Fate::Zone)
            if request
                .to_surface
                .as_deref()
                .is_some_and(|other| other != name) =>
        {
            // To another object: it must exist, take the module, and have the room the drop aimed at.
            let other = request.to_surface.as_deref().unwrap_or_default();
            let other_kind = kind_of(config, other).ok_or(DropRefusal::UnknownObject)?;
            if to_index > objects::occurrences(config, other_kind, other, to_zone).len() {
                return Err(DropRefusal::Stale);
            }
            if !offered(config, other_kind, other, &request.module_type) {
                return Err(DropRefusal::NotOffered);
            }
            let placed = objects::move_module_across(
                &mut next,
                (kind, name, request.from),
                (other_kind, other, (to_zone, to_index)),
                &|option| keeps(other_kind, &request.module_type, option),
            )
            .ok_or(DropRefusal::Stale)?;
            moved_to = Some((other_kind, other.to_owned()));
            (
                DropAction::Moved,
                Some(placed),
                format!(
                    "{label} moved to the {} zone of {}",
                    to_zone.label(),
                    other_kind.title(other)
                ),
            )
        }
        (Some((to_zone, to_index)), Fate::Zone) => {
            if to_index > objects::occurrences(config, kind, name, to_zone).len() {
                return Err(DropRefusal::Stale);
            }
            let placed =
                objects::move_module(&mut next, kind, name, request.from, (to_zone, to_index))
                    .ok_or(DropRefusal::Stale)?;
            if placed == request.from {
                return Err(DropRefusal::Unchanged);
            }
            if to_zone == zone {
                (
                    DropAction::Reordered,
                    Some(placed),
                    format!("{label} moved within the {} zone", zone.label()),
                )
            } else {
                (
                    DropAction::Moved,
                    Some(placed),
                    format!("{label} moved to the {} zone", to_zone.label()),
                )
            }
        }
    };
    *config = next;
    Ok(DropPlan {
        kind,
        surface: request.surface.clone(),
        module_type: request.module_type.clone(),
        action,
        from: request.from,
        placed,
        moved_to,
        sentence,
        cost: Cost::Restart,
    })
}

impl SettingsModel {
    /// Applies a drop to the configuration draft, with the labels of the Modules (`Battery`) and
    /// their rules: an object takes a module that its Modules list, that is not installed and that it
    /// does not hold once already ([`objects::addable_modules`]), and an option only means something
    /// to the kinds of object its registry entry applies to. The draft is untouched on a refusal.
    /// Modules come and go without a restart: the cost is live as long as the whole draft
    /// still applies live.
    pub fn apply_drop(&mut self, request: &DropRequest) -> Result<DropPlan, DropRefusal> {
        let mut config = self.config().draft().clone();
        let mut plan = {
            let schema = self.config_schema();
            let installed = self.modules();
            drop_plan_ruled(
                &mut config,
                request,
                &|module_type| {
                    schema
                        .module_definition(module_type)
                        .map(|module| module.label.clone())
                },
                &|config, kind, name, module_type| {
                    objects::addable_modules(schema, installed, config, kind, name)
                        .iter()
                        .any(|module| module.type_name == module_type)
                },
                &|kind, module_type, option| {
                    schema
                        .module_parameter(module_type, option)
                        .and_then(|param| param.applies_to.as_deref())
                        .is_none_or(|applies_to| {
                            applies_to.split(',').any(|part| part == kind.type_key())
                        })
                },
            )?
        };
        self.config_mut().set_draft(config);
        if self.config_applies_live() {
            plan.cost = Cost::Live;
        }
        Ok(plan)
    }

    /// [`accepts_table`] of the draft: where each module type may be dragged to.
    pub fn module_accepts(&self) -> Vec<(String, Vec<Target>)> {
        accepts_table(self.config().draft(), self.config_schema(), self.modules())
    }

    /// What a refused drop says. A move to an object that does not take the module names both
    /// (`Dock side does not take Battery`, `Dock side already has Applications`); any other refusal
    /// says what [`DropRefusal`] does.
    pub fn drop_refusal_line(&self, request: &DropRequest, refusal: DropRefusal) -> String {
        let (DropRefusal::NotOffered, Some(other)) = (refusal, request.to_surface.as_deref())
        else {
            return refusal.to_string();
        };
        let config = self.config().draft();
        let Some(kind) = [ObjectKind::Dock, ObjectKind::StatusBar]
            .into_iter()
            .find(|kind| objects::find_instance(config, *kind, other).is_some())
        else {
            return refusal.to_string();
        };
        let label = self
            .config_schema()
            .module_definition(&request.module_type)
            .map_or_else(
                || humanize(&request.module_type),
                |module| module.label.clone(),
            );
        let holds = Zone::ALL.into_iter().any(|zone| {
            objects::occurrences(config, kind, other, zone)
                .iter()
                .any(|occurrence| occurrence.module_type == request.module_type)
        });
        let verb = if holds {
            "already has"
        } else {
            "does not take"
        };
        format!("{} {verb} {label}", kind.title(other))
    }
}

// ---------------------------------------------------------------------------------------------
// The place
// ---------------------------------------------------------------------------------------------

/// A click on a zone to put a Module there (Place).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaceRequest {
    /// The Status bar or the Dock that takes the module (its name).
    pub surface: String,
    /// The type of the module, as the configuration names it.
    pub module_type: String,
    /// Where the module is in standby; `None` for a new module.
    pub from: Option<(Zone, usize)>,
    /// The zone and the position it goes to: for a new module, the position it takes; for a module
    /// in standby, the position **before** the move, as [`objects::move_module`] reads it. Past the
    /// end of the zone is stale.
    pub to: (Zone, usize),
}

impl PlaceRequest {
    /// A new module on a zone.
    pub fn new_module(surface: &str, module_type: &str, to: (Zone, usize)) -> Self {
        Self {
            surface: surface.to_owned(),
            module_type: module_type.to_owned(),
            from: None,
            to,
        }
    }

    /// A module in standby on a zone: it moves there and is shown again.
    pub fn from_standby(
        surface: &str,
        module_type: &str,
        from: (Zone, usize),
        to: (Zone, usize),
    ) -> Self {
        Self {
            from: Some(from),
            ..Self::new_module(surface, module_type, to)
        }
    }

    /// A module in standby shown again where it is: it never left its rank.
    pub fn back_on_the_bar(surface: &str, module_type: &str, at: (Zone, usize)) -> Self {
        Self::from_standby(surface, module_type, at, at)
    }
}

/// What a Place did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaceAction {
    /// A new module.
    Added,
    /// A module in standby, now in another zone.
    Moved,
    /// A module in standby, now elsewhere in its zone.
    Reordered,
    /// A module in standby, shown again at its place.
    BackOnTheBar,
}

/// The write of a Place, and the words for it.
#[derive(Clone, Debug, PartialEq)]
pub struct PlacePlan {
    pub kind: ObjectKind,
    pub surface: String,
    pub module_type: String,
    pub action: PlaceAction,
    /// Where the module was in standby; `None` for a new module.
    pub from: Option<(Zone, usize)>,
    /// Where the module is now.
    pub placed: (Zone, usize),
    /// `Battery added to the Center zone`, `Battery moved to the Start zone`, `Battery back on the
    /// bar` (`on the Dock` on a Dock).
    pub sentence: String,
    /// A restart for the bare plan; [`SettingsModel::apply_place`] lowers it to live when the
    /// running shell applies the draft without one.
    pub cost: Cost,
}

impl PlacePlan {
    /// The sentence with its cost, as the toast shows it. `elsewhere` when the object is not the one
    /// selected in Carve, so the sentence says which: `Battery added to the Center zone of Dock main`.
    pub fn line(&self, elsewhere: bool) -> String {
        let mut line = self.sentence.clone();
        if elsewhere {
            line.push_str(&format!(" of {}", self.kind.title(&self.surface)));
        }
        if self.cost == Cost::Restart {
            line.push_str(" · restarts the shell");
        }
        line
    }

    /// The selection after the place: the module where it is now.
    pub fn selection(&self) -> Selection {
        let (zone, index) = self.placed;
        Selection::new(Object::module(
            self.kind,
            self.surface.clone(),
            zone,
            index,
            self.module_type.clone(),
        ))
    }
}

/// [`place_plan_with`] with the module type spelled out as its label, and every module offered.
pub fn place_plan(config: &mut Value, request: &PlaceRequest) -> Result<PlacePlan, DropRefusal> {
    place_plan_with(config, request, &|_| None, &|_, _, _, _| true)
}

/// Writes the place into `config`, the configuration draft, and says what it did. `label_of` gives
/// the label of a module type; `offered(config, kind, name, module_type)` says whether the object
/// takes a **new** module of that type ([`objects::addable_modules`]). On a refusal `config` is
/// untouched.
///
/// - A new module is inserted at the position, the modules after it shift along.
/// - A module in standby moves to the position (like a drop) and is shown again. Put where it is, it
///   is simply back on the bar.
/// - An object that is gone, a module that is not where the request says, a position past the end of
///   the zone: refused.
pub fn place_plan_with(
    config: &mut Value,
    request: &PlaceRequest,
    label_of: &dyn Fn(&str) -> Option<String>,
    offered: &dyn Fn(&Value, ObjectKind, &str, &str) -> bool,
) -> Result<PlacePlan, DropRefusal> {
    let name = request.surface.as_str();
    let kind = [ObjectKind::Dock, ObjectKind::StatusBar]
        .into_iter()
        .find(|kind| objects::find_instance(config, *kind, name).is_some())
        .ok_or(DropRefusal::UnknownObject)?;
    let (to_zone, to_index) = request.to;
    if to_index > objects::occurrences(config, kind, name, to_zone).len() {
        return Err(DropRefusal::Stale);
    }
    let label = label_of(&request.module_type).unwrap_or_else(|| humanize(&request.module_type));
    let mut next = config.clone();
    let (action, placed, sentence) = match request.from {
        None => {
            if !offered(config, kind, name, &request.module_type) {
                return Err(DropRefusal::NotOffered);
            }
            let index = objects::insert_module(
                &mut next,
                kind,
                name,
                to_zone,
                to_index,
                &request.module_type,
            )
            .ok_or(DropRefusal::Stale)?;
            (
                PlaceAction::Added,
                (to_zone, index),
                format!("{label} added to the {} zone", to_zone.label()),
            )
        }
        Some(from) => {
            let here = objects::occurrence_at(config, kind, name, from.0, from.1)
                .filter(|here| here.module_type == request.module_type)
                .ok_or(DropRefusal::Stale)?;
            if !here.standby() {
                return Err(DropRefusal::NotInStandby);
            }
            let placed = objects::move_module(&mut next, kind, name, from, request.to)
                .ok_or(DropRefusal::Stale)?;
            objects::set_module_standby(&mut next, kind, name, placed.0, placed.1, false);
            let sentence = if placed == from {
                (PlaceAction::BackOnTheBar, format!("{label} turned on"))
            } else if placed.0 == from.0 {
                (
                    PlaceAction::Reordered,
                    format!("{label} moved within the {} zone", placed.0.label()),
                )
            } else {
                (
                    PlaceAction::Moved,
                    format!("{label} moved to the {} zone", placed.0.label()),
                )
            };
            (sentence.0, placed, sentence.1)
        }
    };
    *config = next;
    Ok(PlacePlan {
        kind,
        surface: request.surface.clone(),
        module_type: request.module_type.clone(),
        action,
        from: request.from,
        placed,
        sentence,
        cost: Cost::Restart,
    })
}

impl SettingsModel {
    /// Applies a Place to the configuration draft, with the labels of the Modules. The draft is
    /// untouched on a refusal. Like a drop, the cost is live as long as the whole draft still
    /// applies live.
    pub fn apply_place(&mut self, request: &PlaceRequest) -> Result<PlacePlan, DropRefusal> {
        let mut config = self.config().draft().clone();
        let mut plan = {
            let schema = self.config_schema();
            let installed = self.modules();
            place_plan_with(
                &mut config,
                request,
                &|module_type| {
                    schema
                        .module_definition(module_type)
                        .map(|module| module.label.clone())
                },
                &|config, kind, name, module_type| {
                    objects::addable_modules(schema, installed, config, kind, name)
                        .iter()
                        .any(|module| module.type_name == module_type)
                },
            )?
        };
        self.config_mut().set_draft(config);
        if self.config_applies_live() {
            plan.cost = Cost::Live;
        }
        Ok(plan)
    }
}

/// What a module in standby comes back to: `the bar` of a Status bar, `the Dock` of a Dock.
pub fn the_bar_of(kind: ObjectKind) -> &'static str {
    match kind {
        ObjectKind::StatusBar => "the bar",
        ObjectKind::Dock => "the Dock",
    }
}

/// `bat` → « Bat », `active-window` → « Active window »: the fallback for a label.
fn humanize(key: &str) -> String {
    let words = key.replace(['-', '_'], " ");
    let mut chars = words.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}
