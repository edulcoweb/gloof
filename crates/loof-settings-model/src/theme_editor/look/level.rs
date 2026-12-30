//! The level a page writes: which key of the Theme a line stands for,
//! and which levels the page offers.
//!
//! ```text
//! Applies to
//! [ All popups ][ Flyout ][ Overlay ][ Panel ]        a popup: the parent, then each popup
//! ```
//!
//! A page edits the level that carries the name of what was designated, all its likes included
//! ([`Reach::Parent`]); a narrower popup is written by the user's choice ([`Reach::Narrow`]). The funnel
//! lists the lines **of the level**: [`level_key`] gives the key a line of the parent stands for at the
//! level, so the row, `All` and Why never know there is one.
//!
//! | Family      | Parent                                  | Narrow `k`                              |
//! | ----------- | --------------------------------------- | --------------------------------------- |
//! | the popups  | `surfaces.common.<rest>`                | `surfaces.<k>.<rest>`                   |
//! | variations  | the root `modules.<type>.<rest>`        | `<k>.modules.<type>.<rest>` (`dock`, `bar`) |
//!
//! A module has no levels to choose any more: `Every Applications` writes the root, in the
//! Theme. The page of a module placed in an object writes the variation of that object
//! (`dock.modules.applications.icons.tint`), which is the key the Dock reads ([`level_of`]): in the
//! Theme at `All docks`, in the layer of the object at `This dock only`.
//!
//! A key with no counterpart at the other level (`surfaces.flyout.geometry.max-width`, a setting
//! that exists on one popup only) is its own level: it stays where it is, whatever the page says.
//!
//! # What an object can read
//!
//! A layer accepts any key of the Theme, but a key the object does not consume has no effect on it
//! ([`feeds`]): the page of a module placed in an object does not list what that object never reads
//! ([`read_by`]).
//!
//! # Performance
//!
//! [`level_key`] is two registry lookups. [`reach_levels`] reads the subtree the funnel already holds
//! and does one lookup per key; the funnel builds it once per `(draft, selection)`. [`feeds`] is one
//! walk over the parameters (about 1,500), made a few times per funnel of a module placed in an object, and never elsewhere.

use super::row::row_label;
use super::source::{LookInput, provenance};
use std::collections::HashSet;

use crate::carve::{Object, Reach, Selection, module_noun};
use crate::nav::ObjectKind;
use crate::registry::{Param, Registry};
use crate::theme_editor::derive::structural_source;
use crate::theme_editor::hierarchy::label_of;

/// The popups a narrower level can name, in the order of the segment.
const POPUP_KINDS: [&str; 3] = ["flyout", "overlay", "panel"];
/// The objects a variation exists in.
const OBJECTS: [&str; 2] = ["dock", "bar"];
/// The node of what every popup shares.
const COMMON: &str = "surfaces.common";

/// A level a page offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReachLevel {
    pub reach: Reach,
    /// The words of the segment: `All popups`, `Flyout`.
    pub label: String,
    /// The level named inside a sentence: `Flyout`, `Docks`, `Status bars`. The parent's is its label.
    pub name: String,
}

/// The popup `id` belongs to and the rest of its key: `surfaces.flyout.frame.radius` →
/// (`flyout`, `frame.radius`). `None` for any other key, and for what the popups share only as a
/// derived value (`composed`).
fn popup_split(id: &str) -> Option<(&str, &str)> {
    let (kind, rest) = id.strip_prefix("surfaces.")?.split_once('.')?;
    let known = kind == "common" || POPUP_KINDS.contains(&kind);
    (known && !rest.starts_with("composed")).then_some((kind, rest))
}

/// `Flyout`: the label of a popup node, the kind capitalized when the registry has no such node.
fn popup_label(registry: &Registry, kind: &str) -> String {
    registry.node(&format!("surfaces.{kind}")).map_or_else(
        || {
            let mut chars = kind.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(chars).collect()
            })
        },
        |node| node.label.clone(),
    )
}

