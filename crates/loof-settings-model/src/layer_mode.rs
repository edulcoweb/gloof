//! The mode belongs to the object: where a page of Carve writes, and what it says
//! of it.
//!
//! A page of an instance, of a module placed in it, or of one of their parts, writes the **layer of
//! that object** when the page writes for this object only (`This dock only`, the one scope of the
//! page, [`crate::carve::Selection::scope`]) and the object has a layer. The scope follows
//! the object to its modules and its parts and back up, so the mode does too.
//!
//! | The page                                             | It writes                          |
//! | ---------------------------------------------------- | ---------------------------------- |
//! | `This dock only`, the object has an appearance of its own (a layer aimed at it alone, not shipped) | that layer ([`SettingsModel::own_layer`]) |
//! | `This dock only`, the object has none                | the first write starts it ([`SettingsModel::needs_own_layer`]); a layer of the Library is never written |
//! | `All docks` (the default, and the only scope with a single Dock) | the Theme; a layer the object has is kept |
//! | `All Docks`, `Every Applications`, `Shared by all modules`, the popups | the Theme, always |
//!
//! A layer started here exists in the draft only ([`crate::layer_drafts`]): named after the object,
//! active, last in the order. It is nothing until it holds a setting. Its place in the order, its
//! switch and its targets are the composition's, like any other layer's: one list, one order.

use std::collections::BTreeMap;

use crate::carve::{Face, Object, Selection};
use crate::engine::Values;
use crate::layer_drafts::NO_VALUES;
use crate::nav::ObjectKind;
use crate::options::Scope;
use crate::state::SettingsModel;

/// An object that can have a layer of its own: an instance of the configuration.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Host {
    pub kind: ObjectKind,
    pub instance: String,
}

impl Host {
    pub fn new(kind: ObjectKind, instance: impl Into<String>) -> Self {
        Self {
            kind,
            instance: instance.into(),
        }
    }

    /// The type as a target of a layer: `type:dock`.
    pub fn type_target(&self) -> String {
        type_target(self.kind)
    }

    /// `All docks`, `All bars`: what the generic of this object is called.
    pub fn parent_words(&self) -> String {
        self.kind.all_words()
    }

    /// The layer reaches this object: it names the instance, or its type.
    fn reached_by(&self, targets: &[String]) -> bool {
        targets
            .iter()
            .any(|target| *target == self.instance || *target == self.type_target())
    }
}

/// The type `kind` as a target of a layer.
pub fn type_target(kind: ObjectKind) -> String {
    format!("type:{}", kind.type_key())
}

/// A target in words: `type:dock` is `All docks`, an instance is its name.
pub fn target_words(target: &str) -> String {
    match target
        .strip_prefix("type:")
        .and_then(ObjectKind::of_type_key)
    {
        Some(kind) => kind.all_words(),
        None => target.to_owned(),
    }
}

/// Targets in words, the types first: `All Docks, dock-main`.
pub fn targets_words(targets: &[String]) -> String {
    let (mut types, instances): (Vec<&String>, Vec<&String>) = targets
        .iter()
        .partition(|target| target.starts_with("type:"));
    // The Docks before the Status bars, as the sheet lists them.
    types.sort_by_key(|target| **target != type_target(ObjectKind::Dock));
    types
        .into_iter()
        .chain(instances)
        .map(|target| target_words(target))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The object a selection stands in: an instance, or a module placed in one.
pub fn host_of(selection: &Selection) -> Option<Host> {
    match selection.object() {
        Object::Instance { kind, name } => Some(Host::new(*kind, name.clone())),
        Object::Module { kind, instance, .. } => Some(Host::new(*kind, instance.clone())),
        _ => None,
    }
}

/// The layer a page writes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayerMode {
    pub id: String,
    pub host: Host,
}

