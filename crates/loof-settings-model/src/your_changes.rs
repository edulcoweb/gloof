//! `Your changes`: what differs from
//! what gloof ships, as a **view computed from the drafts**, never a layer of its own.
//!
//! ```text
//! Your changes                                     in `All settings`
//!   Everything that differs from the Nord theme as it ships.
//!   All docks
//!   ● Icon size              48 px   gloof: 40 px   Reset
//!   Bottom dock
//!   ● Background             #1b1f27 gloof: Shared  Reset     the layer of the object
//!   Theme
//!   ● Accent color           #ca90d3 gloof: #88c0d0 Reset
//!   [Reset everything…]
//! ```
//!
//! What counts as a change ([`SettingsModel::your_changes`]):
//!
//! - **a Theme setting** whose value in the active base Theme is not the one of its reference (the
//!   document of the shipped Theme the user accepted last, or the shipped one when no
//!   update waits; a copy compares with the Theme it copies). A Theme gloof does not ship and that is
//!   no copy of one has no « as it ships »: it has no change of this kind;
//! - **a value of the layer of an object** (`This dock only`): the layer is the user's alone;
//! - **a setting of a shipped layer** that differs from its reference. A layer the user made is
//!   a layer, not a change;
//! - **a configuration row** whose value differs from the one it inherits (`differs_from_inherited`,
//!   the rule of the rows' dot): an instance against `All docks`, the defaults against the product,
//!   a placed module against its module defaults; and a value of the Launcher that is not the
//!   product's. The edge and the screen of an object are its place, not a change: `Reset` brings the
//!   layout back.
//!
//! Each change is grouped by object (`All bars`, each Bar, `All docks`, each Dock, each module
//! type, `Popups`, `Launcher`, `Theme`), says its value and what gloof ships, and is `unsaved`
//! while it differs from the last save. Only `All settings` lists them: the pages, the sections and
//! the column mark the unsaved changes alone (owner's review of the redesign).
//!
//! # Cost
//!
//! One pass over the documents of the composition and one plan of rows per place of the
//! configuration (each object, each placed module): about the work of opening every page once. The
//! views keep the result until the drafts change ([`SettingsModel::changes_stamp`]); it is never
//! built per frame.

use std::collections::BTreeSet;
use std::hash::{Hash, Hasher};

use serde_json::Value;

use crate::carve::{Object, Selection, all_modules_words};
use crate::engine::Values;
use crate::layer_drafts::DocKey;
use crate::nav::{self, ObjectKind};
use crate::object_page::{Section, row_changed};
use crate::objects::{self, Zone};
use crate::options::{Target, fields_in};
use crate::state::SettingsModel;
use crate::theme_editor::look::{
    AS_IT_SHIPS, Why, WhyLine, read_value, row_label, theme_reset_of, why_of,
};
use crate::updates::{ReadableValue, readable};

/// The object a change belongs to, in the order `Your changes` lists them.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Group {
    /// `All bars` / `All docks`: the defaults of the kind and the Theme keys of the kind.
    Kind(ObjectKind),
    /// A Bar or a Dock: its own rows and its layer.
    Instance {
        kind: ObjectKind,
        name: String,
    },
    /// A module type (`common`: all the modules): its defaults, its placed modules, its Theme keys.
    Module(String),
    Popups,
    Launcher,
    /// The settings of the whole Theme: colors, background, corners, density, text, icons.
    Theme,
}

/// Where a change is written, which is what its `Reset` takes back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// A key of a Theme document: the active base (`DocKey::Theme`) or a layer.
    Theme { doc: DocKey, key: String },
    /// A row of the configuration.
    Config { target: Target, key: String },
    /// A key of `[launcher]`.
    Launcher { key: String },
}

/// One changed setting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub group: Group,
    pub place: Place,
    /// The registry id of the setting (`dock.thickness`, `palette.primary.500`).
    pub id: String,
    /// What the line says: `Icon size`.
    pub setting: String,
    /// Where the setting stands in its object (`Frame › Border`), which tells two settings of the same
    /// name apart. Empty for a row of the configuration.
    pub path: String,
    /// Where it is, when the group does not say it: the Bar a placed module is on.
    pub at: Option<String>,
    pub value: ReadableValue,
    /// What gloof ships for it.
    pub shipped: ReadableValue,
    /// Changed since the last save.
    pub unsaved: bool,
}