/// The root of a variation and the objects it exists in: `dock.modules.separator.width` →
/// `modules.separator.width`. A root with one object only is edited directly, so it has no level.
fn variation_root<'a>(registry: &'a Registry, id: &'a str) -> Option<&'a str> {
    let param = registry.param(id)?;
    let root = param.generated_from.as_deref().unwrap_or(&param.id);
    let root_param = registry.param(root)?;
    (root_param.objects.len() >= 2).then_some(root_param.id.as_str())
}

/// The key a line of the page stands for at the level `reach`, given the key `id` the registry lists
/// for the node: the parent's key at the parent, the narrower one at a narrower level. A key with
/// no counterpart there is its own level and comes back unchanged.
pub fn level_key(registry: &Registry, reach: &Reach, id: &str) -> String {
    if let Some((kind, rest)) = popup_split(id) {
        let target = match reach {
            Reach::Parent => "common",
            Reach::Narrow(narrow) => narrow.as_str(),
        };
        if kind == target {
            return id.to_owned();
        }
        // The counterpart at the target, only if the parent exists too: a key of one popup stays.
        let common = format!("{COMMON}.{rest}");
        let own = format!("surfaces.{target}.{rest}");
        if registry.param(&common).is_some() && registry.param(&own).is_some() {
            return own;
        }
        return id.to_owned();
    }
    let Some(root) = variation_root(registry, id) else {
        return id.to_owned();
    };
    match reach {
        Reach::Parent => root.to_owned(),
        Reach::Narrow(object) => {
            let variation = format!("{object}.{root}");
            if registry.param(&variation).is_some() {
                variation
            } else {
                id.to_owned()
            }
        }
    }
}

/// A key the page can write at a narrower level than the parent's.
fn has_narrower(registry: &Registry, id: &str) -> bool {
    if let Some((_, rest)) = popup_split(id) {
        return registry.param(&format!("{COMMON}.{rest}")).is_some()
            && POPUP_KINDS
                .iter()
                .any(|kind| registry.param(&format!("surfaces.{kind}.{rest}")).is_some());
    }
    variation_root(registry, id).is_some()
}

/// The words of the parent level: `All popups`, `Every Separator`, `All modules`. `None` where the
/// page has no such level (an instance, the root).
fn parent_words(registry: &Registry, selection: &Selection) -> Option<String> {
    match selection.object() {
        Object::Popups => Some(label_of(registry, COMMON)),
        Object::AllModules => Some("All modules".to_owned()),
        Object::Module { module_type, .. } | Object::ModuleType { module_type } => {
            let segment = crate::carve::registry_module_segment(module_type);
            Some(format!(
                "Every {}",
                module_noun(&label_of(registry, &format!("modules.{segment}")))
            ))
        }
        _ => None,
    }
}

/// The level the page writes, or `None` for a page outside the families that have levels (an
/// instance, a type, the root): its keys are its own and are never remapped, since a gesture must not
/// write an object nobody named.
///
/// A module placed in an object writes the variation of that object: the key
/// the Dock or the Status bar reads, in the Theme at the scope `All docks` / `All bars`, in the layer
/// of the object at `This dock only`. The page of a module type (`Every Applications`) writes its
/// root, the module's defaults. `layer_kind` is no longer what decides: the object is the module's.
pub fn level_of(selection: &Selection, _layer_kind: Option<ObjectKind>) -> Option<Reach> {
    match selection.object() {
        Object::Popups => Some(selection.reach().clone()),
        Object::AllModules | Object::ModuleType { .. } => Some(Reach::Parent),
        Object::Module { kind, .. } => Some(Reach::narrow(kind.theme_node())),
        _ => None,
    }
}

/// The levels a page offers, the parent first. Only the popups have some: `All popups · Flyout ·
/// Overlay · Panel`. Empty when nothing narrower exists in `subtree` (the settings of the node the
/// page lists): the page then says it instead of offering a choice.
pub fn reach_levels(
    registry: &Registry,
    selection: &Selection,
    subtree: &[&Param],
) -> Vec<ReachLevel> {
    if !matches!(selection.object(), Object::Popups) {
        return Vec::new();
    }
    let Some(parent) = parent_words(registry, selection) else {
        return Vec::new();
    };
    if !subtree
        .iter()
        .any(|param| has_narrower(registry, &param.id))
    {
        return Vec::new();
    }
    let mut levels = vec![ReachLevel {
        reach: Reach::Parent,
        name: parent.clone(),
        label: parent,
    }];
    for kind in POPUP_KINDS {
        let label = popup_label(registry, kind);
        if registry.node(&format!("surfaces.{kind}")).is_some() {
            levels.push(ReachLevel {
                reach: Reach::narrow(kind),
                name: label.clone(),
                label,
            });
        }
    }
    levels
}