/// A layer as the page speaks of it: its name, what it reaches and how much it holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayerCard {
    pub id: String,
    pub name: String,
    /// What it applies to, in words: `dock-right`, `All Docks, dock-main`. Empty: nowhere yet.
    pub targets: String,
    /// How many settings it holds.
    pub settings: usize,
    /// It ships with gloof: it cannot be renamed, but it can be removed, and
    /// `Bring them back` reinstalls it.
    pub shipped: bool,
}

impl LayerCard {
    /// The line a layer of the Library carries in the question of `This dock only`: `Theme layer ·
    /// 3 settings, on All docks` (a layer of the Library is a `Theme layer` when the word
    /// stands alone).
    pub fn meta(&self) -> String {
        let count = plural(self.settings, "setting");
        if self.targets.is_empty() {
            format!("Theme layer \u{b7} {count}, on nothing yet")
        } else {
            format!("Theme layer \u{b7} {count}, on {}", self.targets)
        }
    }
}

/// A shortcut of the `APPLIES TO` part of a layer sheet: `All Docks`, `All Status bars`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetShortcut {
    pub kind: ObjectKind,
    pub label: String,
    /// The layer names the type: the shortcut shows as chosen.
    pub chosen: bool,
}

/// An instance of the `APPLIES TO` part of a layer sheet, with its box.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetInstance {
    pub kind: ObjectKind,
    pub name: String,
    /// The layer reaches it: `Everywhere`, its type, or its name.
    pub checked: bool,
}

/// What the `APPLIES TO` part of a layer sheet shows: the `Everywhere` shortcut, the type shortcuts of
/// the kinds that have an instance, then the instances alone, the Docks first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayerTargetChoices {
    /// The `Everywhere` shortcut is chosen: the layer is on and has no target.
    pub everywhere: bool,
    pub shortcuts: Vec<TargetShortcut>,
    pub instances: Vec<TargetInstance>,
}

/// `1 setting`, `3 settings`.
pub fn plural(count: usize, word: &str) -> String {
    format!("{count} {word}{}", if count == 1 { "" } else { "s" })
}

/// What the page of an object says of its layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ObjectLayer {
    /// The page writes the layer: the band `Layer dock-right`.
    Writing {
        layer: LayerCard,
        /// The Theme under it, whose values the rest keeps following: `Daylight`.
        theme: String,
        /// `All Docks`: what `Back to All Docks` edits.
        parent: String,
    },
    /// The object has a layer and the page edits the generic.
    Keeps {
        layer: LayerCard,
        instance: String,
        parent: String,
    },
    /// The object has no appearance of its own: its first value written for it alone starts one.
    Free { instance: String, parent: String },
}

/// Why the layer could not be renamed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayerNameError {
    Empty,
    TooLong,
    Taken,
    Shipped,
}

impl LayerNameError {
    pub fn words(&self) -> &'static str {
        match self {
            Self::Empty => "A layer needs a name.",
            Self::TooLong => "A layer name has 80 characters at most.",
            Self::Taken => "Another layer already has this name.",
            Self::Shipped => "A layer that ships with gloof keeps its name.",
        }
    }
}

impl SettingsModel {
    // -- The layers ---------------------------------------------------------------------------

    /// The values of the layer `id` as the pages edit them: the draft, else the library's document.
    pub fn layer_values(&self, id: &str) -> &Values {
        self.layers()
            .values(id)
            .or_else(|| {
                self.library()
                    .and_then(|library| library.theme(id))
                    .map(|entry| &entry.values)
            })
            .unwrap_or(&NO_VALUES)
    }

    /// What the library has for `id`: the saved values.
    pub fn layer_saved_values(&self, id: &str) -> &Values {
        match self.layers().baseline(id) {
            Some(values) => values,
            None => self
                .library()
                .and_then(|library| library.theme(id))
                .map(|entry| &entry.values)
                .unwrap_or(&NO_VALUES),
        }
    }

    /// The name of the layer as the pages show it.
    pub fn layer_name(&self, id: &str) -> String {
        self.layers()
            .name(id)
            .map(str::to_owned)
            .or_else(|| {
                self.library()
                    .and_then(|library| library.theme(id))
                    .map(|entry| entry.name.clone())
            })
            .unwrap_or_else(|| id.to_owned())
    }

