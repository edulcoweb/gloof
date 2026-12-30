//! The one way a row says its inheritance: a mark, a tooltip, its actions.
//!
//! ```text
//! ●  Thickness                              [──●── 64 px]     the value is set here
//! ○  Thickness                              [──●── 110 px]    a more precise one keeps its own value
//!    Reserved space                         [──●── 110 px]    the row follows: no mark, no text
//! ```
//!
//! - The **full dot**: the value is set here precisely (this Dock, where the page writes this Dock).
//! - The **ring**: a more precise one (a Dock, where the page writes all the Docks) keeps its own
//!   value, and a change here does not reach it.
//! - A row that is both wears the dot alone; its tooltip says both, one note each (owner's decision of
//!   24 Nov 2026).
//! - Nothing is written on the row or under a title: the **tooltip** of the mark says why it is there,
//!   in generic words, gives the value concerned and carries the actions. An action is a verb, with
//!   the full name of the object: `Reset to all docks`, `Make main_dock use this value`,
//!   `Open in main_dock`.
//!
//! A row says everything else it has to say in the same one tooltip: its inheritance, then
//! the link of its value (`Follows Shared background.`), then its change not saved yet, one
//! sentence each, and every action on one row under them (`Reset to all docks`, `Open in
//! main_dock`, `Undo`). The row wears one mark, the strongest state's ([`MarkKind`]): the dot, the
//! ring, the grey link. A change not saved yet has no sign of its own (decided on 2 Dec
//! 2026): it is a sentence of a tooltip that is there for another reason, and a row whose only
//! news is that change wears nothing, the foot of the window (`Discard`) counting it.
//! [`InheritMark::of_row`] gathers them.
//!
//! This module is the words and the data; it decides nothing about the storage. Each ladder builds
//! its notes with [`own_note`] and [`kept_note`]: the configuration rows here
//! ([`SettingsModel::config_mark`]), the Theme rows in
//! [`theme_editor::look`](crate::theme_editor::look).
//!
//! # Cost
//!
//! [`ConfigKeepers::of`] reads the rows of every instance of a kind once per page (a handful of
//! objects); [`SettingsModel::config_mark`] is then a lookup and two short strings per row.

use std::collections::HashMap;

use serde_json::Value;

use crate::carve::{Object, Selection};
use crate::layer_mode::Host;
use crate::nav::ObjectKind;
use crate::objects::{self, Field};
use crate::options::Target;
use crate::state::SettingsModel;
use crate::theme_editor::look::RowModel;

/// Which mark the row wears. A row in several states wears the first of them in this order, the
/// strongest; its tooltip says each of them, in the same order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkKind {
    /// The full dot: the value is set here.
    Own,
    /// The ring: a more precise one keeps its own value.
    Kept,
    /// The closed link, in grey: the value follows another setting (`Shared background`).
    Linked,
    /// The open link, in grey: the value no longer follows the setting it would follow.
    Unlinked,
}

/// The one a note is about, when it is not the place the page writes: a Bar or a Dock by its
/// configuration name.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Holder {
    pub kind: ObjectKind,
    pub name: String,
}

/// Where a module keeps its own value of a Theme setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    /// The Theme: the module's value for all the objects of the kind.
    Theme,
    /// The Theme, seen from the page of one object (`This bar only`): the module's value for all of
    /// the kind, which following the object again changes in that object's own appearance alone.
    ThemeHere,
    /// The own appearance of the holder: the module's value in that object.
    Layer,
}

/// A module that keeps its own value of a setting of its object (`Tray` on the page of the Bar).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleHolder {
    /// The object the module is placed in: the one the page writes, or the first one that places it
    /// when the page writes all of the kind.
    pub holder: Holder,
    /// The module's configuration type (`systray`).
    pub module_type: String,
    /// The Theme keys the module holds for this setting (`bar.modules.tray.icons.tint`).
    pub keys: Vec<String>,
    pub at: Spot,
}

/// A Bar or a Dock, or all of them, whose own setting follows a setting of the Theme page by a link
/// of the registry (`dock.background.material` is `{shell.background.material}` by default) and
/// holds another value instead: what the page of the Theme marks with the ring.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkHolder {
    pub kind: ObjectKind,
    /// The Bar or the Dock by its configuration name, whose own appearance holds the value; `None`
    /// for all of the kind, whose value the Theme holds.
    pub name: Option<String>,
    /// The keys of the object that hold it (`dock.background.material`).
    pub keys: Vec<String>,
}

/// What an action of the tooltip does. The view carries it out: the model only says which.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MarkAct {
    /// Removes the value written here: the row follows its parent again.
    UseParent,
    /// Removes the value the holder keeps, without leaving the page.
    MakeUse(Holder),
    /// Opens the page of the holder, on this row.
    OpenIn(Holder),
    /// Removes the value a module keeps, without leaving the page.
    MakeUseModule(ModuleHolder),
    /// Opens the page of the module, on its row.
    OpenInModule(ModuleHolder),
    /// Opens the page of all of a kind (`Open in all docks`), on this row: the deviation lines of
    /// `On desktop` ([`crate::module_desktop`]) offer it for the level `All docks` / `All bars`.
    OpenInAll(ObjectKind),
    /// Removes the value an object keeps instead of following the Theme page, without leaving the
    /// page: its key follows the setting of the Theme again.
    MakeUseLink(LinkHolder),
    /// Opens the page of the object (or of all of the kind) that keeps its own value, on its row.
    OpenInLink(LinkHolder),
    /// An Effect on a kind of popup set apart from the others: it follows them again.
    MakePopupUse(loof_style::popup_motion::PresentationKind),
    /// Opens the page of that kind of popup.
    OpenInPopup(loof_style::popup_motion::PresentationKind),
}

/// An action of the tooltip: a verb and what it does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkAction {
    /// `Reset to all docks`.
    pub label: String,
    pub act: MarkAct,
}

/// What a note is about, as data: the row window ([`crate::row_window`]) builds its blocks from it
/// and never reads a sentence back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum NoteFacts {
    /// A note that carries no data of its own (a link, a change not saved yet).
    #[default]
    None,
    /// The value set here ([`own_note`]): `me` holds it, `parent` is what it would follow, worth
    /// `parent_value`.
    Own {
        me: String,
        parent: String,
        parent_value: Option<String>,
    },
    /// A more precise one that keeps its own value ([`kept_note_with`]): `holder` by its name on the
    /// screen, `value` what it keeps (empty when a row of several settings has no single reading).
    Kept { holder: String, value: String },
}

/// One paragraph of the tooltip, with its actions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkNote {
    /// What the note is about, as data.
    pub facts: NoteFacts,
    /// The sentence that says why the mark is there: `main_dock has its own value for this setting.`
    pub lead: String,
    /// What follows it, in plain weight: `Value of all docks: 110 px.`
    pub rest: String,
    pub actions: Vec<MarkAction>,
}

impl MarkNote {
    /// The note as one sentence, for a screen reader and for the tests.
    pub fn text(&self) -> String {
        if self.rest.is_empty() {
            self.lead.clone()
        } else {
            format!("{} {}", self.lead, self.rest)
        }
    }
}

/// The mark of a row and what its tooltip says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InheritMark {
    pub kind: MarkKind,
    /// The note of the value set here first, then one per holder.
    pub notes: Vec<MarkNote>,
}