/// The parameters whose value reaches an object of the type `kind` (`dock`, `bar`): the ones its
/// slice reads (`consumers`) and everything their defaults refer to, followed through. A key outside it
/// has no effect on that object, even in its layer.
pub fn feeds(registry: &Registry, kind: ObjectKind) -> HashSet<String> {
    let slice = kind.theme_node();
    let mut reached: HashSet<String> = HashSet::new();
    let mut queue: Vec<&Param> = registry
        .params()
        .iter()
        .filter(|param| param.consumers.iter().any(|consumer| consumer == slice))
        .collect();
    while let Some(param) = queue.pop() {
        if !reached.insert(param.id.clone()) {
            continue;
        }
        for target in super::reach::references_in(&param.default) {
            if let Some(next) = registry.param(target)
                && !reached.contains(&next.id)
            {
                queue.push(next);
            }
        }
    }
    reached
}

/// Whether an object of the type `kind`, whose slice is fed by `feeding` ([`feeds`]), draws anything
/// from `param`, by its key or by the variation of the object. A setting whose readers the registry
/// does not declare counts as read: nothing says that it is not. A popup is no object: what only a
/// popup reads is told apart by [`popup_only`].
pub fn read_by(
    registry: &Registry,
    feeding: &HashSet<String>,
    kind: ObjectKind,
    param: &Param,
) -> bool {
    // What another type of object keeps (`bar.modules.applications`) is that object's, whatever its
    // root feeds.
    let root = param.id.split('.').next().unwrap_or_default();
    let of_another = [ObjectKind::Dock, ObjectKind::StatusBar]
        .iter()
        .any(|other| *other != kind && other.theme_node() == root);
    if of_another {
        return false;
    }
    if param.consumers.is_empty() {
        return true;
    }
    let object = Reach::narrow(kind.theme_node());
    feeding.contains(&param.id) || feeding.contains(&level_key(registry, &object, &param.id))
}

/// Only the popups read `param` (the Flyout of a module): it has one value for the whole desktop,
/// which the layer of an object never reaches.
pub fn popup_only(param: &Param) -> bool {
    !param.consumers.is_empty() && param.consumers.iter().all(|consumer| consumer == "popup")
}

/// The narrower keys of `subtree` that the document writes at the level `reach`: what that level
/// keeps for itself.
pub fn owned_at(
    registry: &Registry,
    reach: &Reach,
    subtree: &[&Param],
    written: &dyn Fn(&str) -> bool,
) -> Vec<String> {
    let mut owned: Vec<String> = Vec::new();
    for param in subtree {
        let key = level_key(registry, reach, &param.id);
        let parent = level_key(registry, &Reach::Parent, &param.id);
        if key != parent && written(&key) && !owned.contains(&key) {
            owned.push(key);
        }
    }
    owned
}

/// The level a key belongs to when it is a narrower one, and the parent it leaves: `Flyout` and
/// `All popups`, `Docks` and `Every Separator`. `None` for a key of the parent, or of no family.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NarrowOf {
    /// How a sentence names the level: `Flyout`, `Docks`, `Status bars`.
    pub name: String,
    /// The words of its parent: `All popups`, `Every Separator`, `All modules`.
    pub parent: String,
}