    /// The name the library has for the layer: what the recap says it was before a rename.
    pub(crate) fn layer_saved_name(&self, id: &str) -> String {
        self.layers()
            .baseline_name(id)
            .map(str::to_owned)
            .or_else(|| {
                self.library()
                    .and_then(|library| library.theme(id))
                    .map(|entry| entry.name.clone())
            })
            .unwrap_or_else(|| id.to_owned())
    }

    /// The layer ships with gloof (provenance `bundled`).
    pub fn layer_is_shipped(&self, id: &str) -> bool {
        self.library()
            .and_then(|library| library.theme(id))
            .and_then(|entry| entry.provenance.as_ref())
            .is_some_and(|provenance| provenance.source == "bundled")
    }

    /// The layer exists in the library or in the draft, and does not go away at the next Save.
    pub fn layer_exists(&self, id: &str) -> bool {
        if self.layers().is_removed(id) {
            return false;
        }
        self.layers().is_started(id)
            || self
                .library()
                .and_then(|library| library.theme(id))
                .is_some_and(|entry| entry.is_layer())
    }

    /// How many settings the layer holds.
    pub fn layer_setting_count(&self, id: &str) -> usize {
        self.layer_values(id).len()
    }

    /// Edits the values of the layer `id`: the closure edits a copy of what the page reads, and the
    /// result is the draft. The first write opens the draft from the library.
    pub fn edit_layer_values(&mut self, id: &str, edit: impl FnOnce(&mut Values)) {
        self.open_layer(id);
        let mut next = self.layer_values(id).clone();
        edit(&mut next);
        self.layers_mut().set_values(id, next);
        self.settle_ghost(id);
    }

    /// A started layer is a ghost of the composition while it holds no setting: nothing to save, and
    /// no trace in the layers and targets a Save sends.
    pub(crate) fn settle_ghost(&mut self, id: &str) {
        if self.layers().is_started(id) {
            let empty = self.layers().values(id).is_none_or(Values::is_empty);
            self.composition_mut().set_ghost(id, empty);
        }
    }

    /// Makes sure the layer has a draft: from the library, when it is there.
    pub(crate) fn open_layer(&mut self, id: &str) {
        if self.layers().values(id).is_some() {
            return;
        }
        let opened = self
            .library()
            .and_then(|library| library.theme(id))
            .map(|entry| {
                (
                    entry.name.clone(),
                    entry.revision.clone(),
                    entry.values.clone(),
                )
            });
        if let Some((name, revision, values)) = opened {
            self.layers_mut()
                .open(id, &name, revision.as_deref(), &values);
        }
    }

    /// The active layers in order: the one order of the layers, the composition's. A layer started in
    /// this draft is in it, at the place it has, from the moment it is started.
    pub fn active_layers(&self) -> Vec<String> {
        self.composition()
            .layer_slots()
            .iter()
            .filter(|slot| slot.enabled && !self.layers().is_removed(&slot.id))
            .map(|slot| slot.id.clone())
            .collect()
    }

    /// Where the layer applies in the draft: the instances and types it names. `None`: everywhere.
    pub fn layer_targets(&self, id: &str) -> Option<Vec<String>> {
        self.composition().targets_of(id).map(<[String]>::to_vec)
    }

    /// The table of targets of the draft, started layers included: what the pages read to know which
    /// layers reach which object.
    pub fn layer_targets_table(&self) -> BTreeMap<String, Vec<String>> {
        let mut table = self.composition().draft().targets.clone();
        for slot in self.composition().layer_slots() {
            if self.composition().is_ghost(&slot.id)
                && let Some(targets) = self.layer_targets(&slot.id)
            {
                table.insert(slot.id.clone(), targets);
            }
        }
        table
    }