impl Change {
    /// The change is a value of the own look of its object: in the list it hangs under the line
    /// `Own look` of that object.
    pub fn in_own_look(&self) -> bool {
        matches!(
            (&self.place, &self.group),
            (
                Place::Theme {
                    doc: DocKey::Layer(_),
                    ..
                },
                Group::Instance { .. }
            )
        )
    }

    /// The page the line leads to, and what to bring into view on it: a configuration row by its
    /// registry id, the `Appearance` section of a page, or (`None`) the Theme setting by its id.
    pub fn destination(&self) -> (Selection, Option<Section>) {
        match (&self.place, &self.group) {
            (Place::Config { target, .. }, _) => (
                match target {
                    Target::Instance(kind, name) => {
                        Selection::new(Object::instance(*kind, name.clone())).designated()
                    }
                    Target::TypeDefaults(kind) => Selection::new(Object::Type { kind: *kind }),
                    Target::ModuleDefaults(module_type)
                    | Target::KindModuleDefaults { module_type, .. } => {
                        Selection::new(Object::module_type(module_type.clone()))
                    }
                    Target::Occurrence {
                        kind,
                        name,
                        zone,
                        index,
                    } => {
                        let module_type = match &self.group {
                            Group::Module(module_type) => module_type.clone(),
                            _ => String::new(),
                        };
                        Selection::new(Object::module(
                            *kind,
                            name.clone(),
                            *zone,
                            *index,
                            module_type,
                        ))
                        .designated()
                    }
                },
                None,
            ),
            (Place::Launcher { .. }, _) => (crate::column::opening(Object::Launcher), None),
            (Place::Theme { .. }, Group::Instance { kind, name }) => (
                Selection::new(Object::instance(*kind, name.clone())).designated(),
                Some(Section::Appearance),
            ),
            (Place::Theme { .. }, _) => (Selection::root(), None),
        }
    }
}

/// The changes of the drafts, in the order of their groups.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct YourChanges {
    /// The name of the active base Theme: `Everything that differs from the Nord theme as it ships.`
    pub theme_name: String,
    /// The active base Theme has a reference: gloof ships it, or it copies one gloof ships.
    pub theme_shipped: bool,
    pub changes: Vec<Change>,
    /// The title of each group that has a change, in order.
    pub titles: Vec<(Group, String)>,
}

impl YourChanges {
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    pub fn len(&self) -> usize {
        self.changes.len()
    }

    /// The changes of each group, in order, with the group's title.
    pub fn groups(&self) -> Vec<(&str, Vec<&Change>)> {
        self.titles
            .iter()
            .map(|(group, title)| {
                (
                    title.as_str(),
                    self.changes
                        .iter()
                        .filter(|change| change.group == *group)
                        .collect(),
                )
            })
            .collect()
    }

    /// The changes of a group.
    pub fn of(&self, group: &Group) -> usize {
        self.changes
            .iter()
            .filter(|change| change.group == *group)
            .count()
    }
}

/// The group of a key of a Theme document, by its root: `dock.*` is all the Docks, `modules.cpu.*`
/// the CPU modules, `surfaces.*` the popups, `launcher.*` the Launcher, anything else the whole
/// Theme.
pub fn theme_group(key: &str) -> Group {
    let mut parts = key.split('.');
    match (parts.next(), parts.next()) {
        (Some("dock"), _) => Group::Kind(ObjectKind::Dock),
        (Some("bar"), _) => Group::Kind(ObjectKind::StatusBar),
        (Some("modules"), Some(module_type)) => Group::Module(module_type.to_owned()),
        (Some("surfaces"), _) => Group::Popups,
        (Some("launcher"), _) => Group::Launcher,
        _ => Group::Theme,
    }
}

/// The keys whose values differ between `values` and `reference`, in order.
fn differing<'a>(values: &'a Values, reference: &'a Values) -> Vec<&'a String> {
    let keys: BTreeSet<&String> = values.keys().chain(reference.keys()).collect();
    keys.into_iter()
        .filter(|key| values.get(*key) != reference.get(*key))
        .collect()
}

/// A configuration row's value, as the line says it.
fn readable_field(field: &objects::Field, value: Option<&Value>) -> ReadableValue {
    ReadableValue {
        text: value.map(|value| field.display(value)).unwrap_or_default(),
        swatch: None,
    }
}

/// What `Reset` brings back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetChoice {
    /// The Theme as it ships: what `Your changes` lists on the Theme side.
    Appearance,
    /// The appearance and the configuration gloof ships, the layout included.
    Everything,
}