impl InheritMark {
    /// The mark of a row from its notes: the dot when the value is set here, the ring when only
    /// others keep theirs, nothing when the row follows and reaches everyone.
    pub fn of(own: Option<MarkNote>, kept: Vec<MarkNote>) -> Option<Self> {
        let kind = match (&own, kept.is_empty()) {
            (Some(_), _) => MarkKind::Own,
            (None, false) => MarkKind::Kept,
            (None, true) => return None,
        };
        Some(Self {
            kind,
            notes: own.into_iter().chain(kept).collect(),
        })
    }

    /// Every action of the tooltip, in the order of its notes: what the one row of actions under
    /// the notes offers (`Reset to all docks`, `Open in main_dock`, `Undo`).
    pub fn actions(&self) -> impl Iterator<Item = &MarkAction> {
        self.notes.iter().flat_map(|note| &note.actions)
    }

    /// What a screen reader says of the mark itself.
    pub fn label(&self) -> &'static str {
        match self.kind {
            MarkKind::Own => "Has its own value",
            MarkKind::Kept => "Another one has its own value",
            MarkKind::Linked => "Follows another setting",
            MarkKind::Unlinked => "No longer follows another setting",
        }
    }
}

/// The note of a value set here: `me` is the place the page writes (`main_dock`), `parent` the one
/// it would follow (`all docks`), `parent_value` what it would then be worth. Its action is a verb
/// with the parent's name, as every link that takes a value back: `Use the value
/// of all docks`, `Use the value of the Theme`.
pub fn own_note(me: &str, parent: &str, parent_value: Option<&str>) -> MarkNote {
    MarkNote {
        facts: NoteFacts::Own {
            me: me.to_owned(),
            parent: parent.to_owned(),
            parent_value: parent_value
                .filter(|value| !value.is_empty())
                .map(str::to_owned),
        },
        lead: format!("{me} has its own value for this setting."),
        rest: parent_value
            .filter(|value| !value.is_empty())
            .map(|value| format!("Value of {parent}: {value}."))
            .unwrap_or_default(),
        actions: vec![MarkAction {
            label: use_value_of(parent),
            act: MarkAct::UseParent,
        }],
    }
}

/// The action that removes the value written here, so that the row takes its parent's again: one
/// wording for every return to what is inherited, `Use the
/// value of all docks`, `Use the value of the Theme`, `Use the value of gloof's default`. A change
/// not saved yet is taken back by `Undo`.
pub fn use_value_of(parent: &str) -> String {
    format!("{USE_VALUE_OF}{parent}")
}

/// The words before the parent's name in [`use_value_of`].
pub const USE_VALUE_OF: &str = "Use the value of ";

/// The parent of all of a kind: what gloof ships.
pub const GLOOF_DEFAULT: &str = "gloof's default";

/// The note of a more precise one that keeps its own value: `title` is its name on the screen,
/// `value` what it keeps.
pub fn kept_note(holder: Holder, title: &str, value: &str) -> MarkNote {
    kept_note_with(
        title,
        value,
        MarkAct::MakeUse(holder.clone()),
        MarkAct::OpenIn(holder),
    )
}

/// [`kept_note`] for any holder: `make` and `open` are what its two actions do.
pub fn kept_note_with(title: &str, value: &str, make: MarkAct, open: MarkAct) -> MarkNote {
    let lead = if value.is_empty() {
        format!("{title} has its own value for this setting.")
    } else {
        format!("{title} has its own value for this setting:")
    };
    let rest = if value.is_empty() {
        "A change here does not reach it.".to_owned()
    } else {
        format!("{value}. A change here does not reach it.")
    };
    MarkNote {
        facts: NoteFacts::Kept {
            holder: title.to_owned(),
            value: value.to_owned(),
        },
        lead,
        rest,
        actions: vec![
            MarkAction {
                label: format!("Make {title} use this value"),
                act: make,
            },
            MarkAction {
                label: format!("Open in {title}"),
                act: open,
            },
        ],
    }
}

/// The Bars or the Docks that keep their own value of a configuration row, by its key: what the
/// page of all of a kind marks with the ring.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ConfigKeepers {
    by_key: HashMap<String, Vec<(Holder, String, String)>>,
}

impl ConfigKeepers {
    /// The instances of `kind` that hold a value of their own, row by row, in the order of the
    /// configuration. The rows that only exist per object (the edge, the screen) are no difference.
    pub fn of(model: &SettingsModel, kind: ObjectKind) -> Self {
        let config = model.config().draft();
        let mut by_key: HashMap<String, Vec<(Holder, String, String)>> = HashMap::new();
        for name in model.instance_names_of(kind) {
            let title = model.object_title(kind, &name);
            for field in objects::instance_fields(model.registry(), config, kind, &name) {
                if !field.inherits || !crate::object_page::row_changed(&field) {
                    continue;
                }
                let value = field
                    .explicit
                    .as_ref()
                    .map(|value| field.display(value))
                    .unwrap_or_default();
                by_key.entry(field.key.clone()).or_default().push((
                    Holder {
                        kind,
                        name: name.clone(),
                    },
                    title.clone(),
                    value,
                ));
            }
        }
        Self { by_key }
    }

    /// The Bars or Docks (`kind`) where a placed module of `module_type` keeps its own value, row by
    /// row, one holder per object: what the page of a placed module marks with the ring on `All docks`
    /// or `All bars`. An object that places the module several times is one holder; its
    /// value is that of the first occurrence that keeps one.
    pub fn of_module(model: &SettingsModel, kind: ObjectKind, module_type: &str) -> Self {
        let config = model.config().draft();
        let mut by_key: HashMap<String, Vec<(Holder, String, String)>> = HashMap::new();
        for name in model.instance_names_of(kind) {
            let title = model.object_title(kind, &name);
            let mut seen: Vec<String> = Vec::new();
            for zone in objects::Zone::ALL {
                for occurrence in objects::occurrences(config, kind, &name, zone) {
                    if occurrence.module_type != module_type {
                        continue;
                    }
                    for field in objects::module_fields(
                        model.registry(),
                        model.config_schema(),
                        config,
                        module_type,
                        Some(&occurrence.options),
                        Some(kind),
                    ) {
                        if !field.inherits
                            || !crate::object_page::row_changed(&field)
                            || seen.contains(&field.key)
                        {
                            continue;
                        }
                        let value = field
                            .explicit
                            .as_ref()
                            .map(|value| field.display(value))
                            .unwrap_or_default();
                        seen.push(field.key.clone());
                        by_key.entry(field.key.clone()).or_default().push((
                            Holder {
                                kind,
                                name: name.clone(),
                            },
                            title.clone(),
                            value,
                        ));
                    }
                }
            }
        }
        Self { by_key }
    }

    /// The notes of the holders of the row `key`.
    pub fn notes(&self, key: &str) -> Vec<MarkNote> {
        self.by_key
            .get(key)
            .into_iter()
            .flatten()
            .map(|(holder, title, value)| kept_note(holder.clone(), title, value))
            .collect()
    }

    /// Whether any row of `keys` has a holder: what a section title reads.
    pub fn any<'a>(&self, keys: impl IntoIterator<Item = &'a str>) -> bool {
        keys.into_iter().any(|key| self.by_key.contains_key(key))
    }
}

/// The Theme keys the row `row` stands for: the three settings of the line `Veil`, else its own.
pub fn row_keys(row: &RowModel) -> Vec<String> {
    match &row.veil {
        Some(veil) => vec![
            veil.color.clone(),
            veil.strength.clone(),
            veil.depth.clone(),
        ],
        None => vec![row.key.clone()],
    }
}