    /// The layers that name the object or its type, in the order of the layers: the last of them is
    /// the one its pages write.
    pub fn layers_reaching(&self, host: &Host) -> Vec<String> {
        self.active_layers()
            .into_iter()
            .filter(|id| {
                self.layer_targets(id)
                    .is_some_and(|targets| host.reached_by(&targets))
            })
            .collect()
    }

    /// The layer of the object: the last of the order that names it or its type.
    pub fn object_layer(&self, host: &Host) -> Option<String> {
        self.layers_reaching(host).pop()
    }

    /// The object's own appearance: the last active layer that applies to it alone and that gloof
    /// does not ship. A layer of the Library (one gloof ships, or one that applies to more than
    /// this object) is never what a page of the object writes: wearing one is `All settings ›
    /// Layers`' and the Library's business (owner's review of the redesign).
    pub fn own_layer(&self, host: &Host) -> Option<String> {
        self.active_layers().into_iter().rev().find(|id| {
            !self.layer_is_shipped(id)
                && self
                    .layer_targets(id)
                    .is_some_and(|targets| targets.len() == 1 && targets[0] == host.instance)
        })
    }

    /// The layers whose targets differ from the saved ones, as lines for the recap: `Frosted: dock-right
    /// → Everywhere`, or `→ Nowhere` for one that lost its last target and went off. A layer that goes
    /// away says so elsewhere.
    pub(crate) fn layer_target_lines(&self) -> Vec<crate::change_lines::ChangeLine> {
        let composition = self.composition();
        let (was, is) = (composition.active(), composition.draft());
        let words = |side: &crate::drafts::Composition, id: &String| {
            side.targets.get(id).map_or_else(
                || {
                    if side.layers.contains(id) {
                        "Everywhere".to_owned()
                    } else {
                        "Nowhere".to_owned()
                    }
                },
                |list| targets_words(list),
            )
        };
        let ids: std::collections::BTreeSet<&String> =
            was.targets.keys().chain(is.targets.keys()).collect();
        ids.into_iter()
            .filter(|id| was.targets.get(*id) != is.targets.get(*id) && self.layer_exists(id))
            .map(|id| crate::change_lines::ChangeLine {
                label: self.layer_name(id),
                before: words(was, id),
                after: words(is, id),
            })
            .collect()
    }

    /// The card of a layer.
    pub fn layer_card(&self, id: &str) -> LayerCard {
        LayerCard {
            id: id.to_owned(),
            name: self.layer_name(id),
            targets: self
                .layer_targets(id)
                .map(|targets| targets_words(&targets))
                .unwrap_or_default(),
            settings: self.layer_setting_count(id),
            shipped: self.layer_is_shipped(id),
        }
    }

    // -- The mode -----------------------------------------------------------------------------

    /// The layer a page of `selection` writes, if it writes one: the object has an appearance of its
    /// own ([`Self::own_layer`]), the face is `Look`, and the page writes for this object only
    /// (`This dock only`, the scope of the page, which the configuration shares).
    pub fn layer_mode(&self, selection: &Selection) -> Option<LayerMode> {
        if selection.face() != Face::Look || !self.writes_this_one(selection) {
            return None;
        }
        let host = host_of(selection)?;
        let id = self.own_layer(&host)?;
        Some(LayerMode { id, host })
    }

    /// The page of `selection` writes for its object alone: it asks for it and there are others of
    /// its kind ([`crate::object_page::PageScope`]).
    fn writes_this_one(&self, selection: &Selection) -> bool {
        self.page_scope(selection)
            .is_some_and(|scope| scope.scope == Scope::Here)
    }

    /// The page of `selection` would write a Theme value for its object alone, and the object has no
    /// appearance of its own yet: the first such write starts it ([`Self::start_layer`]) and the row
    /// says what the object stops following (rule « parent first »).
    pub fn needs_own_layer(&self, selection: &Selection) -> bool {
        selection.face() == Face::Look
            && self.writes_this_one(selection)
            && host_of(selection).is_some_and(|host| self.own_layer(&host).is_none())
    }