impl ResetChoice {
    pub fn title(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance",
            Self::Everything => "Everything",
        }
    }

    /// What is kept and what is lost, in one sentence. `shipped`: the Theme has a reference (gloof
    /// ships it, or it copies one gloof ships); a Theme of the user's that copies none has no « as it
    /// ships », and `Appearance` leaves it as it is.
    pub fn sentence(self, theme: &str, shipped: bool) -> String {
        match self {
            Self::Appearance if !shipped => format!(
                "No look of its own for any bar or dock. The {theme} theme is yours and stays as \
                 it is, and so do your bars, docks, modules and their settings."
            ),
            Self::Appearance => format!(
                "The {theme} theme as it ships, and no look of its own for any bar or dock. Your \
                 bars, docks, modules and their settings stay."
            ),
            Self::Everything => "Back to how gloof was installed: the Gloof theme, one bar, one \
                                 dock, their modules and every setting as gloof ships them."
                .to_owned(),
        }
    }
}

/// The sentence of the `Reset` sheet.
pub const RESET_SHEET_TEXT: &str =
    "You see the result first: nothing is lost until you save, and Discard brings everything back.";

/// Why a reset or a kept change could not be put in the unsaved changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetRefused {
    /// Another Theme document has unsaved changes: save or discard them first.
    OtherDocument,
    /// The Theme library is not known.
    NoLibrary,
}

impl ResetRefused {
    pub fn words(self) -> &'static str {
        match self {
            Self::OtherDocument => "Another theme has unsaved changes. Save or discard them first.",
            Self::NoLibrary => "The themes are not available.",
        }
    }
}

/// The id of the fallback Theme, the one `Everything` brings back.
pub const FALLBACK_THEME: &str = "gloof";

impl SettingsModel {
    /// What gloof ships for the active base Theme: its reference, or the one of the shipped Theme it
    /// copies. `None` for a Theme gloof does not ship and that copies none.
    pub fn base_reference(&self) -> Option<&Values> {
        let library = self.library()?;
        library
            .theme(self.active_theme_id()?)
            .filter(|entry| !entry.is_layer())?;
        self.theme_reference(self.active_theme_id()?)
    }

    /// What gloof ships for the Theme document `id`: its reference, or the one of the shipped
    /// document it copies. `None` for a document gloof does not ship and that copies none.
    fn theme_reference(&self, id: &str) -> Option<&Values> {
        let library = self.library()?;
        let entry = library.theme(id)?;
        entry.shipped_reference().or_else(|| {
            entry
                .provenance
                .as_ref()
                .filter(|provenance| provenance.source == "duplicate")
                .and_then(|provenance| provenance.item.as_deref())
                .and_then(|item| library.theme(item))
                .and_then(|source| source.shipped_reference())
        })
    }

    /// What the document `doc` of the Look pages ships: the Theme being edited (its
    /// reference, or the one of the shipped Theme it copies), a layer of the Library as it ships.
    /// `None` for the own look of an object (the user's alone: `Follow All docks` takes a value back
    /// from it) and for a document gloof does not ship and that copies none.
    pub fn document_reference(&self, doc: &DocKey) -> Option<&Values> {
        match doc {
            DocKey::Theme => self.theme_reference(self.theme().document_id()?),
            DocKey::Layer(id) => {
                if self
                    .layer_targets(id)
                    .is_some_and(|targets| !targets.is_empty())
                {
                    return None;
                }
                self.library()?.theme(id)?.shipped_reference()
            }
        }
    }

    /// `Reset to the Theme` at the reach of an object or a part: the draft of `doc` with every
    /// key under the registry node `node` (`dock`, `dock.frame`, `surfaces.flyout`) as the document
    /// ships it, and how many values that brings back, for the confirmation or the sentence after it.
    /// `None` when the document has no reference ([`Self::document_reference`]) or nothing under
    /// `node` differs from it. Computed on demand, never per frame.
    pub fn theme_reset_under(&self, doc: &DocKey, node: &str) -> Option<(Values, usize)> {
        let reference = self.document_reference(doc)?;
        let draft = self.look_draft(doc);
        let prefix = format!("{node}.");
        let mut next = draft.clone();
        let mut count = 0;
        for key in differing(draft, reference) {
            if (key != node && !key.starts_with(&prefix)) || self.registry().param(key).is_none() {
                continue;
            }
            match reference.get(key) {
                Some(value) => next.insert(key.clone(), value.clone()),
                None => next.remove(key),
            };
            count += 1;
        }
        (count > 0).then_some((next, count))
    }