/// The display of the value a row inherits.
fn inherited_text(field: &Field) -> Option<String> {
    field
        .inherited
        .as_ref()
        .map(|value: &Value| field.display(value))
}

impl SettingsModel {
    /// The holders of the rows the place `target` writes: the instances of the kind on the page of
    /// all of a kind, the objects of the kind that keep their own value of a module on the page of
    /// that module for all of them, nobody anywhere else.
    pub fn config_keepers(&self, target: &Target) -> ConfigKeepers {
        match target {
            Target::TypeDefaults(kind) => ConfigKeepers::of(self, *kind),
            Target::KindModuleDefaults { kind, module_type } => {
                ConfigKeepers::of_module(self, *kind, module_type)
            }
            _ => ConfigKeepers::default(),
        }
    }

    /// The placed modules of `module_type` in `holder` that keep their own value of the row `key`,
    /// in the order of the zones: where `Make … use this value` removes it, and where `Open in …`
    /// goes (the first).
    pub fn module_keepers_in(&self, holder: &Holder, module_type: &str, key: &str) -> Vec<Target> {
        let config = self.config().draft();
        let mut places = Vec::new();
        for zone in objects::Zone::ALL {
            for occurrence in objects::occurrences(config, holder.kind, &holder.name, zone) {
                if occurrence.module_type != module_type || !occurrence.options.contains_key(key) {
                    continue;
                }
                places.push(Target::Occurrence {
                    kind: holder.kind,
                    name: holder.name.clone(),
                    zone,
                    index: occurrence.index,
                });
            }
        }
        places
    }

    /// The mark of the configuration row `field` at the place `target`: the dot when the place
    /// holds a value of its own that differs from what it would follow, the ring when `keepers`
    /// names more precise ones that keep theirs. `None` for a row that follows and reaches everyone.
    pub fn config_mark(
        &self,
        target: &Target,
        field: &Field,
        keepers: &ConfigKeepers,
    ) -> Option<InheritMark> {
        let own = (field.inherits && field.differs_from_inherited())
            .then(|| match target {
                Target::Instance(kind, name) => Some(own_note(
                    &self.object_title(*kind, name),
                    &kind.all_words().to_lowercase(),
                    inherited_text(field).as_deref(),
                )),
                Target::Occurrence { kind, name, .. } => Some(own_note(
                    &format!("This module in {}", self.object_title(*kind, name)),
                    &kind.all_words().to_lowercase(),
                    inherited_text(field).as_deref(),
                )),
                Target::TypeDefaults(_)
                | Target::ModuleDefaults(_)
                | Target::KindModuleDefaults { .. } => None,
            })
            .flatten();
        InheritMark::of(own, keepers.notes(&field.key))
    }

    /// The Bars or the Docks whose own appearance writes one of the Theme keys `keys` (the keys a
    /// row stands for: one, or the members of a composed row): one note each, in the order of the
    /// configuration. What the page of all of a kind marks with the ring. The note gives the value
    /// only when the row is one key: several values in a row have no single reading.
    pub fn theme_keepers(&self, kind: ObjectKind, keys: &[String]) -> Vec<MarkNote> {
        self.theme_keepers_of(kind, keys, None)
    }

    /// [`Self::theme_keepers`], for the objects where a module of `module_type` is placed only when
    /// one is named: what the page of a placed module marks with the ring at `All docks` / `All
    /// bars`. The Dock that does not place the module cannot keep a look of it.
    fn theme_keepers_of(
        &self,
        kind: ObjectKind,
        keys: &[String],
        module_type: Option<&str>,
    ) -> Vec<MarkNote> {
        self.instance_names_of(kind)
            .into_iter()
            .filter(|name| {
                module_type.is_none_or(|module_type| {
                    self.first_place_of(kind, name, module_type).is_some()
                })
            })
            .filter_map(|name| {
                let layer = self.own_layer(&Host::new(kind, name.clone()))?;
                let values = self.layer_values(&layer);
                let held: Vec<&String> = keys.iter().filter_map(|key| values.get(key)).collect();
                let first = held.first()?;
                // Read as the row's own control reads it (`70 %`, not `0.7`).
                let value = if keys.len() == 1 {
                    self.read_kept(&keys[0], first)
                } else {
                    String::new()
                };
                let title = self.object_title(kind, &name);
                Some(kept_note(Holder { kind, name }, &title, &value))
            })
            .collect()
    }

    /// The Bars and the Docks that do not follow the Theme rows `keys` on the page of the Theme:
    /// one note each, the Bars first, in the order of the configuration.
    ///
    /// - A setting of the object that follows a row by a link of the registry
    ///   (`dock.background.material` is `{shell.background.material}`) and holds another value: in
    ///   the Theme, all of the kind keep it (`All docks`); in the own appearance of one, that one.
    ///   A value equal to the row's is no difference, and keeps no ring.
    /// - A row of the object itself (`dock.thickness`, in `All settings` of the Theme): the objects
    ///   whose own appearance writes it, as on the page of all of the kind ([`Self::theme_keepers`]).
    ///
    /// The cost is one lookup in the registry's heirs per key, then one in the Theme and one in the
    /// own appearance of each object, per row: what [`Self::theme_keepers`] costs on the page of
    /// all of a kind.
    pub fn theme_page_keepers(&self, keys: &[String]) -> Vec<MarkNote> {
        let mut notes = Vec::new();
        for kind in [ObjectKind::StatusBar, ObjectKind::Dock] {
            let linked = self.linked_keys(kind, keys);
            if !linked.is_empty() {
                let theme = self.theme().values();
                notes.extend(self.link_note(kind, None, &linked, theme, keys.len()));
                for name in self.instance_names_of(kind) {
                    let Some(layer) = self.own_layer(&Host::new(kind, name.clone())) else {
                        continue;
                    };
                    let values = self.layer_values(&layer);
                    notes.extend(self.link_note(kind, Some(name), &linked, values, keys.len()));
                }
            }
            let node = format!("{}.", kind.theme_node());
            if keys.iter().any(|key| key.starts_with(&node)) {
                notes.extend(self.theme_keepers(kind, keys));
            }
        }
        notes
    }

    /// The keys of the objects of `kind` that follow one of `keys` by a link of the registry, in
    /// its order: `dock.background.material` for `shell.background.material`. The setting of a
    /// module in the object (`dock.modules.applications.…`) is the module's, not the object's; what
    /// the object sets for all its modules (`dock.modules.common.…`) is the object's.
    fn linked_keys(&self, kind: ObjectKind, keys: &[String]) -> Vec<String> {
        let node = format!("{}.", kind.theme_node());
        let modules = format!("{node}modules.");
        let common = format!("{node}modules.common.");
        let registry = self.registry();
        keys.iter()
            .flat_map(|key| registry.heirs_of(key))
            .filter(|heir| {
                heir.starts_with(&node)
                    && (!heir.starts_with(&modules) || heir.starts_with(&common))
                    && registry.param(heir).is_some()
            })
            .cloned()
            .collect()
    }