    /// What the page of `selection` says of its layer; `None` where the object cannot have one.
    pub fn object_layer_view(&self, selection: &Selection) -> Option<ObjectLayer> {
        if selection.face() != Face::Look {
            return None;
        }
        let host = host_of(selection)?;
        let parent = host.parent_words();
        let Some(id) = self.own_layer(&host) else {
            return Some(ObjectLayer::Free {
                instance: host.instance,
                parent,
            });
        };
        let layer = self.layer_card(&id);
        Some(if self.writes_this_one(selection) {
            ObjectLayer::Writing {
                layer,
                theme: self.base_theme_name(),
                parent,
            }
        } else {
            ObjectLayer::Keeps {
                layer,
                instance: host.instance,
                parent,
            }
        })
    }

    /// The name of the Theme under the layers: what the rest of a layer keeps following.
    pub fn base_theme_name(&self) -> String {
        let base = self.composition().draft().base.as_deref();
        base.and_then(|id| self.library().and_then(|library| library.theme(id)))
            .map(|entry| entry.name.clone())
            .or_else(|| Some(self.theme().name().to_owned()).filter(|name| !name.is_empty()))
            .unwrap_or_else(|| "the Theme".to_owned())
    }

    // -- The style of an instance alone ---------------------------------------------------------

    /// The layer that styles the instance `name` alone: the last active one whose only target it is.
    pub fn layer_alone(&self, name: &str) -> Option<String> {
        self.active_layers().into_iter().rev().find(|id| {
            self.layer_targets(id)
                .is_some_and(|targets| targets.len() == 1 && targets[0] == name)
        })
    }

    /// What the layer that styles the instance `name` alone holds; empty without one.
    pub fn instance_style(&self, name: &str) -> Values {
        self.layer_alone(name)
            .map(|id| self.layer_values(&id).clone())
            .unwrap_or_default()
    }

    /// Replaces the style of the instance `name` alone (what a Setup's layout brings): the layer that
    /// targets it alone takes it, one is started when there is none, and an empty style empties the
    /// layer (Save then removes it).
    pub fn set_instance_style(&mut self, name: &str, values: Values) {
        let existing = self.layer_alone(name);
        if values.is_empty() && existing.is_none() {
            return;
        }
        let id = match existing {
            Some(id) => id,
            None => {
                let Some(kind) = [ObjectKind::StatusBar, ObjectKind::Dock]
                    .into_iter()
                    .find(|kind| self.instance_names_of(*kind).iter().any(|own| own == name))
                else {
                    return;
                };
                self.start_layer(&Host::new(kind, name))
            }
        };
        self.edit_layer_values(&id, |own| *own = values);
    }

    // -- Starting, putting, renaming, removing -------------------------------------------------

    /// `Start a layer`: a layer named after the object (with a suffix when the name is taken), active,
    /// last in the order, aimed at the object alone. It is in the draft and nowhere else until it holds
    /// a setting. Returns its identifier. The object's pages write it while they write for this object
    /// only.
    pub fn start_layer(&mut self, host: &Host) -> String {
        let name = self.free_layer_name(&host.instance, None);
        self.start_named_layer(&name, vec![host.instance.clone()])
    }

    /// `New layer`: a layer named `Layer`, `Layer 2`…, empty, that applies everywhere, active and
    /// last in the order. Nothing is written until it holds a setting. Returns its identifier.
    pub fn start_new_layer(&mut self) -> String {
        let name = self.free_layer_name("Layer", None);
        self.start_named_layer(&name, Vec::new())
    }

    fn start_named_layer(&mut self, name: &str, targets: Vec<String>) -> String {
        let id = self.free_layer_id(name);
        self.layers_mut().start(&id, name);
        self.composition_mut().start_layer(&id, targets);
        id
    }