    /// `Why this value` of the line `id` on the page of `selection`: [`why_of`], and
    /// `Reset to the Theme` when the draft of the page holds another value than what its document
    /// ships for the line ([`theme_reset_of`]), with what it gives as the second line of the chain
    /// (`As it ships  50%`): nothing else in the panel says it. The comparison is made here, once per
    /// opening of the panel, never per frame.
    pub fn why_at(&self, selection: &Selection, id: &str) -> Option<Why> {
        let input = self.look_input_at(selection);
        let mut why = why_of(&input, id)?;
        let doc = self.look_doc(selection, id);
        if let Some(reference) = self.document_reference(&doc)
            && let Some(action) =
                theme_reset_of(&why, reference.get(id), self.look_draft(&doc).get(id))
        {
            let registry = self.registry();
            let raw = reference
                .get(id)
                .cloned()
                .or_else(|| registry.param(id).map(|param| param.default.clone()))
                .unwrap_or_default();
            let line = WhyLine {
                label: AS_IT_SHIPS.to_owned(),
                value: read_value(registry, input.stacked(), id, &raw).text,
            };
            why.chain.insert(why.chain.len().min(1), line);
            why.chain.truncate(4);
            why.actions.push(action);
        }
        Some(why)
    }

    /// The values of the active base Theme as the drafts have them, and as they were saved.
    pub(crate) fn base_values(&self) -> Option<(&Values, &Values)> {
        let base = self.active_theme_id()?;
        if self.theme().document_id() == Some(base) {
            return Some((self.theme().values(), self.theme().baseline_values()));
        }
        let entry = self.library()?.theme(base)?;
        Some((&entry.values, &entry.values))
    }