/// The parent key of the popup level `id` when the level carries a default of its own that does not
/// follow it (the Overlay's `0px` radius): the level is its own from the start, even with nothing
/// written there, and the parent's `Make Overlay use this value` writes the link. `None` for a
/// level that follows its parent by its default, for the parent and off the Popups.
pub fn builtin_own_parent(registry: &Registry, id: &str) -> Option<String> {
    let (kind, rest) = popup_split(id)?;
    if kind == "common" {
        return None;
    }
    let parent = format!("{COMMON}.{rest}");
    registry.param(&parent)?;
    registry.param(id)?;
    (structural_source(registry, id) != Some(parent.as_str())).then_some(parent)
}

/// The level `id` is written as a link to its parent (`{surfaces.common.frame.radius}`): it follows
/// it, by a key. For a level whose default is its own (the Overlay's radius), that key is the only
/// way to follow, and it is a stable state: nothing is own, kept or offered.
pub fn links_to_parent(input: &LookInput<'_>, id: &str) -> bool {
    if input.in_layer() {
        return false;
    }
    let Some((kind, rest)) = popup_split(id) else {
        return false;
    };
    if kind == "common" {
        return false;
    }
    let parent = format!("{COMMON}.{rest}");
    input
        .values()
        .get(id)
        .and_then(|raw| crate::registry::pure_alias(raw.trim()))
        .is_some_and(|target| target == parent)
}

/// What the key `id` is a narrower level of, if it is one (Why).
pub fn narrow_of(registry: &Registry, id: &str) -> Option<NarrowOf> {
    if let Some((kind, rest)) = popup_split(id) {
        let has_parent = registry.param(&format!("{COMMON}.{rest}")).is_some();
        return (kind != "common" && has_parent).then(|| NarrowOf {
            name: popup_label(registry, kind),
            parent: label_of(registry, COMMON),
        });
    }
    let param = registry.param(id)?;
    let root = param
        .generated_from
        .as_deref()
        .filter(|from| from.starts_with("modules."))?;
    let object = param.object.as_deref()?;
    let segment = root.split('.').nth(1)?;
    let parent = if segment == "common" {
        "All modules".to_owned()
    } else {
        format!(
            "Every {}",
            module_noun(&label_of(registry, &format!("modules.{segment}")))
        )
    };
    let name = if object == "dock" { "Docks" } else { "Bars" };
    Some(NarrowOf {
        name: name.to_owned(),
        parent,
    })
}

/// A level under the parent that keeps a value of its own for a line of the parent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Keeper {
    /// `Flyout`, `Docks`: how the line names it.
    pub label: String,
    pub reach: Reach,
    /// The level is a Dock or a Status bar keeping its own value of a module setting,
    /// not a popup: the line says `Docks keep their own value`.
    pub object: bool,
    /// The key it holds, when written (`dock.modules.tray.size`): `Follow` removes it, in one step.
    pub object_key: Option<String>,
    /// The value is written in the document: there is a value to open and to follow again. A literal
    /// of the registry (the Overlay's `0px`) is not, and has nothing to restore.
    pub written: bool,
}

/// The levels under the parent that keep their own value for the line `id` of the parent: written
/// ones, and ones whose registry default no longer follows it. Empty for any other line.
pub fn keepers(input: &LookInput<'_>, id: &str) -> Vec<Keeper> {
    let registry = input.registry();
    // In layer mode the page is already as narrow as it gets: nothing is kept below it.
    if input.in_layer() {
        return Vec::new();
    }
    let mut found = Vec::new();
    let mut check = |label: &str, key: String, reach: Reach, object: bool| {
        if registry.param(&key).is_none() {
            return;
        }
        // A level written as a link to its parent follows it: nothing is kept there.
        if links_to_parent(input, &key) {
            return;
        }
        let written = provenance(input, &key).written;
        if written || structural_source(registry, &key) != Some(id) {
            found.push(Keeper {
                label: label.to_owned(),
                object,
                object_key: (object && written).then(|| key.clone()),
                reach,
                written,
            });
        }
    };
    if let Some(rest) = id.strip_prefix(&format!("{COMMON}.")) {
        for kind in POPUP_KINDS {
            let label = popup_label(registry, kind);
            check(
                &label,
                format!("surfaces.{kind}.{rest}"),
                Reach::narrow(kind),
                false,
            );
        }
    } else if variation_root(registry, id) == Some(id) {
        for object in OBJECTS {
            let label = if object == "dock" { "Docks" } else { "Bars" };
            check(label, format!("{object}.{id}"), Reach::narrow(object), true);
        }
    }
    found
}