    /// `Put an existing layer on it`: the layer also targets the object, is active, and is the one its
    /// pages write: when a later layer also reaches the object, it moves last.
    pub fn attach_layer(&mut self, id: &str, host: &Host) {
        if !self.layer_exists(id) {
            return;
        }
        let mut targets = self.layer_targets(id).unwrap_or_default();
        if !targets.contains(&host.instance) {
            targets.push(host.instance.clone());
        }
        self.set_layer_targets(id, targets);
        let order = self.active_layers();
        let at = order.iter().position(|own| own == id);
        let reached_later = at.is_some_and(|at| {
            order[at + 1..].iter().any(|later| {
                self.layer_targets(later)
                    .is_some_and(|targets| host.reached_by(&targets))
            })
        });
        if reached_later {
            let slots = self.composition().layer_slots();
            if let Some(from) = slots.iter().position(|slot| slot.id == id) {
                let last = slots.len() - 1;
                self.composition_mut().move_slot(from, last);
            }
        }
    }

    /// Sets where the layer applies (`Applies to`). The last target unchecked turns the layer off: it
    /// stays in the library and in the list, applied nowhere. A target checked on a layer that is off
    /// turns it on.
    pub fn set_layer_targets(&mut self, id: &str, mut targets: Vec<String>) {
        targets.sort();
        targets.dedup();
        if targets.is_empty() {
            self.composition_mut().set_targets_of(id, Vec::new());
            self.composition_mut().set_layer_enabled(id, false);
            return;
        }
        self.composition_mut().set_targets_of(id, targets);
        if !self.composition().lists_layer(id) {
            self.composition_mut().add_layer(id);
        } else {
            self.composition_mut().set_layer_enabled(id, true);
        }
    }

    /// `Everywhere`: the layer has no target any more and keeps applying, to every object. A layer
    /// that was off comes on.
    pub fn set_layer_everywhere(&mut self, id: &str) {
        self.composition_mut().set_targets_of(id, Vec::new());
        if self.composition().lists_layer(id) {
            self.composition_mut().set_layer_enabled(id, true);
        } else {
            self.composition_mut().add_layer(id);
        }
    }

    /// Checks or unchecks one target of the layer: a type (`type:dock`) goes through
    /// [`Self::toggle_layer_type`], an instance through [`Self::toggle_layer_instance`].
    pub fn toggle_layer_target(&mut self, id: &str, target: &str) {
        if let Some(kind) = target
            .strip_prefix("type:")
            .and_then(ObjectKind::of_type_key)
        {
            self.toggle_layer_type(id, kind);
            return;
        }
        if let Some(kind) = [ObjectKind::Dock, ObjectKind::StatusBar]
            .into_iter()
            .find(|kind| {
                self.instance_names_of(*kind)
                    .iter()
                    .any(|own| own == target)
            })
        {
            self.toggle_layer_instance(id, kind, target);
        }
    }

    /// The `Everywhere` shortcut. Chosen already, it turns the layer off: it applies `Nowhere`. Not
    /// chosen, it takes every target away and the layer applies to every object, popups included.
    pub fn toggle_layer_everywhere(&mut self, id: &str) {
        if self.layer_is_everywhere(id) {
            self.set_layer_targets(id, Vec::new());
        } else {
            self.set_layer_everywhere(id);
        }
    }

    /// The `All Docks` / `All Status bars` shortcut. Not chosen, it adds the type (a Dock created later
    /// follows) and drops the names of the instances of that type, which it covers; the other targets
    /// stay. Chosen already, it takes the type away, and the layer turns off when nothing is left. From
    /// `Everywhere`, it narrows the layer to that type.
    pub fn toggle_layer_type(&mut self, id: &str, kind: ObjectKind) {
        let own = type_target(kind);
        if self.layer_is_everywhere(id) {
            self.set_layer_targets(id, vec![own]);
            return;
        }
        let mut targets = self.layer_targets(id).unwrap_or_default();
        if targets.contains(&own) {
            targets.retain(|target| *target != own);
        } else {
            let names = self.instance_names_of(kind);
            targets.retain(|target| !names.contains(target));
            targets.push(own);
        }
        self.set_layer_targets(id, targets);
    }