    /// A number that changes whenever what [`Self::your_changes`] reads does: the views keep their
    /// result until it moves.
    pub fn changes_stamp(&self) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.config().version().hash(&mut hasher);
        self.config().revision().hash(&mut hasher);
        self.theme().document_id().hash(&mut hasher);
        self.theme().values().hash(&mut hasher);
        self.theme().baseline_values().hash(&mut hasher);
        self.active_theme_id().hash(&mut hasher);
        self.layer_fingerprint().hash(&mut hasher);
        self.active_layers().hash(&mut hasher);
        self.layer_targets_table().hash(&mut hasher);
        self.library()
            .and_then(|library| library.active_theme.clone())
            .hash(&mut hasher);
        self.appearance_available().hash(&mut hasher);
        hasher.finish()
    }

    /// The title of a group.
    pub(crate) fn group_title(&self, group: &Group) -> String {
        match group {
            Group::Kind(kind) => kind.all_words(),
            Group::Instance { kind, name } => {
                objects::instance_title_on(self.registry(), self.config().draft(), *kind, name, &[])
            }
            Group::Module(module_type) if module_type == "common" => "All modules".to_owned(),
            Group::Module(module_type) => self
                .config_schema()
                .module_definition(module_type)
                .map(|module| module.label.clone())
                .or_else(|| {
                    self.registry()
                        .node(&format!("modules.{module_type}"))
                        .map(|node| node.label.clone())
                })
                .filter(|label| !label.is_empty())
                .unwrap_or_else(|| module_type.clone()),
            Group::Popups => "Popups".to_owned(),
            Group::Launcher => "Launcher".to_owned(),
            Group::Theme => "Theme".to_owned(),
        }
    }

    /// The object a layer aimed at some objects belongs to: its first instance, else its first kind.
    fn layer_group(&self, targets: &[String]) -> Option<Group> {
        for target in targets {
            if let Some(kind) = target
                .strip_prefix("type:")
                .and_then(ObjectKind::of_type_key)
            {
                return Some(Group::Kind(kind));
            }
            for kind in [ObjectKind::StatusBar, ObjectKind::Dock] {
                if self.instance_names_of(kind).iter().any(|own| own == target) {
                    return Some(Group::Instance {
                        kind,
                        name: target.clone(),
                    });
                }
            }
        }
        None
    }

    /// Everything that differs from what gloof ships, grouped by object (see the module).
    pub fn your_changes(&self) -> YourChanges {
        let mut changes = Vec::new();
        self.theme_changes(&mut changes);
        self.config_changes_by_object(&mut changes);
        // `All bars`, each Bar, `All docks`, each Dock (in the order of the file), the module types,
        // the popups, the Launcher, the whole Theme.
        let instances: Vec<Vec<String>> = [ObjectKind::StatusBar, ObjectKind::Dock]
            .into_iter()
            .map(|kind| self.instance_names_of(kind))
            .collect();
        let kind_rank = |kind: &ObjectKind| usize::from(*kind == ObjectKind::Dock);
        let rank = |group: &Group| -> (usize, usize, String) {
            match group {
                Group::Kind(kind) => (kind_rank(kind), 0, String::new()),
                Group::Instance { kind, name } => (
                    kind_rank(kind),
                    1 + instances[kind_rank(kind)]
                        .iter()
                        .position(|own| own == name)
                        .unwrap_or(usize::MAX - 1),
                    name.clone(),
                ),
                Group::Module(module_type) => (2, 0, module_type.clone()),
                Group::Popups => (3, 0, String::new()),
                Group::Launcher => (4, 0, String::new()),
                Group::Theme => (5, 0, String::new()),
            }
        };
        changes.sort_by_cached_key(|change| rank(&change.group));
        let mut groups: Vec<Group> = changes.iter().map(|change| change.group.clone()).collect();
        groups.dedup();
        let titles = groups
            .into_iter()
            .map(|group| {
                let title = self.group_title(&group);
                (group, title)
            })
            .collect();
        let theme_name = self
            .library()
            .zip(self.active_theme_id())
            .and_then(|(library, id)| library.theme(id))
            .map(|entry| entry.name.clone())
            .unwrap_or_default();
        YourChanges {
            theme_name,
            theme_shipped: self.base_reference().is_some(),
            changes,
            titles,
        }
    }

    fn theme_changes(&self, changes: &mut Vec<Change>) {
        if !self.appearance_available() || self.library().is_none() {
            return;
        }
        let registry = self.registry();
        let input = self.look_input();
        let stacked = input.stacked();
        let reference = self.base_reference();
        let shipped_of = |key: &str| -> ReadableValue {
            readable(
                registry,
                stacked,
                key,
                reference.and_then(|reference| reference.get(key)),
            )
        };
        let line = |group: Group,
                    doc: DocKey,
                    key: &str,
                    value: Option<&String>,
                    shipped: ReadableValue,
                    unsaved: bool| Change {
            group,
            id: key.to_owned(),
            setting: row_label(registry, key),
            path: self.theme_path(key).0,
            at: None,
            value: readable(registry, stacked, key, value),
            shipped,
            unsaved,
            place: Place::Theme {
                doc,
                key: key.to_owned(),
            },
        };
        // The active base Theme, against what gloof ships.
        if let (Some(reference), Some((values, saved))) = (reference, self.base_values()) {
            for key in differing(values, reference) {
                if registry.param(key).is_none() {
                    continue;
                }
                changes.push(line(
                    theme_group(key),
                    DocKey::Theme,
                    key,
                    values.get(key),
                    shipped_of(key),
                    values.get(key) != saved.get(key),
                ));
            }
        }
        // The layers of the desktop: the layer of an object holds the user's values; a shipped
        // layer, what differs from its reference.
        let library = self.library();
        for id in self.active_layers() {
            let values = self.layer_values(&id);
            let saved = self.layer_saved_values(&id);
            let doc = DocKey::Layer(id.clone());
            match self
                .layer_targets(&id)
                .filter(|targets| !targets.is_empty())
            {
                Some(targets) => {
                    let Some(group) = self.layer_group(&targets) else {
                        continue;
                    };
                    for (key, value) in values {
                        if registry.param(key).is_none() {
                            continue;
                        }
                        changes.push(line(
                            group.clone(),
                            doc.clone(),
                            key,
                            Some(value),
                            shipped_of(key),
                            saved.get(key) != Some(value),
                        ));
                    }
                }
                None => {
                    let Some(reference) = library
                        .and_then(|library| library.theme(&id))
                        .and_then(|entry| entry.shipped_reference())
                    else {
                        continue;
                    };
                    for key in differing(values, reference) {
                        if registry.param(key).is_none() {
                            continue;
                        }
                        changes.push(line(
                            theme_group(key),
                            doc.clone(),
                            key,
                            values.get(key),
                            readable(registry, stacked, key, reference.get(key)),
                            values.get(key) != saved.get(key),
                        ));
                    }
                }
            }
        }
    }

    fn config_changes_by_object(&self, changes: &mut Vec<Change>) {
        let registry = self.registry();
        if registry.params().is_empty() {
            return;
        }
        let schema = self.config_schema();
        let (config, baseline) = (self.config().draft(), self.config().baseline());
        let mut push = |group: Group, target: Target, at: Option<String>| {
            let before = fields_in(registry, schema, baseline, &target);
            for field in fields_in(registry, schema, config, &target) {
                if !row_changed(&field) {
                    continue;
                }
                let saved = before
                    .iter()
                    .find(|own| own.key == field.key)
                    .and_then(|own| own.explicit.as_ref());
                let unsaved = !match (field.explicit.as_ref(), saved) {
                    (Some(a), Some(b)) => objects::loosely_equal(a, b),
                    (None, None) => true,
                    _ => false,
                };
                let shipped = registry
                    .param(&field.id)
                    .and_then(objects::product_default)
                    .or_else(|| field.inherited.clone());
                changes.push(Change {
                    group: group.clone(),
                    id: field.id.clone(),
                    setting: field.label.clone(),
                    path: String::new(),
                    at: at.clone(),
                    value: readable_field(&field, field.explicit.as_ref()),
                    shipped: readable_field(&field, shipped.as_ref()),
                    unsaved,
                    place: Place::Config {
                        target: target.clone(),
                        key: field.key.clone(),
                    },
                });
            }
        };
        for kind in [ObjectKind::StatusBar, ObjectKind::Dock] {
            push(Group::Kind(kind), Target::TypeDefaults(kind), None);
            for name in nav::object_instances(config, kind) {
                push(
                    Group::Instance {
                        kind,
                        name: name.clone(),
                    },
                    Target::Instance(kind, name.clone()),
                    None,
                );
                let title = objects::instance_title_on(registry, config, kind, &name, &[]);
                for zone in Zone::ALL {
                    for occurrence in objects::occurrences(config, kind, &name, zone) {
                        if occurrence.options.is_empty() {
                            continue;
                        }
                        push(
                            Group::Module(occurrence.module_type.clone()),
                            Target::Occurrence {
                                kind,
                                name: name.clone(),
                                zone,
                                index: occurrence.index,
                            },
                            Some(title.clone()),
                        );
                    }
                }
            }
        }
        let module_types: Vec<String> = config
            .pointer("/defaults/modules")
            .and_then(Value::as_object)
            .map(|modules| modules.keys().cloned().collect())
            .unwrap_or_default();
        for module_type in module_types {
            let label = self.group_title(&Group::Module(module_type.clone()));
            push(
                Group::Module(module_type.clone()),
                Target::ModuleDefaults(module_type),
                Some(all_modules_words(&label)),
            );
        }
        // What a module is given in every Dock, or every Bar (`defaults.<kind>.modules.<type>`).
        for kind in [ObjectKind::StatusBar, ObjectKind::Dock] {
            let module_types: Vec<String> = config
                .get("defaults")
                .and_then(|defaults| defaults.get(kind.type_key()))
                .and_then(|table| table.get("modules"))
                .and_then(Value::as_object)
                .map(|modules| modules.keys().cloned().collect())
                .unwrap_or_default();
            for module_type in module_types {
                push(
                    Group::Module(module_type.clone()),
                    Target::KindModuleDefaults { kind, module_type },
                    Some(kind.all_words()),
                );
            }
        }
        // The Launcher: a value of `[launcher]` that is not the product's.
        if let Some(launcher) = config.get("launcher").and_then(Value::as_object) {
            let saved = baseline.get("launcher");
            for (key, value) in launcher {
                let Some(param) = registry.param(&format!("launcher.{key}")) else {
                    continue;
                };
                let default = objects::product_default(param);
                if default
                    .as_ref()
                    .is_some_and(|default| objects::loosely_equal(default, value))
                {
                    continue;
                }
                let text = |value: Option<&Value>| ReadableValue {
                    text: value
                        .map(crate::param_values::json_text)
                        .unwrap_or_default(),
                    swatch: None,
                };
                changes.push(Change {
                    group: Group::Launcher,
                    id: param.id.clone(),
                    setting: param.label.clone(),
                    path: String::new(),
                    at: None,
                    value: text(Some(value)),
                    shipped: text(default.as_ref()),
                    unsaved: saved.and_then(|saved| saved.get(key)) != Some(value),
                    place: Place::Launcher { key: key.clone() },
                });
            }
        }
    }

    /// `Reset` on a line: the setting goes back to what gloof ships at its place, as an unsaved
    /// change. A configuration row inherits again (from `All docks` for a Dock's own row).
    pub fn reset_change(&mut self, place: &Place) -> Result<(), ResetRefused> {
        match place {
            Place::Theme {
                doc: DocKey::Theme,
                key,
            } => {
                self.open_base()?;
                let reference = self.base_reference().cloned().unwrap_or_default();
                let mut values = self.theme().values().clone();
                match reference.get(key) {
                    Some(value) => values.insert(key.clone(), value.clone()),
                    None => values.remove(key),
                };
                self.theme_mut().set_values(values);
            }
            Place::Theme {
                doc: DocKey::Layer(id),
                key,
            } => {
                let reference = self
                    .library()
                    .and_then(|library| library.theme(id))
                    .filter(|_| self.layer_targets(id).is_none_or(|t| t.is_empty()))
                    .and_then(|entry| entry.shipped_reference())
                    .and_then(|reference| reference.get(key))
                    .cloned();
                self.edit_layer_values(id, |values| {
                    match reference {
                        Some(value) => values.insert(key.clone(), value),
                        None => values.remove(key),
                    };
                });
            }
            Place::Config { target, key } => self.write_option(target, key, None),
            Place::Launcher { key } => {
                let key = key.clone();
                self.config_mut().edit(|config| {
                    if let Some(launcher) =
                        config.get_mut("launcher").and_then(Value::as_object_mut)
                    {
                        launcher.remove(&key);
                        if launcher.is_empty()
                            && let Some(root) = config.as_object_mut()
                        {
                            root.remove("launcher");
                        }
                    }
                });
            }
        }
        Ok(())
    }

    /// Opens the active base Theme in the Theme draft: refused while another document has unsaved
    /// changes.
    pub(crate) fn open_base(&mut self) -> Result<(), ResetRefused> {
        let base = self
            .active_theme_id()
            .map(str::to_owned)
            .ok_or(ResetRefused::NoLibrary)?;
        self.open_document(&base)
            .map_err(|_| ResetRefused::OtherDocument)
    }

    /// `Reset… › Appearance`, and `Reset everything` of `Your changes`: the active Theme as it ships
    /// (its reference), the shipped layers as they ship, and no layer of an object on the desktop
    /// (each stays in the Library). Unsaved changes: `Discard` undoes them.
    pub fn reset_appearance(&mut self) -> Result<(), ResetRefused> {
        if self.library().is_none() {
            return Err(ResetRefused::NoLibrary);
        }
        if let Some(reference) = self.base_reference().cloned() {
            self.open_base()?;
            self.theme_mut().set_values(reference);
        }
        for id in self.active_layers() {
            if self
                .layer_targets(&id)
                .is_some_and(|targets| !targets.is_empty())
            {
                self.remove_from_composition(&id);
                continue;
            }
            let reference = self
                .library()
                .and_then(|library| library.theme(&id))
                .and_then(|entry| entry.shipped_reference())
                .cloned();
            if let Some(reference) = reference
                && *self.layer_values(&id) != reference
            {
                self.edit_layer_values(&id, |values| *values = reference);
            }
        }
        Ok(())
    }

    /// `Reset… › Everything`: the configuration gloof ships (`shipped`, from the core: the layout
    /// included), the Gloof theme as it ships, no layer of the Library and no layer of an object on
    /// the desktop. The unsaved changes of the Theme being edited are replaced. `Discard` undoes it
    /// all.
    pub fn reset_everything(&mut self, shipped: &Value) -> Result<(), ResetRefused> {
        if self.library().is_none() {
            return Err(ResetRefused::NoLibrary);
        }
        let mut shipped = shipped.clone();
        if let (Some(version), Some(object)) = (
            self.config().draft().get("version").cloned(),
            shipped.as_object_mut(),
        ) {
            object.insert("version".to_owned(), version);
        }
        self.config_mut().edit(|config| *config = shipped);
        self.theme_mut().discard();
        if self.composition_set_base(FALLBACK_THEME) {
            self.open_base()?;
        }
        for id in self.active_layers() {
            self.remove_from_composition(&id);
        }
        self.reset_appearance()
    }
}