/// The names of some keys in a sentence: `Glass highlight`, `Glass highlight and Radius`, and `settings`
/// beyond three.
pub fn names_of(registry: &Registry, keys: &[String]) -> String {
    if keys.len() > 3 {
        return "settings".to_owned();
    }
    keys.iter()
        .map(|key| row_label(registry, key))
        .collect::<Vec<_>>()
        .join(" and ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::carve::Object;
    use crate::nav::ObjectKind;
    use crate::objects::Zone;

    fn registry() -> Registry {
        let number = |id: &str, default: &str| serde_json::json!({ "id": id, "label": "Glass highlight", "kind": "number", "default": default, "document": "theme", "level": "simple" });
        let root = |id: &str| serde_json::json!({ "id": id, "label": "Width", "kind": "length", "default": "1px", "document": "theme", "level": "simple", "objects": ["bar", "dock"] });
        let variation = |object: &str, id: &str| serde_json::json!({ "id": format!("{object}.{id}"), "label": "Width", "kind": "length", "default": format!("{{{id}}}"), "document": "theme", "level": "simple", "generated_from": id, "object": object });
        Registry::from_value(&serde_json::json!({
            "facets": [], "roots": [], "macros": [],
            "nodes": [
                { "id": "surfaces.common", "label": "All popups", "facet": "frame" },
                { "id": "surfaces.flyout", "label": "Flyout", "facet": "frame" },
                { "id": "surfaces.overlay", "label": "Overlay", "facet": "frame" },
                { "id": "surfaces.panel", "label": "Panel", "facet": "frame" },
                { "id": "modules.separator", "label": "Separator", "facet": "modules" },
                { "id": "modules.bat", "label": "Battery", "facet": "modules" }
            ],
            "params": [
                number("surfaces.common.background.grain.opacity", "1"),
                number("surfaces.flyout.background.grain.opacity", "{surfaces.common.background.grain.opacity}"),
                number("surfaces.overlay.background.grain.opacity", "{surfaces.common.background.grain.opacity}"),
                number("surfaces.panel.background.grain.opacity", "{surfaces.common.background.grain.opacity}"),
                number("surfaces.flyout.geometry.max-width", "420"),
                root("modules.separator.width"),
                variation("dock", "modules.separator.width"),
                variation("bar", "modules.separator.width"),
                number("modules.bat.chip.radius", "6"),
                serde_json::json!({ "id": "modules.cpu.width", "label": "Width", "kind": "length", "default": "1px", "document": "theme", "level": "simple", "objects": ["bar"] })
            ]
        }))
        .unwrap()
    }

    #[test]
    fn the_parent_of_a_popup_is_all_popups_and_a_narrow_level_is_one_popup() {
        let registry = registry();
        let key = |reach: &Reach, id: &str| level_key(&registry, reach, id);
        let id = "surfaces.flyout.background.grain.opacity";
        assert_eq!(
            key(&Reach::Parent, id),
            "surfaces.common.background.grain.opacity"
        );
        assert_eq!(key(&Reach::narrow("flyout"), id), id);
        assert_eq!(
            key(&Reach::narrow("overlay"), id),
            "surfaces.overlay.background.grain.opacity"
        );
        assert_eq!(
            key(
                &Reach::narrow("panel"),
                "surfaces.common.background.grain.opacity"
            ),
            "surfaces.panel.background.grain.opacity"
        );
    }

    #[test]
    fn a_setting_of_one_popup_is_its_own_level() {
        let registry = registry();
        let id = "surfaces.flyout.geometry.max-width";
        for reach in [Reach::Parent, Reach::narrow("overlay")] {
            assert_eq!(level_key(&registry, &reach, id), id, "{reach:?}");
        }
    }

    #[test]
    fn a_variation_is_a_level_of_its_root() {
        let registry = registry();
        let root = "modules.separator.width";
        let docks = "dock.modules.separator.width";
        assert_eq!(level_key(&registry, &Reach::Parent, docks), root);
        assert_eq!(level_key(&registry, &Reach::Parent, root), root);
        assert_eq!(level_key(&registry, &Reach::narrow("dock"), root), docks);
        assert_eq!(
            level_key(&registry, &Reach::narrow("bar"), root),
            "bar.modules.separator.width"
        );
        // A type with no variation has one level.
        assert_eq!(
            level_key(&registry, &Reach::narrow("dock"), "modules.bat.chip.radius"),
            "modules.bat.chip.radius"
        );
    }

    #[test]
    fn a_setting_offers_a_level_per_object_only_where_it_exists_in_two_objects() {
        let registry = registry();
        let single = "modules.cpu.width";
        assert_eq!(registry.param(single).unwrap().objects, ["bar"]);
        // One object: the root is edited directly, there is no variation to write.
        assert_eq!(level_key(&registry, &Reach::narrow("bar"), single), single);
        assert!(!has_narrower(&registry, single));
        assert!(has_narrower(&registry, "modules.separator.width"));
        // The variations themselves belong to their root's levels.
        assert!(has_narrower(&registry, "dock.modules.separator.width"));
        let cpu = Selection::new(Object::module_type("cpu"));
        let params: Vec<&Param> = registry.param(single).into_iter().collect();
        assert!(reach_levels(&registry, &cpu, &params).is_empty());
    }

    #[test]
    fn the_levels_of_a_page_are_the_parent_then_each_narrower_one() {
        let registry = registry();
        let params = |ids: &[&str]| -> Vec<&Param> {
            ids.iter().filter_map(|id| registry.param(id)).collect()
        };
        let words = |selection: &Selection, subtree: &[&Param]| -> Vec<String> {
            reach_levels(&registry, selection, subtree)
                .into_iter()
                .map(|level| level.label)
                .collect()
        };
        let popups = Selection::new(Object::Popups);
        assert_eq!(
            words(
                &popups,
                &params(&["surfaces.flyout.background.grain.opacity"])
            ),
            ["All popups", "Flyout", "Overlay", "Panel"]
        );
        // Geometry is set on each popup: nothing to choose.
        assert!(words(&popups, &params(&["surfaces.flyout.geometry.max-width"])).is_empty());
        let separator = Selection::new(Object::module(
            ObjectKind::Dock,
            "main",
            Zone::End,
            0,
            "separator",
        ));
        // A module has no levels to choose: `Every Separator` writes the Theme, and what differs on an
        // object is a layer.
        assert!(words(&separator, &params(&["modules.separator.width"])).is_empty());
        assert!(
            words(
                &Selection::new(Object::AllModules),
                &params(&["modules.separator.width"])
            )
            .is_empty()
        );
        let battery = Selection::new(Object::module_type("bat"));
        assert!(words(&battery, &params(&["modules.bat.chip.radius"])).is_empty());
        let instance = Selection::new(Object::instance(ObjectKind::Dock, "main"));
        assert!(
            words(
                &instance,
                &params(&["surfaces.common.background.grain.opacity"])
            )
            .is_empty()
        );
    }

    #[test]
    fn a_placed_module_writes_the_variation_of_its_object_and_a_module_type_its_root() {
        let separator = Selection::new(Object::module(
            ObjectKind::StatusBar,
            "top",
            Zone::End,
            0,
            "separator",
        ));
        for layer in [None, Some(ObjectKind::StatusBar)] {
            assert_eq!(
                level_of(&separator, layer),
                Some(Reach::narrow("bar")),
                "the key the Status bar reads, in the Theme or in its layer"
            );
        }
        assert_eq!(
            level_of(&Selection::new(Object::module_type("separator")), None),
            Some(Reach::Parent)
        );
        // An instance and a type write their own keys, whatever the page.
        assert_eq!(
            level_of(
                &Selection::new(Object::instance(ObjectKind::Dock, "main")),
                None
            ),
            None
        );
        let mut flyout = Selection::new(Object::Popups);
        flyout.descend_part("surfaces.flyout.background");
        assert_eq!(level_of(&flyout, None), Some(Reach::Parent));
    }
}