    /// One instance box of the sheet. Checking it adds its name, and never a type: ticking every Dock
    /// one by one does not reach the Dock created tomorrow. Unchecking it takes the name away; from
    /// `Everywhere` or from `All Docks`, the layer keeps every other instance, named one by one, and the
    /// other type when it was whole (`type:bar`).
    pub fn toggle_layer_instance(&mut self, id: &str, kind: ObjectKind, name: &str) {
        let own = type_target(kind);
        let others = |model: &Self| -> Vec<String> {
            model
                .instance_names_of(kind)
                .into_iter()
                .filter(|other| other != name)
                .collect()
        };
        let targets = if self.layer_is_everywhere(id) {
            let mut targets = others(self);
            for other in [ObjectKind::Dock, ObjectKind::StatusBar] {
                if other != kind && !self.instance_names_of(other).is_empty() {
                    targets.push(type_target(other));
                }
            }
            targets
        } else {
            let mut targets = self.layer_targets(id).unwrap_or_default();
            if targets.contains(&own) {
                targets.retain(|target| *target != own);
                targets.extend(others(self));
            } else if targets.iter().any(|target| target == name) {
                targets.retain(|target| target != name);
            } else {
                targets.push(name.to_owned());
            }
            targets
        };
        self.set_layer_targets(id, targets);
    }

    /// What the `APPLIES TO` part of a layer sheet shows: the shortcut `Everywhere`, `All Docks` and `All
    /// Status bars` (each one only when there is such an object), then the instances alone, the Docks
    /// first. An instance shows checked when the layer reaches it by any way: `Everywhere`, its type, or
    /// its name.
    pub fn layer_target_choices(&self, id: &str) -> LayerTargetChoices {
        let everywhere = self.layer_is_everywhere(id);
        let targets = self.layer_targets(id).unwrap_or_default();
        let mut choices = LayerTargetChoices {
            everywhere,
            shortcuts: Vec::new(),
            instances: Vec::new(),
        };
        for kind in [ObjectKind::Dock, ObjectKind::StatusBar] {
            let names = self.instance_names_of(kind);
            if names.is_empty() {
                continue;
            }
            let target = type_target(kind);
            let by_type = targets.contains(&target);
            choices.shortcuts.push(TargetShortcut {
                label: target_words(&target),
                chosen: by_type,
                kind,
            });
            for name in names {
                choices.instances.push(TargetInstance {
                    checked: everywhere || by_type || targets.contains(&name),
                    kind,
                    name,
                });
            }
        }
        choices
    }

    /// Renames the layer. A layer that ships with gloof keeps its name.
    pub fn rename_layer(&mut self, id: &str, name: &str) -> Result<(), LayerNameError> {
        if self.layer_is_shipped(id) {
            return Err(LayerNameError::Shipped);
        }
        let name = name.trim();
        if name.is_empty() {
            return Err(LayerNameError::Empty);
        }
        if name.chars().count() > 80 {
            return Err(LayerNameError::TooLong);
        }
        if self.layer_name_taken(name, Some(id)) {
            return Err(LayerNameError::Taken);
        }
        self.open_layer(id);
        self.layers_mut().set_name(id, name);
        Ok(())
    }

    /// `Remove from composition`: the layer leaves the desktop and stays in the Library, where `Add
    /// from Library` offers it again. Its targets go with it: a layer that keeps some stays listed. A
    /// layer started in this draft has nowhere else to be, so it just disappears. Returns whether it
    /// left.
    pub fn remove_from_composition(&mut self, id: &str) -> bool {
        if self.layers().is_started(id) {
            return self.remove_layer(id);
        }
        let left = self.composition_mut().remove_layer(id);
        if left {
            self.composition_mut().set_targets_of(id, Vec::new());
        }
        left
    }

    /// The layer holds settings that exist nowhere else: `Remove from composition` would lose them,
    /// and asks first.
    pub fn layer_lost_when_removed(&self, id: &str) -> bool {
        self.layers().is_started(id) && self.layer_setting_count(id) > 0
    }