    /// The note of `kind` (all of it when `name` is `None`, else that object) whose `values` hold
    /// one of the `linked` keys with another value than the row it follows. `rows` is how many keys
    /// the row stands for: the note gives the value only for a row of one key held once.
    fn link_note(
        &self,
        kind: ObjectKind,
        name: Option<String>,
        linked: &[String],
        values: &crate::engine::Values,
        rows: usize,
    ) -> Option<MarkNote> {
        let held: Vec<(&String, &String)> = linked
            .iter()
            .filter_map(|key| values.get(key).map(|value| (key, value)))
            .filter(|(key, value)| self.keeps_another(key, value))
            .collect();
        let (_, first) = held.first()?;
        let value = if rows == 1 && held.len() == 1 {
            self.read_kept(held[0].0, first)
        } else {
            String::new()
        };
        let title = match &name {
            Some(name) => self.object_title(kind, name),
            None => kind.all_words(),
        };
        let holder = LinkHolder {
            kind,
            name,
            keys: held.iter().map(|(key, _)| (*key).clone()).collect(),
        };
        Some(kept_note_with(
            &title,
            &value,
            MarkAct::MakeUseLink(holder.clone()),
            MarkAct::OpenInLink(holder),
        ))
    }

    /// The value `raw` written at `key`, in words as the row's control shows it.
    fn read_kept(&self, key: &str, raw: &str) -> String {
        crate::theme_editor::look::read_value(self.registry(), self.theme().values(), key, raw).text
    }

    /// Whether `raw`, written at the key `key` that follows a setting of the Theme by a link, gives
    /// another value than that setting: a link written back, or the same value, is no difference.
    fn keeps_another(&self, key: &str, raw: &str) -> bool {
        let registry = self.registry();
        let Some(followed) = registry.inherits_from(key) else {
            return true;
        };
        let theme = self.theme().values();
        let resolve = |id: &str| crate::engine::effective_value_of(registry, theme, id).ok();
        let held = match crate::registry::pure_alias(raw.trim()) {
            Some(target) if target == followed => return false,
            Some(target) => resolve(target),
            None => Some(raw.to_owned()),
        };
        match (held, resolve(followed)) {
            (Some(held), Some(row)) => !held.trim().eq_ignore_ascii_case(row.trim()),
            _ => true,
        }
    }

    /// Removes the value `holder` keeps instead of following the Theme page, as an unsaved change:
    /// in the Theme for all of the kind, in its own appearance for one object. `false` when nothing
    /// was removed.
    ///
    /// In the Theme the key is taken out, whatever the Theme ships: a reset to what it ships would
    /// write the same value back where the shipped Theme is the one that sets it (Dark 11 Glassy
    /// gives all the Bars their own background color), and the row would never follow.
    pub fn theme_make_use_link(&mut self, holder: &LinkHolder) -> bool {
        let layer = match &holder.name {
            None => {
                if self.open_base().is_err() {
                    return false;
                }
                let mut values = self.theme().values().clone();
                let before = values.len();
                for key in &holder.keys {
                    values.remove(key);
                }
                let removed = values.len() != before;
                if removed {
                    self.theme_mut().set_values(values);
                }
                return removed;
            }
            Some(name) => {
                let Some(layer) = self.own_layer(&Host::new(holder.kind, name.clone())) else {
                    return false;
                };
                Some(layer)
            }
        };
        let mut removed = false;
        for key in &holder.keys {
            removed |= self.reset_layer_value(layer.as_deref(), key).is_ok();
        }
        removed
    }

    /// Where `Open in …` leads for `holder`: the page of that object, written for it alone, or the
    /// page of all of the kind.
    pub fn link_place_of(&self, holder: &LinkHolder) -> Selection {
        match &holder.name {
            Some(name) => Selection::new(Object::instance(holder.kind, name.clone())).designated(),
            None => Selection::new(Object::Type { kind: holder.kind }),
        }
    }

    /// The mark of the Theme row `row` on the page of a Bar or a Dock (`selection`): the dot when
    /// the page writes this object and its own appearance holds the row, the ring when the page
    /// writes all of the kind and some of them hold it. On the page of the Theme, the ring alone
    /// ([`Self::theme_page_keepers`]). `None` on any other page: its rows keep their own words
    /// until their turn (the popups, `All modules`, a module type, an Effect).
    ///
    /// `keys` are the keys the row stands for ([`row_keys`], or the members the view knows of a
    /// composed row).
    ///
    /// A module placed in an object says it the same way, on the ladder of its object: the dot when
    /// the own appearance of its object writes the row, the ring at `All docks`
    /// where a Dock that places the module keeps its own value.
    pub fn theme_mark(
        &self,
        selection: &Selection,
        row: &RowModel,
        keys: &[String],
    ) -> Option<InheritMark> {
        let parent_value = row
            .broken
            .as_ref()
            .filter(|link| link.level.is_some())
            .map(|link| link.gives.as_str());
        self.theme_mark_of(selection, row.in_layer, parent_value, keys)
    }

    /// The mark of the line that stands for the Theme keys `keys` without being a row (the `Icons`
    /// line of a module): the page's own appearance holds one of them, or it does not.
    /// `parent_value` is what the line would be worth without its own value, in words.
    pub fn keys_mark(
        &self,
        selection: &Selection,
        keys: &[String],
        parent_value: Option<&str>,
    ) -> Option<InheritMark> {
        let held = self.layer_mode(selection).is_some_and(|mode| {
            let values = self.layer_values(&mode.id);
            keys.iter().any(|key| values.contains_key(key))
        });
        self.theme_mark_of(selection, held, parent_value, keys)
    }

    /// [`Self::theme_mark`] for a line whose own appearance holds the keys (`own`) or not.
    fn theme_mark_of(
        &self,
        selection: &Selection,
        own: bool,
        parent_value: Option<&str>,
        keys: &[String],
    ) -> Option<InheritMark> {
        // The page of the Theme is the top of every ladder: every value is set there, so no row
        // wears the dot; the ring says who does not follow it.
        if matches!(selection.object(), Object::Root) {
            return InheritMark::of(None, self.theme_page_keepers(keys));
        }
        let (kind, name, module) = match selection.object() {
            Object::Instance { kind, name } => (*kind, Some(name), None),
            Object::Type { kind } => (*kind, None, None),
            Object::Module {
                kind,
                instance,
                module_type,
                ..
            } => (*kind, Some(instance), Some(module_type.as_str())),
            _ => return None,
        };
        if let (Some(name), Some(mode)) = (name, self.layer_mode(selection)) {
            let title = self.object_title(kind, name);
            let own = own.then(|| {
                // A module's row whose value the object itself gives (`bar.app-icons.tint`) names
                // the object when its own appearance holds that value: it is what the row takes back.
                let object_value =
                    module
                        .and_then(|_| self.object_alias(kind, keys))
                        .and_then(|target| {
                            let raw = self.layer_values(&mode.id).get(&target).cloned()?;
                            Some(self.read_kept(&target, &raw))
                        });
                match object_value {
                    Some(value) => own_note(&title, &title, Some(&value)),
                    None => own_note(&title, &kind.all_words().to_lowercase(), parent_value),
                }
            });
            // The modules of this object that keep their own value say it on its page.
            let kept = match module {
                None => self.module_keepers(kind, Some(name), keys),
                Some(_) => Vec::new(),
            };
            return InheritMark::of(own, kept);
        }
        if module.is_some() && self.needs_own_layer(selection) {
            // `This dock only`, before anything is written for it: nothing is set here yet.
            return None;
        }
        let mut kept = self.theme_keepers_of(kind, keys, module);
        let mut own_here = None;
        match module {
            None => {
                kept.extend(self.module_keepers(kind, None, keys));
                own_here = self.link_own_note(kind, keys);
            }
            Some(module_type) => {
                // All the Docks, a module placed in one: its value for all of them, when it sets one
                // of its own instead of following the object's.
                if let Some(target) = self.object_alias(kind, keys)
                    && keys
                        .iter()
                        .any(|key| self.theme().values().contains_key(key))
                {
                    let object = format!("the {}", kind.singular().to_lowercase());
                    let value = self
                        .look_input()
                        .effective(&target)
                        .map(|raw| self.read_kept(&target, &raw));
                    own_here = Some(own_note(
                        &format!(
                            "{} in {}",
                            self.module_label(module_type),
                            kind.all_words().to_lowercase()
                        ),
                        &object,
                        value.as_deref(),
                    ));
                }
            }
        }
        InheritMark::of(own_here, kept)
    }

    /// The note of the page of all of a kind (`All bars`) whose row stands for keys the Theme holds
    /// with another value than the row they follow by a link of the registry
    /// (`bar.background.color` follows `{shell.background.color}`, and the Theme writes `#60cdff00`):
    /// the dot, whose action `Reset to the Theme` takes the keys out of the Theme (the view
    /// removes them, and never resets them to what the shipped Theme writes). `None` when
    /// every key follows or none is held.
    fn link_own_note(&self, kind: ObjectKind, keys: &[String]) -> Option<MarkNote> {
        let theme = self.theme().values();
        let held: Vec<&String> = self
            .linked_object_keys(kind, keys)
            .into_iter()
            .filter(|key| {
                theme
                    .get(*key)
                    .is_some_and(|value| self.keeps_another(key, value))
            })
            .collect();
        let first = held.first()?;
        // The value of the Theme row the key follows, given for a row of one key.
        let value = match (keys, self.registry().inherits_from(first)) {
            ([_], Some(followed)) => {
                crate::engine::effective_value_of(self.registry(), theme, followed)
                    .ok()
                    .map(|raw| self.read_kept(followed, &raw))
            }
            _ => None,
        };
        Some(own_note(&kind.all_words(), "the Theme", value.as_deref()))
    }

    /// The keys of `keys` that belong to the object `kind` itself and follow a setting by a link of
    /// the registry: what the object sets for all its modules (`bar.modules.common.…`) counts, the
    /// setting of one module does not.
    fn linked_object_keys<'a>(&self, kind: ObjectKind, keys: &'a [String]) -> Vec<&'a String> {
        let node = format!("{}.", kind.theme_node());
        let modules = format!("{node}modules.");
        let common = format!("{node}modules.common.");
        keys.iter()
            .filter(|key| {
                key.starts_with(&node)
                    && (!key.starts_with(&modules) || key.starts_with(&common))
                    && self.registry().param(key).is_some()
                    && self.registry().inherits_from(key).is_some()
            })
            .collect()
    }

    /// The key of the object that the single key `keys` takes its value from while it holds none: the
    /// registry default of a module's setting (`bar.modules.tray.icons.tint`) that is one reference to a
    /// setting of the object (`bar.app-icons.tint`).
    fn object_alias(&self, kind: ObjectKind, keys: &[String]) -> Option<String> {
        let [key] = keys else {
            return None;
        };
        let default = self.registry().param(key)?.default.trim();
        let target = default.strip_prefix('{')?.strip_suffix('}')?;
        target
            .starts_with(&format!("{}.", kind.theme_node()))
            .then(|| target.to_owned())
    }

    /// The modules that keep their own value of the settings of an object (`keys`, the row of the
    /// object's page): the registry settings of a module whose default is one of them, written. At
    /// `All docks` (`instance` is `None`) it is the Theme that holds it; on a Dock, the Theme or its own
    /// appearance. One note each, in the order of the registry.
    pub fn module_keepers(
        &self,
        kind: ObjectKind,
        instance: Option<&str>,
        keys: &[String],
    ) -> Vec<MarkNote> {
        let object = kind.theme_node();
        let layer = instance
            .and_then(|name| self.own_layer(&Host::new(kind, name.to_owned())))
            .map(|layer| self.layer_values(&layer).clone());
        let mut found: Vec<(String, Vec<String>)> = Vec::new();
        for key in keys {
            let alias = format!("{{{key}}}");
            for param in self.registry().params() {
                if param.default.trim() != alias
                    || param.object.as_deref().is_some_and(|own| own != object)
                {
                    continue;
                }
                let rest = param
                    .id
                    .strip_prefix(&format!("{object}."))
                    .unwrap_or(&param.id);
                let Some(segment) = rest
                    .strip_prefix("modules.")
                    .and_then(|rest| rest.split('.').next())
                else {
                    continue;
                };
                match found.iter_mut().find(|(known, _)| known == segment) {
                    Some((_, held)) => held.push(param.id.clone()),
                    None => found.push((segment.to_owned(), vec![param.id.clone()])),
                }
            }
        }
        let theme = self.theme().values();
        found
            .into_iter()
            .filter_map(|(segment, variations)| {
                let module_type = crate::carve::config_module_type(&segment).to_owned();
                let holder_name = match instance {
                    Some(name) => self
                        .first_place_of(kind, name, &module_type)
                        .map(|_| name.to_owned())?,
                    None => self
                        .instance_names_of(kind)
                        .into_iter()
                        .find(|name| self.first_place_of(kind, name, &module_type).is_some())?,
                };
                // A value that is the module's own default, the link to its object, follows it: the
                // object's appearance writes it when the module follows that object alone again.
                let held_in = |values: &crate::engine::Values| -> Vec<String> {
                    variations
                        .iter()
                        .filter(|key| {
                            values.get(*key).is_some_and(|raw| {
                                self.registry()
                                    .param(key)
                                    .is_none_or(|param| param.default.trim() != raw.trim())
                            })
                        })
                        .cloned()
                        .collect()
                };
                let following = |values: &crate::engine::Values, key: &String| {
                    values.get(key).is_some_and(|raw| {
                        self.registry()
                            .param(key)
                            .is_some_and(|param| param.default.trim() == raw.trim())
                    })
                };
                let (at, held) = match layer.as_ref().map(held_in).filter(|held| !held.is_empty()) {
                    Some(held) => (Spot::Layer, held),
                    None => {
                        let held: Vec<String> = held_in(theme)
                            .into_iter()
                            .filter(|key| {
                                !layer.as_ref().is_some_and(|layer| following(layer, key))
                            })
                            .collect();
                        let at = if instance.is_some() {
                            Spot::ThemeHere
                        } else {
                            Spot::Theme
                        };
                        (at, held)
                    }
                };
                let first = held.first()?;
                let values = if at == Spot::Layer {
                    layer.as_ref()?
                } else {
                    theme
                };
                let value = if keys.len() == 1 && held.len() == 1 {
                    values.get(first).map_or("", String::as_str)
                } else {
                    ""
                };
                let holder = ModuleHolder {
                    holder: Holder {
                        kind,
                        name: holder_name,
                    },
                    module_type,
                    keys: held.clone(),
                    at,
                };
                Some(kept_note_with(
                    &self.module_label(&holder.module_type),
                    value,
                    MarkAct::MakeUseModule(holder.clone()),
                    MarkAct::OpenInModule(holder),
                ))
            })
            .collect()
    }

    /// Removes the value a module keeps, as an unsaved change: it follows its object again. `false`
    /// when nothing was removed. Kept by the Theme and asked from the page of one object, the module
    /// follows that object alone: its own appearance links the module back to it, the other objects
    /// of the kind keep the Theme's value.
    pub fn theme_make_use_module(&mut self, holder: &ModuleHolder) -> bool {
        let layer = match holder.at {
            Spot::Theme => None,
            Spot::ThemeHere => return self.follow_object_here(holder),
            Spot::Layer => {
                let Some(layer) =
                    self.own_layer(&Host::new(holder.holder.kind, holder.holder.name.clone()))
                else {
                    return false;
                };
                Some(layer)
            }
        };
        let mut removed = false;
        for key in &holder.keys {
            removed |= self.reset_layer_value(layer.as_deref(), key).is_ok();
        }
        removed
    }

    /// [`Self::theme_make_use_module`] for [`Spot::ThemeHere`]: each key the Theme holds gets, in the
    /// holder's own appearance, the module's default, which is the link to its object.
    fn follow_object_here(&mut self, holder: &ModuleHolder) -> bool {
        let Some(layer) =
            self.own_layer(&Host::new(holder.holder.kind, holder.holder.name.clone()))
        else {
            return false;
        };
        let doc = crate::theme_editor::look::DocKey::Layer(layer);
        let mut written = false;
        for key in &holder.keys {
            let Some(link) = self
                .registry()
                .param(key)
                .map(|param| param.default.clone())
            else {
                continue;
            };
            written |= self.write_look(&doc, key, link.trim()).is_ok();
        }
        written
    }

    /// Where `Open in <module>` leads: the module placed in the holder's object, on the page that
    /// writes where it keeps its value (this object only, or all of the kind).
    pub fn module_place_of(&self, holder: &ModuleHolder) -> Option<Selection> {
        let place =
            self.first_place_of(holder.holder.kind, &holder.holder.name, &holder.module_type)?;
        Some(match holder.at {
            Spot::Layer => place,
            Spot::Theme | Spot::ThemeHere => Selection::new(place.object().clone()),
        })
    }

    /// The first place of a module of `module_type` in the object `name` of `kind`, in the order of
    /// the zones: where `Open in …` leads for a Theme row of a placed module.
    pub fn first_place_of(
        &self,
        kind: ObjectKind,
        name: &str,
        module_type: &str,
    ) -> Option<Selection> {
        let config = self.config().draft();
        objects::Zone::ALL.iter().find_map(|zone| {
            objects::occurrences(config, kind, name, *zone)
                .into_iter()
                .find(|occurrence| occurrence.module_type == module_type)
                .map(|occurrence| {
                    Selection::new(Object::module(
                        kind,
                        name,
                        *zone,
                        occurrence.index,
                        module_type,
                    ))
                    .designated()
                })
        })
    }

    /// Removes the Theme keys `keys` from the own appearance of `holder`, as an unsaved change: it
    /// uses the value of all of its kind again. `false` when nothing was removed.
    pub fn theme_make_use(&mut self, holder: &Holder, keys: &[String]) -> bool {
        let Some(layer) = self.own_layer(&Host::new(holder.kind, holder.name.clone())) else {
            return false;
        };
        let held: Vec<&String> = keys
            .iter()
            .filter(|key| self.layer_values(&layer).contains_key(*key))
            .collect();
        let mut removed = false;
        for key in held {
            removed |= self.reset_layer_value(Some(&layer), key).is_ok();
        }
        removed
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::state::Snapshot;

    const DOCK: ObjectKind = ObjectKind::Dock;

    fn model() -> SettingsModel {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/registry.json");
        let registry = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let mut model = SettingsModel::new();
        model
            .adopt_snapshot(&Snapshot {
                revision: "sha256:config".to_owned(),
                config: json!({
                    "defaults": { "dock": { "thickness": 96 } },
                    "surface": [
                        { "type": "dock", "name": "main_dock", "edge": "bottom", "thickness": 120.0 },
                        { "type": "dock", "name": "side_dock", "edge": "left" }
                    ]
                }),
                registry,
                appearance: json!({ "available": false }),
                effects: json!({ "available": false }),
            })
            .expect("valid snapshot");
        model
    }

    fn field(model: &SettingsModel, target: &Target, key: &str) -> Field {
        crate::options::field_in(
            model.registry(),
            model.config_schema(),
            model.config().draft(),
            target,
            key,
        )
        .expect("the row exists")
    }

    #[test]
    fn a_value_set_on_a_dock_wears_the_dot_and_offers_the_value_of_all_docks() {
        let model = model();
        let target = Target::Instance(DOCK, "main_dock".into());
        let keepers = model.config_keepers(&target);
        let mark = model
            .config_mark(&target, &field(&model, &target, "thickness"), &keepers)
            .expect("a mark");
        assert_eq!(mark.kind, MarkKind::Own);
        assert_eq!(mark.notes.len(), 1);
        let title = model.object_title(DOCK, "main_dock");
        assert_eq!(
            mark.notes[0].lead,
            format!("{title} has its own value for this setting.")
        );
        assert!(mark.notes[0].rest.starts_with("Value of all docks: 96"));
        assert_eq!(mark.notes[0].actions[0].label, "Use the value of all docks");
        assert_eq!(mark.notes[0].actions[0].act, MarkAct::UseParent);
    }

    #[test]
    fn a_row_that_follows_has_no_mark() {
        let model = model();
        let target = Target::Instance(DOCK, "side_dock".into());
        let keepers = model.config_keepers(&target);
        assert_eq!(
            model.config_mark(&target, &field(&model, &target, "thickness"), &keepers),
            None
        );
    }

    #[test]
    fn all_docks_wears_the_ring_where_a_dock_keeps_its_own_value() {
        let model = model();
        let target = Target::TypeDefaults(DOCK);
        let keepers = model.config_keepers(&target);
        let mark = model
            .config_mark(&target, &field(&model, &target, "thickness"), &keepers)
            .expect("a mark");
        assert_eq!(mark.kind, MarkKind::Kept);
        let title = model.object_title(DOCK, "main_dock");
        let holder = Holder {
            kind: DOCK,
            name: "main_dock".into(),
        };
        assert_eq!(
            mark.notes[0].lead,
            format!("{title} has its own value for this setting:")
        );
        assert!(
            mark.notes[0]
                .rest
                .ends_with("A change here does not reach it.")
        );
        assert_eq!(
            mark.notes[0]
                .actions
                .iter()
                .map(|action| (action.label.clone(), action.act.clone()))
                .collect::<Vec<_>>(),
            [
                (
                    format!("Make {title} use this value"),
                    MarkAct::MakeUse(holder.clone())
                ),
                (format!("Open in {title}"), MarkAct::OpenIn(holder)),
            ]
        );
        // The edge of a Dock is its place, not a difference: no ring on it.
        assert!(keepers.notes("edge").is_empty());
    }

    fn module_model() -> SettingsModel {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/registry.json");
        let registry = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let mut model = SettingsModel::new();
        model
            .adopt_snapshot(&Snapshot {
                revision: "sha256:config".to_owned(),
                config: json!({
                    "defaults": { "modules": { "applications": { "windows": "this_monitor" } } },
                    "surface": [
                        { "type": "dock", "name": "main_dock", "edge": "bottom",
                          "center": [{ "type": "applications", "windows": "all" }] },
                        { "type": "dock", "name": "side_dock", "edge": "left",
                          "center": ["applications"] }
                    ]
                }),
                registry,
                appearance: json!({ "available": false }),
                effects: json!({ "available": false }),
            })
            .expect("valid snapshot");
        model
    }

    fn in_main_dock() -> Target {
        Target::Occurrence {
            kind: DOCK,
            name: "main_dock".into(),
            zone: crate::objects::Zone::Center,
            index: 0,
        }
    }

    #[test]
    fn all_docks_wears_the_ring_for_the_dock_whose_module_keeps_its_own_value() {
        let mut model = module_model();
        let target = Target::KindModuleDefaults {
            kind: DOCK,
            module_type: "applications".into(),
        };
        let keepers = model.config_keepers(&target);
        let mark = model
            .config_mark(&target, &field(&model, &target, "windows"), &keepers)
            .expect("a mark");
        assert_eq!(mark.kind, MarkKind::Kept);
        // One note, for the Dock that keeps it: the other Dock follows.
        assert_eq!(mark.notes.len(), 1);
        let title = model.object_title(DOCK, "main_dock");
        assert!(
            mark.notes[0].lead.starts_with(&title),
            "{:?}",
            mark.notes[0]
        );
        let holder = Holder {
            kind: DOCK,
            name: "main_dock".into(),
        };
        assert_eq!(
            mark.notes[0].actions[0].act,
            MarkAct::MakeUse(holder.clone())
        );
        assert_eq!(
            mark.notes[0].actions[1].act,
            MarkAct::OpenIn(holder.clone())
        );
        // `Make … use this value` removes the key of the module in that Dock, and the ring goes.
        let places = model.module_keepers_in(&holder, "applications", "windows");
        assert_eq!(places, [in_main_dock()]);
        for place in places {
            model.write_option(&place, "windows", None);
        }
        let keepers = model.config_keepers(&target);
        assert_eq!(
            model.config_mark(&target, &field(&model, &target, "windows"), &keepers),
            None
        );
        assert!(
            model
                .module_keepers_in(&holder, "applications", "windows")
                .is_empty()
        );
    }

    #[test]
    fn a_dock_whose_module_holds_the_value_of_all_the_docks_is_no_keeper() {
        // `main_dock` keeps `all`; once all the Docks say `all` too, nothing differs: no ring.
        let mut model = module_model();
        let target = Target::KindModuleDefaults {
            kind: DOCK,
            module_type: "applications".into(),
        };
        model.write_option(&target, "windows", Some(json!("all")));
        let keepers = model.config_keepers(&target);
        assert_eq!(
            model.config_mark(&target, &field(&model, &target, "windows"), &keepers),
            None
        );
    }

    #[test]
    fn a_placed_module_offers_the_value_of_all_the_docks() {
        let model = module_model();
        let target = in_main_dock();
        let keepers = model.config_keepers(&target);
        let mark = model
            .config_mark(&target, &field(&model, &target, "windows"), &keepers)
            .expect("a mark");
        assert_eq!(mark.kind, MarkKind::Own);
        assert!(mark.notes[0].rest.starts_with("Value of all docks:"));
        assert_eq!(mark.notes[0].actions[0].label, "Use the value of all docks");
        assert_eq!(mark.notes[0].actions[0].act, MarkAct::UseParent);
        // The module of the other Dock follows: no mark.
        let side = Target::Occurrence {
            kind: DOCK,
            name: "side_dock".into(),
            zone: crate::objects::Zone::Center,
            index: 0,
        };
        assert_eq!(
            model.config_mark(&side, &field(&model, &side, "windows"), &keepers),
            None
        );
    }

    /// Two Docks and a Theme open for editing, so that a Dock can have an appearance of its own.
    fn theme_model() -> SettingsModel {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/registry.json");
        let registry = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let mut model = SettingsModel::new();
        model
            .adopt_snapshot(&Snapshot {
                revision: "r".to_owned(),
                config: json!({
                    "surface": [
                        { "type": "dock", "name": "main_dock", "edge": "bottom" },
                        { "type": "dock", "name": "side_dock", "edge": "left" }
                    ]
                }),
                registry,
                appearance: json!({
                    "available": true,
                    "revision": "r",
                    "values": {},
                    "library": {
                        "active_theme": "plain",
                        "active_layers": [],
                        "themes": [{ "id": "plain", "name": "Plain", "kind": "base", "values": {} }],
                        "stack": [],
                        "composed_values": {}
                    }
                }),
                effects: json!({}),
            })
            .expect("valid snapshot");
        model.open_document("plain").expect("the document");
        model
    }

    const MATERIAL: &str = "shell.background.material";
    const DOCK_MATERIAL: &str = "dock.background.material";

    fn theme_page_mark(model: &SettingsModel) -> Option<InheritMark> {
        model.keys_mark(&Selection::new(Object::Root), &[MATERIAL.to_owned()], None)
    }

    fn write_in_main_dock(model: &mut SettingsModel, raw: &str) -> String {
        let id = model.start_layer(&Host::new(DOCK, "main_dock"));
        model
            .write_look(
                &crate::theme_editor::look::DocKey::Layer(id.clone()),
                DOCK_MATERIAL,
                raw,
            )
            .expect("written");
        id
    }

    #[test]
    fn a_row_of_the_theme_page_wears_the_ring_when_a_dock_keeps_another_value() {
        let mut model = theme_model();
        model.set_param_value(MATERIAL, "acrylic").expect("written");
        assert_eq!(theme_page_mark(&model), None, "everyone follows");
        let id = write_in_main_dock(&mut model, "mica");
        let mark = theme_page_mark(&model).expect("a mark");
        // No dot on the page of the Theme: every value is set there.
        assert_eq!(mark.kind, MarkKind::Kept);
        assert_eq!(mark.notes.len(), 1, "{:?}", mark.notes);
        let title = model.object_title(DOCK, "main_dock");
        assert_eq!(
            mark.notes[0].text(),
            format!(
                "{title} has its own value for this setting: Mica. A change here does not reach it."
            )
        );
        let holder = LinkHolder {
            kind: DOCK,
            name: Some("main_dock".into()),
            keys: vec![DOCK_MATERIAL.to_owned()],
        };
        assert_eq!(
            mark.notes[0]
                .actions
                .iter()
                .map(|action| (action.label.clone(), action.act.clone()))
                .collect::<Vec<_>>(),
            [
                (
                    format!("Make {title} use this value"),
                    MarkAct::MakeUseLink(holder.clone())
                ),
                (
                    format!("Open in {title}"),
                    MarkAct::OpenInLink(holder.clone())
                ),
            ]
        );
        assert_eq!(
            model.link_place_of(&holder),
            Selection::new(Object::instance(DOCK, "main_dock")).designated()
        );
        // `Make … use this value` removes the Dock's own value: the ring goes.
        assert!(model.theme_make_use_link(&holder));
        assert!(!model.layer_values(&id).contains_key(DOCK_MATERIAL));
        assert_eq!(theme_page_mark(&model), None);
    }

    #[test]
    fn a_dock_that_keeps_the_value_of_the_theme_page_wears_no_ring() {
        let mut model = theme_model();
        model.set_param_value(MATERIAL, "acrylic").expect("written");
        write_in_main_dock(&mut model, "acrylic");
        assert_eq!(theme_page_mark(&model), None);
        // The link written back is no difference either.
        let mut model = theme_model();
        write_in_main_dock(&mut model, &format!("{{{MATERIAL}}}"));
        assert_eq!(theme_page_mark(&model), None);
    }

    #[test]
    fn all_the_docks_that_keep_another_value_in_the_theme_are_named_together() {
        let mut model = theme_model();
        model.set_param_value(MATERIAL, "acrylic").expect("written");
        model
            .set_param_value(DOCK_MATERIAL, "mica")
            .expect("written");
        let mark = theme_page_mark(&model).expect("a mark");
        assert_eq!(mark.kind, MarkKind::Kept);
        assert_eq!(mark.notes.len(), 1);
        assert!(
            mark.notes[0]
                .lead
                .starts_with("All docks has its own value")
        );
        let holder = LinkHolder {
            kind: DOCK,
            name: None,
            keys: vec![DOCK_MATERIAL.to_owned()],
        };
        assert_eq!(
            mark.notes[0].actions[1].act,
            MarkAct::OpenInLink(holder.clone())
        );
        assert_eq!(
            model.link_place_of(&holder),
            Selection::new(Object::Type { kind: DOCK })
        );
        assert!(model.theme_make_use_link(&holder));
        assert_eq!(theme_page_mark(&model), None);
    }

    fn all_docks_page_mark(model: &SettingsModel) -> Option<InheritMark> {
        model.keys_mark(
            &Selection::new(Object::Type { kind: DOCK }),
            &[DOCK_MATERIAL.to_owned()],
            None,
        )
    }

    /// The page of all the Docks: a key the Theme holds with another value than the row it follows
    /// wears the dot, and `Reset to the Theme` takes the key out of the Theme.
    #[test]
    fn the_page_of_all_docks_wears_the_dot_where_the_theme_holds_another_value() {
        let mut model = theme_model();
        model.set_param_value(MATERIAL, "acrylic").expect("written");
        // Nothing held: the row follows, no mark.
        assert_eq!(all_docks_page_mark(&model), None);
        model
            .set_param_value(DOCK_MATERIAL, "mica")
            .expect("written");
        let mark = all_docks_page_mark(&model).expect("a mark");
        assert_eq!(mark.kind, MarkKind::Own);
        assert_eq!(
            mark.notes[0].text(),
            "All docks has its own value for this setting. Value of the Theme: Acrylic."
        );
        let action = &mark.notes[0].actions[0];
        assert_eq!(action.label, "Use the value of the Theme");
        assert_eq!(action.act, MarkAct::UseParent);
        // The action of the view removes the key from the Theme; the row follows again.
        let mut values = model.theme().values().clone();
        values.remove(DOCK_MATERIAL);
        model.theme_mut().set_values(values);
        assert_eq!(all_docks_page_mark(&model), None);
    }

    #[test]
    fn the_page_of_all_docks_wears_no_dot_where_the_key_follows_the_theme() {
        let mut model = theme_model();
        model.set_param_value(MATERIAL, "acrylic").expect("written");
        // The same value as the row it follows, and the link written back: no difference.
        model
            .set_param_value(DOCK_MATERIAL, "acrylic")
            .expect("written");
        assert_eq!(all_docks_page_mark(&model), None);
        model
            .set_param_value(DOCK_MATERIAL, &format!("{{{MATERIAL}}}"))
            .expect("written");
        assert_eq!(all_docks_page_mark(&model), None);
    }

    /// The Theme a value is written in is the shipped one: the page of all the Docks marks it all the
    /// same, and `Make All docks use this value` of the page of the Theme follows with it.
    #[test]
    fn the_page_of_all_docks_wears_the_dot_where_the_shipped_theme_writes_the_value() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/registry.json");
        let registry = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let values = json!({ MATERIAL: "acrylic", DOCK_MATERIAL: "mica" });
        let mut model = SettingsModel::new();
        model
            .adopt_snapshot(&Snapshot {
                revision: "r".to_owned(),
                config: json!({
                    "surface": [{ "type": "dock", "name": "main_dock", "edge": "bottom" }]
                }),
                registry,
                appearance: json!({
                    "available": true,
                    "revision": "r",
                    "values": {},
                    "library": {
                        "active_theme": "shipped",
                        "active_layers": [],
                        "themes": [{
                            "id": "shipped", "name": "Shipped", "kind": "base",
                            "provenance": { "source": "bundled" },
                            "values": values,
                            "original": { "name": "Shipped", "values": values }
                        }],
                        "stack": [],
                        "composed_values": {}
                    }
                }),
                effects: json!({}),
            })
            .expect("valid snapshot");
        model.open_document("shipped").expect("the document");
        let mark = all_docks_page_mark(&model).expect("a mark");
        assert_eq!(mark.kind, MarkKind::Own);
        assert!(model.theme().values().contains_key(DOCK_MATERIAL));
        // The removal the view makes (`follow_now`) takes the key out, whatever the Theme ships.
        let mut next = model.theme().values().clone();
        next.remove(DOCK_MATERIAL);
        model.theme_mut().set_values(next);
        assert!(!model.theme().values().contains_key(DOCK_MATERIAL));
        assert_eq!(all_docks_page_mark(&model), None);
    }

    /// A shipped Theme that gives all the Docks their own value: `Make All docks use this value`
    /// takes it out, where a reset to what the Theme ships would put the same value back.
    #[test]
    fn make_all_use_this_value_removes_a_value_the_shipped_theme_sets() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/registry.json");
        let registry = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let values = json!({ MATERIAL: "acrylic", DOCK_MATERIAL: "mica" });
        let mut model = SettingsModel::new();
        model
            .adopt_snapshot(&Snapshot {
                revision: "r".to_owned(),
                config: json!({
                    "surface": [{ "type": "dock", "name": "main_dock", "edge": "bottom" }]
                }),
                registry,
                appearance: json!({
                    "available": true,
                    "revision": "r",
                    "values": {},
                    "library": {
                        "active_theme": "shipped",
                        "active_layers": [],
                        "themes": [{
                            "id": "shipped", "name": "Shipped", "kind": "base",
                            "provenance": { "source": "bundled" },
                            "values": values,
                            "original": { "name": "Shipped", "values": values }
                        }],
                        "stack": [],
                        "composed_values": {}
                    }
                }),
                effects: json!({}),
            })
            .expect("valid snapshot");
        model.open_document("shipped").expect("the document");
        let mark = theme_page_mark(&model).expect("a mark");
        assert_eq!(mark.kind, MarkKind::Kept);
        let holder = LinkHolder {
            kind: DOCK,
            name: None,
            keys: vec![DOCK_MATERIAL.to_owned()],
        };
        assert!(model.theme_make_use_link(&holder));
        assert!(!model.theme().values().contains_key(DOCK_MATERIAL));
        assert_eq!(theme_page_mark(&model), None);
        // Nothing left to remove: the action says so.
        assert!(!model.theme_make_use_link(&holder));
    }

    #[test]
    fn a_row_set_here_that_another_keeps_wears_the_dot_alone_and_says_both() {
        let own = own_note("main_dock", "all docks", Some("Off"));
        let kept = kept_note(
            Holder {
                kind: DOCK,
                name: "main_dock".into(),
            },
            "Tray",
            "On",
        );
        let mark = InheritMark::of(Some(own), vec![kept]).unwrap();
        assert_eq!(mark.kind, MarkKind::Own);
        assert_eq!(mark.notes.len(), 2);
        assert_eq!(
            mark.notes[1].text(),
            "Tray has its own value for this setting: On. A change here does not reach it."
        );
        assert_eq!(InheritMark::of(None, Vec::new()), None);
    }
}