    /// The layer goes away at the next Save (a started one just disappears). A layer that ships with
    /// gloof goes too, and `Bring them back` reinstalls it. Returns whether it went. The
    /// surfaces take a layer off the desktop with [`Self::remove_from_composition`]; they delete one
    /// from the Library only.
    pub fn remove_layer(&mut self, id: &str) -> bool {
        if !self.layer_exists(id) {
            return false;
        }
        self.open_layer(id);
        self.layers_mut().remove(id);
        self.composition_mut().remove_layer(id);
        self.composition_mut().set_targets_of(id, Vec::new());
        true
    }

    fn layer_name_taken(&self, name: &str, except: Option<&str>) -> bool {
        let same = |other: &str| other.trim().eq_ignore_ascii_case(name);
        let in_library = self.library().is_some_and(|library| {
            library
                .themes
                .iter()
                .filter(|entry| Some(entry.id.as_str()) != except)
                .filter(|entry| !self.layers().is_removed(&entry.id))
                .any(|entry| same(self.layers().name(&entry.id).unwrap_or(&entry.name)))
        });
        in_library
            || self
                .layers()
                .started()
                .filter(|id| Some(*id) != except)
                .any(|id| same(&self.layer_name(id)))
    }

    /// `name`, or `name 2`, `name 3`…: the first no layer carries.
    fn free_layer_name(&self, name: &str, except: Option<&str>) -> String {
        if !self.layer_name_taken(name, except) {
            return name.to_owned();
        }
        (2..)
            .map(|suffix| format!("{name} {suffix}"))
            .find(|candidate| !self.layer_name_taken(candidate, except))
            .unwrap_or_else(|| name.to_owned())
    }

    /// An identifier for a new layer: the name as a slug, made unique among the documents of the
    /// library and the layers of the draft. It never shows.
    fn free_layer_id(&self, name: &str) -> String {
        let mut base: String = name
            .trim()
            .to_ascii_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        while base.contains("--") {
            base = base.replace("--", "-");
        }
        let base: String = base.trim_matches('-').chars().take(56).collect();
        let base = if base.is_empty() || !base.as_bytes()[0].is_ascii_lowercase() {
            format!("layer-{base}")
        } else {
            base
        };
        let taken = |candidate: &str| {
            self.layers().values(candidate).is_some()
                || self
                    .library()
                    .is_some_and(|library| library.theme(candidate).is_some())
        };
        if !taken(&base) {
            return base;
        }
        (2..)
            .map(|suffix| format!("{base}-{suffix}"))
            .find(|candidate| !taken(candidate))
            .unwrap_or(base)
    }

    /// A number that changes when what the layers say about the pages does: the drafts, the targets
    /// and the objects taken back to the generic. The caches of the views read it (the `Stamp`).
    pub fn layer_fingerprint(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.layers().fingerprint().hash(&mut hasher);
        self.composition().draft().targets.hash(&mut hasher);
        for slot in self.composition().layer_slots() {
            slot.id.hash(&mut hasher);
            slot.enabled.hash(&mut hasher);
            self.layer_targets(&slot.id).hash(&mut hasher);
        }
        hasher.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_target_is_said_in_words() {
        assert_eq!(target_words("type:dock"), "All docks");
        assert_eq!(target_words("type:bar"), "All bars");
        assert_eq!(target_words("dock-right"), "dock-right");
    }

    #[test]
    fn a_layer_card_says_what_it_holds_and_what_it_reaches() {
        let mut card = LayerCard {
            id: "frosted".into(),
            name: "Frosted dock".into(),
            targets: "All docks".into(),
            settings: 3,
            shipped: false,
        };
        assert_eq!(card.meta(), "Theme layer \u{b7} 3 settings, on All docks");
        card.targets.clear();
        card.settings = 1;
        assert_eq!(card.meta(), "Theme layer \u{b7} 1 setting, on nothing yet");
    }
}
