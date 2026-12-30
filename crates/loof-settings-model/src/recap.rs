//! The recap of the single Save: every pending change as a sentence with its scope, each one
//! uncheckable (Carve).
//!
//! Storage plumbing never shows. The configuration, the Theme, the composition and the Effects are
//! four documents for the core, but the user sees objects: a Dock, a Battery, the Launcher, the whole
//! desktop. [`SettingsModel::recap`] reads the drafts and gives one [`RecapItem`] per change,
//! grouped by the object it is about. [`Kept`] is the set of items left checked; [`SaveView::kept`]
//! turns it into a partial save (the baseline plus the checked changes, see
//! [`SettingsModel::build_save_with`]). What stays unchecked stays in its draft, previewed, and
//! dirty: nothing else is needed for "2 left out".
//!
//! Granularity, by what the core accepts as a unit:
//!
//! - configuration: one item per modified path ([`crate::config_diff::diff`]); a zone that only
//!   gained or lost modules is split into one item per module, any other change of a zone is one
//!   item, except that one module taken out of a zone and put into another of the same object is
//!   one move (`Memory moved to the Start zone`); a whole instance is one item and an Effect that
//!   names it requires it;
//! - Theme: one item per modified value, the name, the description, the base and the layers; the
//!   values of one object share a cluster (`Look`, [`RecapItem::cluster`]) that the sheet shows as
//!   one line with a box that checks them all;
//! - layers: one item for the layer itself (created, renamed, removed) and one per modified value,
//!   which requires it;
//! - Effects: one item per assignment, per imported archive and per deleted Effect.
//!
//! An item can require others ([`RecapItem::requires`]): [`Kept`] keeps the closure, so that
//! unchecking a Dock unchecks the Effect that targets it, and checking the Effect checks the Dock.

use std::collections::BTreeSet;

use serde_json::Value;

use crate::carve::{Object, Selection};
use crate::change_lines::{ChangeLine, capitalised, describe_value, lookup, segments};
use crate::config_diff::{self, ZONES, ZoneDelta};
use crate::config_schema::{ConfigParam, ConfigScope};
use crate::cost::Cost;
use crate::drafts::{CompositionChange, ConfigDraft, EffectsDraft, ThemeDraft};
use crate::engine::Values;
use crate::layer_drafts::LayerDrafts;
use crate::nav::ObjectKind;
use crate::objects::{Zone, declaration_parts, inherited_edge};
use crate::state::SettingsModel;
use crate::theme_editor::hierarchy::label_of;
use crate::theme_editor::look::{hex_of, only_phrase, only_words, read_value};

/// The heading and the scope of everything that is not about one object.
pub const DESKTOP: &str = "Whole desktop";

/// The key of the Effects item that stands for a reordering of the assignments alone.
const ORDER_KEY: &str = "#order";

// ---------------------------------------------------------------------------------------------
// Vocabulary
// ---------------------------------------------------------------------------------------------

/// The identity of a change in the recap. Stable across two calls of [`SettingsModel::recap`] as
/// long as the drafts do not move.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RecapId {
    /// A configuration path as [`crate::config_diff::diff`] reports it: `surface[main].thickness`,
    /// `defaults.dock.thickness`, `surface[dock-2]` (a whole instance), `surface[order]`,
    /// `surface[main].center` (a zone that changed otherwise than by modules coming or going).
    Config(String),
    /// A module added to or removed from a zone: the instance, the zone key, the declaration as
    /// JSON text and the rank among equal declarations of the zone.
    Module {
        surface: String,
        zone: String,
        decl: String,
        nth: usize,
    },
    /// One module moved from a zone to another of the same instance: the instance, the declaration
    /// as JSON text, and the zone keys. One item, so one checkbox; unchecking it leaves the module
    /// in the zone it was.
    Move {
        surface: String,
        decl: String,
        from: String,
        to: String,
    },
    /// One option of a module that stays where it is placed: the instance, the zone key, the
    /// rank of the module in the zone and the key of the option. A zone whose modules only changed
    /// their options is told option by option, each a change that can be left out.
    ModuleOption {
        surface: String,
        zone: String,
        index: usize,
        key: String,
    },
    /// One modified value of the Theme, by its key (`palette.primary.500`).
    ThemeValue(String),
    /// A layer itself, by identifier: created, renamed or removed. Its values are
    /// [`RecapId::LayerValue`], which require it.
    Layer(String),
    /// One modified value of a layer, by the identifier of the layer and the key of the value.
    LayerValue {
        layer: String,
        key: String,
    },
    ThemeName,
    ThemeDescription,
    /// The base Theme of the composition.
    Base,
    /// The layers of the composition.
    Layers,
    /// An Effect assignment (added, removed, switched, edited), by Effect id.
    Effect(String),
    /// An imported Effect archive, by Effect id.
    EffectImport(String),
    /// A deleted Effect, by Effect id.
    EffectDelete(String),
    /// The answer to the update of a shipped Theme or layer (`Update`, `Keep mine`, `Go back`), by
    /// Theme id. An answer can write nothing to the draft (`Keep mine`, a Theme not in use, an
    /// update whose every setting stays the user's): it is a change of its own all the same.
    ThemeUpdate(String),
}

/// A change, ready to display.
#[derive(Clone, Debug, PartialEq)]
pub struct RecapItem {
    pub id: RecapId,
    /// "Thickness 110 → 96 px", "Added Network to the Center zone", "Base Theme: Nord → Daylight".
    pub sentence: String,
    /// What the change reaches: "Only this Dock", "All Docks", "Every Battery", "Launcher",
    /// "Whole desktop".
    pub scope: String,
    /// The heading: the object the change is about ("Dock main", "Battery"), never a document.
    pub group: String,
    /// ↻ when saving this change alone restarts the shell, ◐ when the shell applies it live.
    pub cost: Cost,
    /// The items this one cannot be saved without (an Effect and the Dock it targets).
    pub requires: Vec<RecapId>,
    /// The lines behind a sentence that sums several changes up (the retargeted layers of
    /// "Layers: ..."), one each, shown under it.
    pub details: Vec<RecapDetail>,
    /// The value this item changes, with the colour of each side. The sentence is its
    /// sentence; a cluster of values shows these under its own line.
    pub value: Option<RecapDetail>,
    /// The label of the cluster this item belongs to (`Look`): the items of one group that share it
    /// are one line in the sheet, with a box that checks or unchecks them all.
    pub cluster: Option<String>,
    /// The change takes a whole object off the desktop ("Removes Dock dock-main and its 3 modules"):
    /// it comes first in the sheet and reads in `danger`.
    pub removes: bool,
    /// The change is the plumbing of another one and the sheet does not show it: the list of
    /// the layers that only records an own look started here. It is saved or left out with what it
    /// requires, and is counted nowhere.
    pub hidden: bool,
}

/// One value behind a sentence that sums several up: `Accent color: #b853ca → #e8584f`, with the
/// colour each side is painted with when the value is a colour. It reads as a [`ChangeLine`].
#[derive(Clone, Debug, PartialEq)]
pub struct RecapDetail {
    pub line: ChangeLine,
    /// Where the setting stands in its object (`Frame › Border`), which tells two settings of the same
    /// name apart. Empty for a line that is no setting of the Theme, or one with no parent.
    pub path: String,
    /// The colour of the value before, `#rrggbb` or `#rrggbbaa`; `None` for anything but a colour.
    pub before_swatch: Option<String>,
    /// The colour of the value after.
    pub after_swatch: Option<String>,
}

impl RecapDetail {
    /// `Palette › Primary: #b853ca → #e8584f`: the form of a sentence that changes one value, its
    /// path first.
    pub fn sentence(&self) -> String {
        let line = &self.line;
        format!("{}: {} \u{2192} {}", self.name(), line.before, line.after)
    }

    /// The setting with its path: `Frame › Border › Top`.
    pub fn name(&self) -> String {
        if self.path.is_empty() {
            self.line.label.clone()
        } else {
            format!("{} \u{203a} {}", self.path, self.line.label)
        }
    }
}

impl std::ops::Deref for RecapDetail {
    type Target = ChangeLine;

    fn deref(&self) -> &ChangeLine {
        &self.line
    }
}

impl From<ChangeLine> for RecapDetail {
    fn from(line: ChangeLine) -> Self {
        Self {
            line,
            path: String::new(),
            before_swatch: None,
            after_swatch: None,
        }
    }
}

/// Everything pending, as items. Empty when nothing is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Recap {
    pub items: Vec<RecapItem>,
    /// Saving every item restarts the shell.
    pub restart: bool,
}

impl Recap {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn item(&self, id: &RecapId) -> Option<&RecapItem> {
        self.items.iter().find(|item| &item.id == id)
    }

    /// The items by heading, in the order the headings first appear. The headings of objects come
    /// first, [`DESKTOP`] last.
    pub fn groups(&self) -> Vec<(&str, Vec<&RecapItem>)> {
        let mut groups: Vec<(&str, Vec<&RecapItem>)> = Vec::new();
        for item in self.items.iter().filter(|item| !item.hidden) {
            match groups.iter_mut().find(|(group, _)| *group == item.group) {
                Some((_, items)) => items.push(item),
                None => groups.push((item.group.as_str(), vec![item])),
            }
        }
        groups
    }

    /// What the sheet draws under `group`: an item by line, and the items that share a cluster
    /// (two at least) as one line. The rows come in the order of their first item.
    pub fn rows(&self, group: &str) -> Vec<Row<'_>> {
        let mut rows: Vec<Row<'_>> = Vec::new();
        for item in self
            .items
            .iter()
            .filter(|item| item.group == group && !item.hidden)
        {
            let Some(label) = item.cluster.as_deref() else {
                rows.push(Row::Item(item));
                continue;
            };
            let known = rows.iter_mut().find_map(|row| match row {
                Row::Cluster(cluster) if cluster.label == label => Some(cluster),
                _ => None,
            });
            match known {
                Some(cluster) => cluster.items.push(item),
                None => rows.push(Row::Cluster(Cluster {
                    label,
                    items: vec![item],
                    parent: None,
                })),
            }
        }
        // The line of a layer (`Own look started`) is the parent of its values: one
        // line, its values under it, instead of two lines side by side that each check everything.
        let parents: Vec<&RecapItem> = rows
            .iter()
            .filter_map(|row| match row {
                Row::Item(item) if matches!(item.id, RecapId::Layer(_)) => Some(*item),
                _ => None,
            })
            .collect();
        for row in &mut rows {
            let Row::Cluster(cluster) = row else { continue };
            cluster.parent = parents.iter().copied().find(|parent| {
                let RecapId::Layer(own) = &parent.id else {
                    return false;
                };
                cluster.items.iter().all(
                    |item| matches!(&item.id, RecapId::LayerValue { layer, .. } if layer == own),
                )
            });
        }
        let adopted: Vec<RecapId> = rows
            .iter()
            .filter_map(|row| match row {
                Row::Cluster(cluster) => cluster.parent.map(|parent| parent.id.clone()),
                Row::Item(_) => None,
            })
            .collect();
        // A cluster of one value is the value alone, unless a parent holds it.
        rows.into_iter()
            .filter(|row| !matches!(row, Row::Item(item) if adopted.contains(&item.id)))
            .map(|row| match row {
                Row::Cluster(cluster) if cluster.items.len() == 1 && cluster.parent.is_none() => {
                    Row::Item(cluster.items[0])
                }
                row => row,
            })
            .collect()
    }

    /// How many of the items under `group` `kept` leaves checked, and how many the group has.
    pub fn group_count(&self, kept: &Kept, group: &str) -> (usize, usize) {
        let mut checked = 0;
        let mut total = 0;
        for item in self
            .items
            .iter()
            .filter(|item| item.group == group && !item.hidden)
        {
            total += 1;
            checked += usize::from(kept.contains(&item.id));
        }
        (checked, total)
    }

    /// The box of a group heading: everything under it checked, nothing, or some of it.
    pub fn group_state(&self, kept: &Kept, group: &str) -> GroupState {
        match self.group_count(kept, group) {
            (0, _) => GroupState::None,
            (checked, total) if checked == total => GroupState::All,
            _ => GroupState::Some,
        }
    }

    /// How many items `kept` leaves out ("2 left out"), of those the sheet shows.
    pub fn left_out(&self, kept: &Kept) -> usize {
        self.items
            .iter()
            .filter(|item| !item.hidden && !kept.contains(&item.id))
            .count()
    }

    /// How many of the changes the sheet shows `kept` leaves checked ("5 changes").
    pub fn kept_count(&self, kept: &Kept) -> usize {
        self.items
            .iter()
            .filter(|item| !item.hidden && kept.contains(&item.id))
            .count()
    }

    /// How many of the kept items restart the shell ("1 restarts the shell").
    pub fn restart_count(&self, kept: &Kept) -> usize {
        self.items
            .iter()
            .filter(|item| item.cost == Cost::Restart && kept.contains(&item.id))
            .count()
    }

    /// Saving `kept` restarts the shell: one of its items costs a restart.
    pub fn restart_with(&self, kept: &Kept) -> bool {
        self.restart_count(kept) > 0
    }
}

/// One line of the sheet under a group heading.
#[derive(Clone, Debug, PartialEq)]
pub enum Row<'a> {
    Item(&'a RecapItem),
    Cluster(Cluster<'a>),
}

/// Several values of one object told as one line (`Look: 3 values changed`), each still an item
/// of its own that can be left out.
#[derive(Clone, Debug, PartialEq)]
pub struct Cluster<'a> {
    pub label: &'a str,
    pub items: Vec<&'a RecapItem>,
    /// The change these values hang under (`Own look started`): its line is theirs, and its box
    /// checks or unchecks it with them.
    pub parent: Option<&'a RecapItem>,
}

impl Cluster<'_> {
    /// `Appearance: 3 values changed`, or the sentence of the parent (`Own look started`), whose
    /// count the line says apart ([`Cluster::count_for`]).
    pub fn sentence(&self) -> String {
        match self.parent {
            Some(parent) => parent.sentence.clone(),
            None => format!("{}: {} values changed", self.label, self.items.len()),
        }
    }

    /// `5 values`, or `2 of 5 values` when only some are checked: what follows the sentence of a
    /// parent, so that it reads as one.
    pub fn count_for(&self, kept: &Kept) -> String {
        let total = self.items.len();
        let checked = self
            .items
            .iter()
            .filter(|item| kept.contains(&item.id))
            .count();
        let noun = if total == 1 { "value" } else { "values" };
        if checked == 0 || checked == total {
            format!("{total} {noun}")
        } else {
            format!("{checked} of {total} {noun}")
        }
    }

    /// The sentence of its line as `kept` leaves it: `Appearance: 2 of 3 values` when only some values
    /// are checked, what would be saved; [`Cluster::sentence`] otherwise.
    pub fn sentence_for(&self, kept: &Kept) -> String {
        let checked = self
            .items
            .iter()
            .filter(|item| kept.contains(&item.id))
            .count();
        if self.parent.is_some() || checked == 0 || checked == self.items.len() {
            self.sentence()
        } else {
            format!("{}: {checked} of {} values", self.label, self.items.len())
        }
    }

    /// What the cluster reaches: that of its values.
    pub fn scope(&self) -> &str {
        self.items.first().map_or("", |item| item.scope.as_str())
    }

    /// The identifiers of its values, and of its parent: what its box checks or unchecks.
    pub fn ids(&self) -> Vec<RecapId> {
        self.parent
            .iter()
            .chain(self.items.iter())
            .map(|item| item.id.clone())
            .collect()
    }

    /// The values, one line each.
    pub fn values(&self) -> impl Iterator<Item = &RecapDetail> {
        self.items.iter().filter_map(|item| item.value.as_ref())
    }

    /// Saving one of its values restarts the shell.
    pub fn restarts(&self) -> bool {
        self.items.iter().any(|item| item.cost == Cost::Restart)
    }

    /// The box of its line: every value checked, none, or some (the dash).
    pub fn state(&self, kept: &Kept) -> GroupState {
        let checked = self
            .items
            .iter()
            .filter(|item| kept.contains(&item.id))
            .count();
        match checked {
            0 => GroupState::None,
            checked if checked == self.items.len() => GroupState::All,
            _ => GroupState::Some,
        }
    }
}

/// The state of the box on a group heading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupState {
    /// Every change of the group is checked.
    All,
    /// None is.
    None,
    /// Some are (the dash).
    Some,
}

/// The items left checked. Every method keeps the closure of [`RecapItem::requires`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Kept {
    on: BTreeSet<RecapId>,
    /// The items unchecked because something they require was: checking that again brings them
    /// back, unless they were unchecked by hand since.
    auto: BTreeSet<RecapId>,
}

impl Kept {
    /// Nothing checked.
    pub fn none() -> Self {
        Self::default()
    }

    /// Everything checked: saving it is the full save.
    pub fn all(recap: &Recap) -> Self {
        Self {
            on: recap.items.iter().map(|item| item.id.clone()).collect(),
            auto: BTreeSet::new(),
        }
    }

    pub fn contains(&self, id: &RecapId) -> bool {
        self.on.contains(id)
    }

    pub fn len(&self) -> usize {
        self.on.len()
    }

    pub fn is_empty(&self) -> bool {
        self.on.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &RecapId> {
        self.on.iter()
    }

    /// Checks (`on`) or unchecks an item. Checking brings in what it requires; unchecking takes
    /// out what requires it. An id the recap does not know changes nothing.
    pub fn set(&mut self, recap: &Recap, id: &RecapId, on: bool) {
        if recap.item(id).is_none() {
            return;
        }
        if on {
            let mut pending = vec![id.clone()];
            while let Some(next) = pending.pop() {
                self.auto.remove(&next);
                if self.on.insert(next.clone())
                    && let Some(item) = recap.item(&next)
                {
                    pending.extend(item.requires.iter().cloned());
                }
            }
            self.restore_auto(recap);
        } else {
            self.auto.remove(id);
            let mut pending = vec![id.clone()];
            while let Some(next) = pending.pop() {
                self.on.remove(&next);
                for item in &recap.items {
                    if item.requires.contains(&next) && self.on.contains(&item.id) {
                        self.auto.insert(item.id.clone());
                        pending.push(item.id.clone());
                    }
                }
            }
            self.drop_empty_layers(recap, id);
        }
    }

    /// A layer created here is nothing without a value: unchecking its last checked value
    /// unchecks the layer too, and what requires the layer with it (the list of layers). Checking
    /// one of its values checks it again.
    fn drop_empty_layers(&mut self, recap: &Recap, id: &RecapId) {
        let RecapId::LayerValue { layer, .. } = id else {
            return;
        };
        let created = RecapId::Layer(layer.clone());
        let required = recap
            .item(id)
            .is_some_and(|item| item.requires.contains(&created));
        let valued = recap.items.iter().any(|other| {
            matches!(&other.id, RecapId::LayerValue { layer: own, .. } if own == layer)
                && self.on.contains(&other.id)
        });
        if required && !valued && self.on.contains(&created) {
            self.set(recap, &created, false);
        }
    }

    /// Checks or unchecks every item of a group: the box of its heading. What an item requires
    /// follows, as for one item, so a group can stay partly checked after being unchecked.
    pub fn set_group(&mut self, recap: &Recap, group: &str, on: bool) {
        let ids: Vec<RecapId> = recap
            .items
            .iter()
            .filter(|item| item.group == group)
            .map(|item| item.id.clone())
            .collect();
        for id in ids {
            self.set(recap, &id, on);
        }
    }

    /// Checks or unchecks a set of items: the box of a cluster. What an item requires follows.
    pub fn set_all(&mut self, recap: &Recap, ids: &[RecapId], on: bool) {
        for id in ids {
            self.set(recap, id, on);
        }
    }

    /// The click on the box of a cluster, with the rule of a heading: every value checked, they are
    /// unchecked; any other state checks them all.
    pub fn toggle_all(&mut self, recap: &Recap, ids: &[RecapId]) {
        let on = !ids.iter().all(|id| self.contains(id));
        self.set_all(recap, ids, on);
    }

    /// The click on the box of a heading: a group fully checked is unchecked, any other state
    /// (empty or partial) checks it all, like the kit's `Checked::Mixed`.
    pub fn toggle_group(&mut self, recap: &Recap, group: &str) {
        let on = recap.group_state(self, group) != GroupState::All;
        self.set_group(recap, group, on);
    }

    /// Flips an item; returns whether it is checked afterwards.
    pub fn toggle(&mut self, recap: &Recap, id: &RecapId) -> bool {
        let on = !self.contains(id);
        self.set(recap, id, on);
        self.contains(id)
    }

    /// Brings back the items that were unchecked only for a requirement that is checked again.
    fn restore_auto(&mut self, recap: &Recap) {
        loop {
            let back: Vec<RecapId> = self
                .auto
                .iter()
                .filter(|id| {
                    recap.item(id).is_some_and(|item| {
                        item.requires
                            .iter()
                            .all(|required| self.on.contains(required))
                    })
                })
                .cloned()
                .collect();
            if back.is_empty() {
                return;
            }
            for id in back {
                self.auto.remove(&id);
                self.on.insert(id);
            }
        }
    }
}

/// What a save sends: everything that is modified, or the baseline plus the checked changes.
#[derive(Clone, Copy, Debug, Default)]
pub struct SaveView<'a> {
    kept: Option<&'a Kept>,
}

impl<'a> SaveView<'a> {
    /// Everything that is modified: today's save.
    pub fn full() -> Self {
        Self { kept: None }
    }

    /// Only the changes `kept` leaves checked; the others stay drafts.
    pub fn kept(kept: &'a Kept) -> Self {
        Self { kept: Some(kept) }
    }

    /// The drafts a partial save sends, `None` when it sends everything (full view, or every
    /// item checked).
    pub(crate) fn partial(&self, model: &SettingsModel) -> Option<Partial> {
        let kept = self.kept?;
        let recap = model.recap();
        if recap.items.iter().all(|item| kept.contains(&item.id)) {
            return None;
        }
        let ids: Vec<&RecapId> = recap
            .items
            .iter()
            .map(|item| &item.id)
            .filter(|id| kept.contains(id))
            .collect();
        Some(Partial::of(model, &ids))
    }

    /// The surfaces of the baseline that `sent` no longer holds, though the recap, as this view
    /// keeps it, does not tell their removal: a save must never make those disappear.
    pub(crate) fn lost_surfaces(&self, model: &SettingsModel, sent: &Value) -> Vec<String> {
        let recap = model.recap();
        lost_surfaces(model.config().baseline(), sent, &|name| {
            let id = RecapId::Config(format!("surface[{name}]"));
            recap.item(&id).is_some() && self.kept.is_none_or(|kept| kept.contains(&id))
        })
    }
}

/// The named surfaces of `baseline` missing from `sent` whose removal `told` does not cover.
fn lost_surfaces(baseline: &Value, sent: &Value, told: &dyn Fn(&str) -> bool) -> Vec<String> {
    let names = |config: &Value| -> Vec<String> {
        config
            .get("surface")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|surface| surface.get("name").and_then(Value::as_str))
            .map(str::to_owned)
            .collect()
    };
    let kept = names(sent);
    names(baseline)
        .into_iter()
        .filter(|name| !kept.contains(name) && !told(name))
        .collect()
}

/// The drafts of a partial save: the baselines plus the checked changes.
pub(crate) struct Partial {
    pub config: ConfigDraft,
    pub theme: ThemeDraft,
    pub layers: LayerDrafts,
    pub effects: EffectsDraft,
    pub change: CompositionChange,
    /// The composition the change is read from: the draft, less the layers started here that are
    /// not created. What a preview of this partial state names its layers with.
    pub composition: crate::drafts::CompositionDraft,
    /// The Themes whose answer to an update is checked.
    pub updates: BTreeSet<String>,
}

impl Partial {
    fn of(model: &SettingsModel, ids: &[&RecapId]) -> Self {
        let config = model.config();
        let partial_config = partial_config(config.baseline(), config.draft(), ids);

        let theme = model.theme();
        let kept_keys: BTreeSet<&str> = ids
            .iter()
            .filter_map(|id| match id {
                RecapId::ThemeValue(key) => Some(key.as_str()),
                _ => None,
            })
            .collect();
        let mut values = theme.baseline_values().clone();
        let keys: BTreeSet<&String> = theme
            .baseline_values()
            .keys()
            .chain(theme.values().keys())
            .collect();
        for key in keys {
            if !kept_keys.contains(key.as_str()) {
                continue;
            }
            match theme.values().get(key) {
                Some(value) => values.insert(key.clone(), value.clone()),
                None => values.remove(key),
            };
        }
        let name = if ids.contains(&&RecapId::ThemeName) {
            theme.name().to_owned()
        } else {
            theme.baseline_name().to_owned()
        };
        let description = if ids.contains(&&RecapId::ThemeDescription) {
            theme.description().to_owned()
        } else {
            theme.baseline_description().to_owned()
        };

        // A layer started here is created with the values that are kept; with none it is not
        // created at all (a layer with no value is nothing), and the list does not name it.
        let layer_kept = |id: &str| ids.contains(&&RecapId::Layer(id.to_owned()));
        let has_kept_value = |id: &str| {
            ids.iter().any(
                |candidate| matches!(candidate, RecapId::LayerValue { layer, .. } if layer == id),
            )
        };
        let value_kept = |id: &str, key: &str| {
            ids.iter().any(|candidate| {
                matches!(candidate, RecapId::LayerValue { layer, key: own } if layer == id && own == key)
            })
        };
        let created = |id: &str| layer_kept(id) && has_kept_value(id);
        let layers = model.layers().partial(
            |id| layer_kept(id) && (!model.layers().is_started(id) || created(id)),
            value_kept,
        );

        let effects = model.effects();
        let kept_effect = |key: &str| ids.contains(&&RecapId::Effect(key.to_owned()));
        let assignments = config_diff::merge_keyed(
            keyed_assignments(&effects.baseline().assignments),
            &keyed_assignments(&effects.draft().assignments),
            &kept_effect,
            kept_effect(ORDER_KEY),
        );
        let imports = effects
            .imports()
            .iter()
            .filter(|import| ids.contains(&&RecapId::EffectImport(import.effect_id.clone())))
            .cloned()
            .collect();
        let deletions = effects
            .deletions()
            .iter()
            .filter(|id| ids.contains(&&RecapId::EffectDelete((*id).clone())))
            .cloned()
            .collect();

        // A layer started here that the recap does not keep is not created, so the list of layers
        // does not name it either.
        let mut composition = model.composition().clone();
        for id in model.layers().started() {
            if !created(id) {
                composition.set_ghost(id, true);
            }
        }
        let change = composition.change();
        // The list of the layers the sheet does not show (it only records own looks started here)
        // goes with any of them that is created: leaving one own look out does not keep the
        // others off the list.
        let list_kept = ids.contains(&&RecapId::Layers)
            || (model.composition_only_records_own_looks()
                && model.layers().started().any(created));
        Self {
            config: config.with_draft(partial_config),
            theme: theme.with_content(values, name, description),
            layers,
            effects: effects.with_content(assignments, imports, deletions),
            change: CompositionChange {
                base: change.base.filter(|_| ids.contains(&&RecapId::Base)),
                layers: change.layers.filter(|_| list_kept),
                // The targets go with the layers, and with the configuration that renames an
                // instance they name: the core settles them in the same transaction.
                targets: change
                    .targets
                    .filter(|_| list_kept || ids.iter().any(|id| matches!(id, RecapId::Config(_)))),
            },
            composition,
            updates: ids
                .iter()
                .filter_map(|id| match id {
                    RecapId::ThemeUpdate(theme) => Some(theme.clone()),
                    _ => None,
                })
                .collect(),
        }
    }
}

/// The configuration with only the changes `ids` name applied to the baseline.
fn partial_config(baseline: &Value, draft: &Value, ids: &[&RecapId]) -> Value {
    let paths: Vec<String> = ids
        .iter()
        .filter_map(|id| match id {
            RecapId::Config(path) => Some(path.clone()),
            _ => None,
        })
        .collect();
    let mut result = config_diff::apply_paths(baseline, draft, &paths);
    // The module slots the checked items keep: `(instance, zone, declaration, nth)`. A move is the
    // slot it takes the module out of and the one it puts it in.
    let mut slots: Vec<(&str, &str, &str, usize)> = Vec::new();
    for id in ids {
        match id {
            RecapId::Module {
                surface,
                zone,
                decl,
                nth,
            } => slots.push((surface, zone, decl, *nth)),
            RecapId::Move {
                surface,
                decl,
                from,
                to,
            } => {
                slots.push((surface, from, decl, 0));
                slots.push((surface, to, decl, 0));
            }
            _ => {}
        }
    }
    let zones: BTreeSet<(&str, &str)> = slots
        .iter()
        .map(|(surface, zone, ..)| (*surface, *zone))
        .collect();
    for (surface, zone) in zones {
        let kept = |decl: &str, nth: usize| slots.contains(&(surface, zone, decl, nth));
        config_diff::apply_zone_subset(&mut result, baseline, draft, surface, zone, &kept);
    }
    // The options of placed modules the checked items keep, one at a time.
    for id in ids {
        if let RecapId::ModuleOption {
            surface,
            zone,
            index,
            key,
        } = id
        {
            apply_module_option(&mut result, draft, surface, zone, *index, key);
        }
    }
    result
}

/// Gives the module at `index` of the zone of `surface` in `config` the value its option `key` has
/// in `draft` (none: the option leaves the declaration). A declaration that was only a type name
/// becomes a table to hold it; one left with nothing but its type goes back to the name.
fn apply_module_option(
    config: &mut Value,
    draft: &Value,
    surface: &str,
    zone: &str,
    index: usize,
    key: &str,
) {
    let slot = |config: &Value| -> Option<Value> {
        config
            .get("surface")?
            .as_array()?
            .iter()
            .find(|instance| instance.get("name").and_then(Value::as_str) == Some(surface))?
            .get(zone)?
            .as_array()?
            .get(index)
            .cloned()
    };
    let (Some(now), Some(wanted)) = (slot(config), slot(draft)) else {
        return;
    };
    let (module_type, mut options) = declaration_parts(&now);
    let (wanted_type, wanted_options) = declaration_parts(&wanted);
    if module_type != wanted_type {
        return;
    }
    match wanted_options.get(key) {
        Some(value) => options.insert(key.to_owned(), value.clone()),
        None => options.remove(key),
    };
    let declaration = if options.is_empty() {
        Value::String(module_type)
    } else {
        let mut table = serde_json::Map::new();
        table.insert("type".to_owned(), Value::String(module_type));
        table.extend(options);
        Value::Object(table)
    };
    if let Some(place) = config
        .get_mut("surface")
        .and_then(Value::as_array_mut)
        .and_then(|surfaces| {
            surfaces
                .iter_mut()
                .find(|instance| instance.get("name").and_then(Value::as_str) == Some(surface))
        })
        .and_then(|instance| instance.get_mut(zone))
        .and_then(Value::as_array_mut)
        .and_then(|modules| modules.get_mut(index))
    {
        *place = declaration;
    }
}

fn assignment_key(assignment: &Value, index: usize) -> String {
    assignment
        .get("effect")
        .and_then(Value::as_str)
        .map_or_else(|| format!("#{index}"), str::to_owned)
}

fn keyed_assignments(list: &[Value]) -> Vec<(String, Value)> {
    list.iter()
        .enumerate()
        .map(|(index, assignment)| (assignment_key(assignment, index), assignment.clone()))
        .collect()
}

// ---------------------------------------------------------------------------------------------
// The recap
// ---------------------------------------------------------------------------------------------

/// One module taken out of a zone and put into another of the same instance.
struct ZoneMove {
    surface: String,
    module: Value,
    from: String,
    to: String,
}

impl ZoneMove {
    /// Whether the configuration path is one of the two zones.
    fn covers(&self, path: &str) -> bool {
        [&self.from, &self.to]
            .into_iter()
            .any(|zone| path == format!("surface[{}].{zone}", self.surface))
    }

    fn id(&self) -> RecapId {
        RecapId::Move {
            surface: self.surface.clone(),
            decl: self.module.to_string(),
            from: self.from.clone(),
            to: self.to.clone(),
        }
    }
}

/// A change before its cost and dependencies are known.
struct Piece {
    id: RecapId,
    sentence: String,
    group: String,
    scope: String,
    details: Vec<RecapDetail>,
    value: Option<RecapDetail>,
    cluster: Option<String>,
    removes: bool,
}

/// The label of the cluster that gathers the values of an object.
const LOOK: &str = "Appearance";

impl Piece {
    fn new(id: RecapId, sentence: String, (group, scope): (String, String)) -> Self {
        Self {
            id,
            sentence,
            group,
            scope,
            details: Vec::new(),
            value: None,
            cluster: None,
            removes: false,
        }
    }

    /// A modified value, in the cluster `Look`.
    fn value(id: RecapId, detail: RecapDetail, place: (String, String)) -> Self {
        let mut piece = Self::new(id, detail.sentence(), place);
        piece.value = Some(detail);
        piece.cluster = Some(LOOK.to_owned());
        piece
    }
}

fn desktop() -> (String, String) {
    (DESKTOP.to_owned(), DESKTOP.to_owned())
}

fn live_item(piece: Piece) -> RecapItem {
    RecapItem {
        id: piece.id,
        sentence: piece.sentence,
        scope: piece.scope,
        group: piece.group,
        cost: Cost::Live,
        requires: Vec::new(),
        details: piece.details,
        value: piece.value,
        cluster: piece.cluster,
        removes: piece.removes,
        hidden: false,
    }
}

/// The Theme group of a value id.
pub(crate) struct ThemeGroup {
    pub group: String,
    pub scope: String,
}

impl SettingsModel {
    /// Every pending change as a sentence with its scope, for the sheet that opens before a Save.
    /// Objects first, [`DESKTOP`] last; empty when nothing is pending.
    pub fn recap(&self) -> Recap {
        let mut items = self.config_items();
        items.extend(self.theme_pieces().into_iter().map(live_item));
        items.extend(self.layer_pieces().into_iter().map(live_item));
        items.extend(self.effects_pieces().into_iter().map(live_item));
        items.extend(self.update_pieces().into_iter().map(live_item));
        self.link_dependencies(&mut items);
        // The list of the layers that only records an own look started here is its plumbing: the
        // line `Own look started` says it all, and takes it along.
        if self.composition_only_records_own_looks() {
            for item in &mut items {
                item.hidden |= item.id == RecapId::Layers;
            }
        }
        // Stable: the objects keep the order the drafts give them. An object taken off the desktop
        // comes before everything else, so that it is read first.
        items.sort_by_key(|item| (!item.removes, item.group == DESKTOP));
        let restart = items.iter().any(|item| item.cost == Cost::Restart);
        Recap { items, restart }
    }

    /// Where the setting of a change is edited: the page to open, whether the setting is a
    /// row of its `Appearance` (a value of the Theme or of an own look) or a row of the
    /// configuration, and the key of that row. `None` for a change that is no single setting (a
    /// module added, an object removed, an Effect).
    pub fn recap_destination(&self, id: &RecapId) -> Option<(Selection, bool, String)> {
        use crate::all_settings::{LayerKind, Place};
        let of_theme = |key: &str| {
            Place::of_key(key)
                .selection()
                .unwrap_or_else(Selection::root)
        };
        match id {
            RecapId::ThemeValue(key) => Some((of_theme(key), true, key.clone())),
            RecapId::LayerValue { layer, key } => {
                let selection = match (
                    self.layer_kind(layer),
                    self.layer_targets(layer).unwrap_or_default().as_slice(),
                ) {
                    (LayerKind::Object(kind), [name]) => {
                        Selection::new(Object::instance(kind, name.clone())).designated()
                    }
                    _ => of_theme(key),
                };
                Some((selection, true, key.clone()))
            }
            // An Effect: its page.
            RecapId::Effect(id) if id != ORDER_KEY => Some((
                Selection::new(Object::effect(id.clone())),
                false,
                String::new(),
            )),
            RecapId::ModuleOption {
                surface,
                zone,
                index,
                key,
            } => {
                let at = format!("surface[{surface}]");
                let instance = lookup(self.config().draft(), &at)?;
                let kind = instance
                    .get("type")
                    .and_then(Value::as_str)
                    .and_then(ObjectKind::of_type_key)?;
                let module_type = declaration_parts(instance.get(zone)?.as_array()?.get(*index)?).0;
                Some((
                    Selection::new(Object::module(
                        kind,
                        surface.clone(),
                        Zone::from_key(zone)?,
                        *index,
                        module_type,
                    )),
                    false,
                    key.clone(),
                ))
            }
            RecapId::Config(path) => {
                let parts = segments(path);
                match parts.as_slice() {
                    [root, name, key, ..] if root == "surface" => {
                        let at = format!("surface[{name}]");
                        let kind = lookup(self.config().draft(), &at)
                            .or_else(|| lookup(self.config().baseline(), &at))
                            .and_then(|instance| instance.get("type"))
                            .and_then(Value::as_str)
                            .and_then(ObjectKind::of_type_key)?;
                        // A zone is no setting: its modules come and go as changes of their own.
                        if crate::objects::Zone::ALL
                            .iter()
                            .any(|zone| zone.key() == key.as_str())
                        {
                            return None;
                        }
                        Some((
                            Selection::new(Object::instance(kind, name.clone())).designated(),
                            false,
                            key.clone(),
                        ))
                    }
                    [root, modules, module, key, ..]
                        if root == "defaults" && modules == "modules" =>
                    {
                        Some((
                            Selection::new(Object::module_type(module.clone())),
                            false,
                            key.clone(),
                        ))
                    }
                    // What every Dock gives a module: the page of the module in all the Docks.
                    [root, kind, modules, module, key, ..]
                        if root == "defaults" && modules == "modules" =>
                    {
                        let kind = ObjectKind::of_type_key(kind)?;
                        let open = self
                            .kind_modules(kind)
                            .into_iter()
                            .find(|placed| placed.module_type == *module)?
                            .open;
                        Some((open, false, key.clone()))
                    }
                    [root, kind, key, ..] if root == "defaults" && kind != "modules" => {
                        let kind = ObjectKind::of_type_key(kind)?;
                        Some((Selection::new(Object::Type { kind }), false, key.clone()))
                    }
                    [root, key, ..] if root == "launcher" => {
                        Some((crate::column::opening(Object::Launcher), false, key.clone()))
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// The composition changes only by own looks of objects started in this draft: they enter the
    /// list of the layers, with the objects they apply to, and nothing else moves in it.
    fn composition_only_records_own_looks(&self) -> bool {
        let composition = self.composition();
        let (was, is) = (composition.active(), composition.draft());
        if composition.change().base.is_some() {
            return false;
        }
        let own = |id: &String| {
            self.layers().is_started(id)
                && matches!(
                    self.layer_kind(id),
                    crate::all_settings::LayerKind::Object(_)
                )
        };
        let others: Vec<&String> = is.layers.iter().filter(|id| !own(id)).collect();
        let same_list = others == was.layers.iter().collect::<Vec<_>>();
        let ids: BTreeSet<&String> = was.targets.keys().chain(is.targets.keys()).collect();
        let same_targets = ids
            .into_iter()
            .filter(|id| was.targets.get(*id) != is.targets.get(*id))
            .all(own);
        same_list && same_targets && is.layers.iter().any(own)
    }

    // -- configuration ----------------------------------------------------------------------------

    fn config_items(&self) -> Vec<RecapItem> {
        let (baseline, draft) = (self.config().baseline(), self.config().draft());
        if baseline == draft {
            return Vec::new();
        }
        let live = self.config_schema().live_options();
        let mut seen = BTreeSet::new();
        let mut pieces = Vec::new();
        let changes = self.config_changes();
        // A module moved between two zones is one item, told where its first zone comes.
        let moves = self.zone_moves();
        for change in &changes {
            if seen.insert(change.path.clone()) {
                if let Some(zone_move) = moves
                    .iter()
                    .find(|zone_move| zone_move.covers(&change.path))
                {
                    if !pieces
                        .iter()
                        .any(|piece: &Piece| piece.id == zone_move.id())
                    {
                        pieces.push(self.move_piece(zone_move));
                    }
                    continue;
                }
                let entries: Vec<_> = changes
                    .iter()
                    .filter(|other| other.path == change.path)
                    .map(|other| other.entry)
                    .collect();
                self.config_pieces(&change.path, &entries, &mut pieces);
            }
        }
        pieces
            .into_iter()
            .map(|piece| {
                let alone = partial_config(baseline, draft, &[&piece.id]);
                let cost =
                    if loof_ipc::live_config::differs_only_by_live_options(baseline, &alone, &live)
                    {
                        Cost::Live
                    } else {
                        Cost::Restart
                    };
                RecapItem {
                    id: piece.id,
                    sentence: piece.sentence,
                    scope: piece.scope,
                    group: piece.group,
                    cost,
                    requires: Vec::new(),
                    details: piece.details,
                    value: piece.value,
                    cluster: piece.cluster,
                    removes: piece.removes,
                    hidden: false,
                }
            })
            .collect()
    }

    fn config_pieces(&self, path: &str, entries: &[crate::cost::Entry], out: &mut Vec<Piece>) {
        let (baseline, draft) = (self.config().baseline(), self.config().draft());
        let parts = segments(path);
        let id = RecapId::Config(path.to_owned());
        match parts.as_slice() {
            [root] if root == "$" => out.push(Piece::new(
                id,
                "Configuration changed".to_owned(),
                desktop(),
            )),
            [root, key] if root == "surface" && key == "order" => {
                use crate::cost::Entry;
                let sentence = match entries {
                    [Entry::Docks] => "Reordered the Docks",
                    [Entry::StatusBars] => "Reordered the Bars",
                    _ => "Reordered the surfaces",
                };
                out.push(Piece::new(id, sentence.to_owned(), desktop()));
            }
            [root, name] if root == "surface" => {
                let sentence = match (lookup(baseline, path), lookup(draft, path)) {
                    (None, Some(instance)) => {
                        let kind = self.instance_kind(instance);
                        let edge = instance
                            .get("edge")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                            .or_else(|| {
                                kind.and_then(|kind| inherited_edge(self.registry(), draft, kind))
                            })
                            .filter(|edge| !edge.is_empty())
                            .map_or_else(String::new, |edge| format!(" on the {edge} edge"));
                        format!("Added {} \"{name}\"{edge}", kind_word(kind))
                    }
                    (Some(instance), None) => removal_sentence(
                        kind_word(self.instance_kind(instance)),
                        name,
                        modules_of(instance),
                    ),
                    _ => format!("Changed \"{name}\""),
                };
                let removes = matches!(
                    (lookup(baseline, path), lookup(draft, path)),
                    (Some(_), None)
                );
                let mut piece = Piece::new(id, sentence, desktop());
                piece.removes = removes;
                out.push(piece);
            }
            [root, name, zone] if root == "surface" && ZONES.contains(&zone.as_str()) => {
                self.zone_pieces(path, name, zone, out);
            }
            // The standby of an object is told the way `⋯` names it, under its instance.
            [root, _, key] if root == "surface" && key == "enabled" => {
                let standby = lookup(draft, path).and_then(Value::as_bool) == Some(false);
                let sentence = if standby { "Turned off" } else { "Turned on" };
                out.push(Piece::new(
                    id,
                    sentence.to_owned(),
                    self.config_place(&parts),
                ));
            }
            // A table with no key to tell: an empty one, or a value where a table is expected.
            [root, ..]
                if root == "defaults"
                    && (parts.len() <= 2 || (parts.len() == 3 && parts[1] == "modules")) =>
            {
                out.push(Piece::new(
                    id,
                    "Defaults edited".to_owned(),
                    self.config_place(&parts),
                ));
            }
            // What every Dock, or every Bar, gives a module: told as a setting of the module.
            [root, kind, modules, module, key]
                if root == "defaults" && kind != "modules" && modules == "modules" =>
            {
                let param = self.config_schema().module_parameter(module, key);
                let label = match param {
                    Some(param) if !param.label.is_empty() => param.label.clone(),
                    _ => capitalised(&key.replace(['_', '-'], " ")),
                };
                let (before, after) = (lookup(baseline, path), lookup(draft, path));
                let (was, now) = change_sides(before, after, param);
                let mut detail = RecapDetail::from(ChangeLine {
                    label,
                    before: was,
                    after: now,
                });
                detail.path = format!("Modules \u{203a} {}", self.module_label(module));
                let mut piece = Piece::new(id, detail.sentence(), self.config_place(&parts));
                piece.value = Some(detail);
                out.push(piece);
            }
            _ => {
                let (label, param) = self.config_label_parts(&parts);
                let (before, after) = (lookup(baseline, path), lookup(draft, path));
                let sentence = change_sentence(&label, before, after, param);
                let mut piece = Piece::new(id, sentence, self.config_place(&parts));
                // Its value is told apart, as a value of the appearance is: the sheet draws
                // the same line for both, with the value to press.
                let (was, now) = change_sides(before, after, param);
                piece.value = Some(RecapDetail::from(ChangeLine {
                    label,
                    before: was,
                    after: now,
                }));
                out.push(piece);
            }
        }
    }

    fn zone_pieces(&self, path: &str, name: &str, zone: &str, out: &mut Vec<Piece>) {
        let (baseline, draft) = (self.config().baseline(), self.config().draft());
        let place = self.instance_place(name);
        let zone_label =
            Zone::from_key(zone).map_or_else(|| zone.to_owned(), |zone| zone.label().to_owned());
        let (before, after) = (
            config_diff::zone_values(baseline, name, zone),
            config_diff::zone_values(draft, name, zone),
        );
        let (Some(before), Some(after)) = (before, after) else {
            out.push(Piece::new(
                RecapId::Config(path.to_owned()),
                format!("Changed the {zone_label} zone"),
                place,
            ));
            return;
        };
        let module = |value: &Value| self.module_label(&declaration_parts(value).0);
        match config_diff::zone_delta(&before, &after) {
            ZoneDelta::Added(positions) => {
                for at in 0..positions.len() {
                    let (decl, nth) = config_diff::module_identity(&after, &positions, at);
                    out.push(Piece::new(
                        RecapId::Module {
                            surface: name.to_owned(),
                            zone: zone.to_owned(),
                            decl,
                            nth,
                        },
                        format!(
                            "Added {} to the {zone_label} zone",
                            module(&after[positions[at]])
                        ),
                        place.clone(),
                    ));
                }
            }
            ZoneDelta::Removed(positions) => {
                for at in 0..positions.len() {
                    let (decl, nth) = config_diff::module_identity(&before, &positions, at);
                    out.push(Piece::new(
                        RecapId::Module {
                            surface: name.to_owned(),
                            zone: zone.to_owned(),
                            decl,
                            nth,
                        },
                        format!(
                            "Removed {} from the {zone_label} zone",
                            module(&before[positions[at]])
                        ),
                        place.clone(),
                    ));
                }
            }
            // The same modules at the same places, with other options: one change per option, under
            // `Modules › Applications`, each with its value to press.
            ZoneDelta::Other
                if self.standby_sentence(path).is_none()
                    && before.len() == after.len()
                    && before
                        .iter()
                        .zip(&after)
                        .all(|(was, is)| declaration_parts(was).0 == declaration_parts(is).0) =>
            {
                for (index, (was, is)) in before.iter().zip(&after).enumerate() {
                    let (module_type, was) = declaration_parts(was);
                    let (_, is) = declaration_parts(is);
                    let keys: BTreeSet<&String> = was.keys().chain(is.keys()).collect();
                    for key in keys.into_iter().filter(|key| was.get(*key) != is.get(*key)) {
                        let param = self.config_schema().module_parameter(&module_type, key);
                        let label = match param {
                            Some(param) if !param.label.is_empty() => param.label.clone(),
                            _ => capitalised(&key.replace(['_', '-'], " ")),
                        };
                        let (before, after) = change_sides(was.get(key), is.get(key), param);
                        let mut detail = RecapDetail::from(ChangeLine {
                            label,
                            before,
                            after,
                        });
                        detail.path =
                            format!("Modules \u{203a} {}", self.module_label(&module_type));
                        let mut piece = Piece::new(
                            RecapId::ModuleOption {
                                surface: name.to_owned(),
                                zone: zone.to_owned(),
                                index,
                                key: key.clone(),
                            },
                            detail.sentence(),
                            place.clone(),
                        );
                        piece.value = Some(detail);
                        out.push(piece);
                    }
                }
            }
            ZoneDelta::Other => {
                let list = |modules: &[Value]| match modules {
                    [] => "empty".to_owned(),
                    modules if modules.len() <= 4 => {
                        modules.iter().map(module).collect::<Vec<_>>().join(", ")
                    }
                    modules => format!("{} modules", modules.len()),
                };
                // One Module put in standby or brought back is a gesture of its own.
                let sentence = self.standby_sentence(path).unwrap_or_else(|| {
                    format!(
                        "Changed the {zone_label} zone: {} → {}",
                        list(&before),
                        list(&after)
                    )
                });
                out.push(Piece::new(
                    RecapId::Config(path.to_owned()),
                    sentence,
                    place,
                ));
            }
        }
    }

    /// The modules that moved between two zones of one instance and nothing else: exactly one zone
    /// gained that one module and exactly one lost it, the rest of both zones as it was. Anything
    /// less clean stays what it is, an addition and a removal.
    fn zone_moves(&self) -> Vec<ZoneMove> {
        let (baseline, draft) = (self.config().baseline(), self.config().draft());
        let Some(surfaces) = draft.get("surface").and_then(Value::as_array) else {
            return Vec::new();
        };
        let mut moves = Vec::new();
        for name in surfaces
            .iter()
            .filter_map(|surface| surface.get("name").and_then(Value::as_str))
        {
            if lookup(baseline, &format!("surface[{name}]")).is_none() {
                continue;
            }
            let (mut added, mut removed) = (Vec::new(), Vec::new());
            for zone in ZONES {
                let (Some(before), Some(after)) = (
                    config_diff::zone_values(baseline, name, zone),
                    config_diff::zone_values(draft, name, zone),
                ) else {
                    continue;
                };
                match config_diff::zone_delta(&before, &after) {
                    ZoneDelta::Added(positions) if positions.len() == 1 => {
                        added.push((zone, after[positions[0]].clone()));
                    }
                    ZoneDelta::Removed(positions) if positions.len() == 1 => {
                        removed.push((zone, before[positions[0]].clone()));
                    }
                    _ => {}
                }
            }
            if let ([(to, put)], [(from, taken)]) = (added.as_slice(), removed.as_slice())
                && put == taken
            {
                moves.push(ZoneMove {
                    surface: name.to_owned(),
                    module: put.clone(),
                    from: (*from).to_owned(),
                    to: (*to).to_owned(),
                });
            }
        }
        moves
    }

    fn move_piece(&self, zone_move: &ZoneMove) -> Piece {
        let to = Zone::from_key(&zone_move.to)
            .map_or_else(|| zone_move.to.clone(), |zone| zone.label().to_owned());
        Piece::new(
            zone_move.id(),
            format!(
                "{} moved to the {to} zone",
                self.module_label(&declaration_parts(&zone_move.module).0)
            ),
            self.instance_place(&zone_move.surface),
        )
    }

    fn instance_kind(&self, instance: &Value) -> Option<ObjectKind> {
        instance
            .get("type")
            .and_then(Value::as_str)
            .and_then(ObjectKind::of_type_key)
    }

    /// The label of a Module type: the registry's, failing that the type spelled out.
    pub(crate) fn module_label(&self, module_type: &str) -> String {
        self.config_schema()
            .module_definition(module_type)
            .map_or_else(
                || capitalised(&module_type.replace(['_', '-'], " ")),
                |module| module.label.clone(),
            )
    }

    /// The heading and the scope of a change inside an instance.
    fn instance_place(&self, name: &str) -> (String, String) {
        let path = format!("surface[{name}]");
        let instance = lookup(self.config().draft(), &path)
            .or_else(|| lookup(self.config().baseline(), &path));
        match instance.and_then(|instance| self.instance_kind(instance)) {
            Some(kind) => (kind.title(name), kind.this_only()),
            None => (format!("Surface {name}"), "This surface only".to_owned()),
        }
    }

    /// The heading and the scope of a configuration path that is not an instance.
    fn config_place(&self, parts: &[String]) -> (String, String) {
        match parts {
            [root, name, ..] if root == "surface" => self.instance_place(name),
            [root, kind, ..] if root == "defaults" && kind != "modules" => {
                match ObjectKind::of_type_key(kind) {
                    Some(kind) => (kind.plural().to_owned(), kind.all_words()),
                    None => desktop(),
                }
            }
            [root, modules] if root == "defaults" && modules == "modules" => {
                ("Modules".to_owned(), "All modules".to_owned())
            }
            [root, modules, module, ..] if root == "defaults" && modules == "modules" => {
                let label = self.module_label(module);
                (label.clone(), crate::carve::all_modules_words(&label))
            }
            [root, ..] if root == "launcher" => ("Launcher".to_owned(), "Launcher".to_owned()),
            _ => desktop(),
        }
    }

    /// The label of a configuration path (without its instance: the heading says it) and the
    /// registry parameter behind it.
    fn config_label_parts(&self, parts: &[String]) -> (String, Option<&ConfigParam>) {
        let schema = self.config_schema();
        let (key, rest, param) = match parts {
            [root, name, key, rest @ ..] if root == "surface" => {
                let path = format!("surface[{name}]");
                let kind = lookup(self.config().draft(), &path)
                    .or_else(|| lookup(self.config().baseline(), &path))
                    .and_then(|instance| instance.get("type"))
                    .and_then(Value::as_str);
                (
                    key,
                    rest,
                    kind.and_then(|kind| schema.surface_parameter(kind, key)),
                )
            }
            [root, modules, module, key, rest @ ..]
                if root == "defaults" && modules == "modules" =>
            {
                (key, rest, schema.module_parameter(module, key))
            }
            [root, kind, key, rest @ ..] if root == "defaults" => {
                (key, rest, schema.surface_default_parameter(kind, key))
            }
            [root, key, rest @ ..] if root == "launcher" => (
                key,
                rest,
                schema
                    .params_in(ConfigScope::Launcher, |param| {
                        param.key.as_deref() == Some(key.as_str())
                    })
                    .into_iter()
                    .next(),
            ),
            [key, rest @ ..] => (key, rest, schema.root_parameter(key)),
            [] => return (String::new(), None),
        };
        let mut label = match param {
            Some(param) if !param.label.is_empty() => param.label.clone(),
            _ => capitalised(&key.replace(['_', '-'], " ")),
        };
        if !rest.is_empty() {
            label = format!("{label} · {}", rest.join("."));
        }
        (label, param)
    }

    // -- Theme ------------------------------------------------------------------------------------

    /// The group a Theme value id belongs to: Docks, Status bars, a Module, or the whole desktop.
    pub(crate) fn theme_group(&self, id: &str) -> ThemeGroup {
        let mut segments = id.split('.');
        match (segments.next(), segments.next()) {
            (Some("bar"), _) => ThemeGroup {
                group: ObjectKind::StatusBar.plural().to_owned(),
                scope: ObjectKind::StatusBar.all_words(),
            },
            (Some("dock"), _) => ThemeGroup {
                group: ObjectKind::Dock.plural().to_owned(),
                scope: ObjectKind::Dock.all_words(),
            },
            (Some("modules"), Some("common")) => ThemeGroup {
                group: "Modules".to_owned(),
                scope: "All modules".to_owned(),
            },
            (Some("modules"), Some(node)) => {
                let label = self
                    .registry()
                    .node(&format!("modules.{node}"))
                    .map(|node| node.label.clone())
                    .filter(|label| !label.is_empty())
                    .unwrap_or_else(|| capitalised(node));
                ThemeGroup {
                    scope: crate::carve::all_modules_words(&label),
                    group: label,
                }
            }
            // The popups are not the desktop: `All popups`, or the one popup that has its own value.
            (Some("surfaces"), Some(node)) => {
                let common = node == "common";
                ThemeGroup {
                    group: if common {
                        "Popups".to_owned()
                    } else {
                        label_of(self.registry(), &format!("surfaces.{node}"))
                    },
                    scope: only_words(&only_phrase(self.registry(), id)),
                }
            }
            _ => ThemeGroup {
                group: DESKTOP.to_owned(),
                scope: DESKTOP.to_owned(),
            },
        }
    }

    /// One item per answer to a Theme update, whatever it wrote to the draft: without it, an answer
    /// that wrote nothing left the recap empty, and Save did nothing.
    fn update_pieces(&self) -> Vec<Piece> {
        self.answered_updates()
            .into_iter()
            .map(|(id, sentence)| Piece::new(RecapId::ThemeUpdate(id), sentence, desktop()))
            .collect()
    }

    fn theme_pieces(&self) -> Vec<Piece> {
        let mut pieces = Vec::new();
        let composition = self.composition();
        let change = composition.change();
        let name_of = |id: &str| {
            self.library()
                .and_then(|library| library.theme(id))
                .map_or_else(|| id.to_owned(), |entry| entry.name.clone())
        };
        if let Some(base) = &change.base {
            let before = composition
                .active()
                .base
                .as_deref()
                .map_or_else(|| "none".to_owned(), name_of);
            pieces.push(Piece::new(
                RecapId::Base,
                format!("Theme: {before} → {}", name_of(base)),
                desktop(),
            ));
        }
        let retargeted = if change.targets.is_some() {
            self.layer_target_lines()
        } else {
            Vec::new()
        };
        if change.layers.is_some() || !retargeted.is_empty() {
            let names = |ids: &[String], saved: bool| match ids {
                [] => "none".to_owned(),
                ids => ids
                    .iter()
                    .map(|id| {
                        if saved {
                            self.layer_saved_name(id)
                        } else {
                            self.layer_name(id)
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", "),
            };
            let sentence = match (&change.layers, retargeted.as_slice()) {
                (Some(layers), _) => format!(
                    "Layers: {} → {}",
                    names(&composition.active().layers, true),
                    names(layers, false)
                ),
                (None, [line]) => {
                    format!(
                        "{} applies to: {} → {}",
                        line.label, line.before, line.after
                    )
                }
                (None, lines) => format!("Layers: {} change where they apply", lines.len()),
            };
            let mut piece = Piece::new(RecapId::Layers, sentence, desktop());
            if retargeted.len() > 1 || (change.layers.is_some() && !retargeted.is_empty()) {
                piece.details = retargeted.into_iter().map(RecapDetail::from).collect();
            }
            pieces.push(piece);
        }
        let theme = self.theme();
        if theme.name().trim() != theme.baseline_name() {
            pieces.push(Piece::new(
                RecapId::ThemeName,
                format!(
                    "Theme name: {} → {}",
                    theme.baseline_name(),
                    theme.name().trim()
                ),
                desktop(),
            ));
        }
        if theme.description().trim() != theme.baseline_description() {
            pieces.push(Piece::new(
                RecapId::ThemeDescription,
                "Theme description edited".to_owned(),
                desktop(),
            ));
        }
        let (baseline, values) = (theme.baseline_values(), theme.values());
        let keys: BTreeSet<&String> = baseline.keys().chain(values.keys()).collect();
        for key in keys {
            if baseline.get(key) == values.get(key) {
                continue;
            }
            let group = self.theme_group(key);
            pieces.push(Piece::value(
                RecapId::ThemeValue(key.clone()),
                self.value_detail(key, baseline, values, false),
                (group.group, group.scope),
            ));
        }
        pieces
    }

    /// One value of the Theme (`inherited` false) or of a layer (`inherited` true), read as the pages
    /// read it (`Phosphor`, `#b853ca`, `Pill`), with its swatch when it is a colour. A value
    /// the Theme does not hold is the registry's default; one a layer does not hold comes from below
    /// it, and reads `default`.
    fn value_detail(&self, key: &str, was: &Values, is: &Values, inherited: bool) -> RecapDetail {
        let registry = self.registry();
        let side = |values: &Values| -> (String, Option<String>) {
            let raw = match (values.get(key), registry.param(key)) {
                (Some(raw), _) => raw.clone(),
                (None, Some(param)) if !inherited => param.default.clone(),
                (None, _) => return ("default".to_owned(), None),
            };
            let reading = read_value(registry, values, key, &raw);
            let text = if reading.unreadable || reading.text.is_empty() {
                raw.trim().to_owned()
            } else {
                reading.text
            };
            (text, reading.swatch.as_deref().and_then(hex_of))
        };
        let ((before, before_swatch), (after, after_swatch)) = (side(was), side(is));
        let (path, label) = self.theme_path(key);
        RecapDetail {
            line: ChangeLine {
                label,
                before,
                after,
            },
            path,
            before_swatch,
            after_swatch,
        }
    }

    // -- Layers -------------------------------------------------------------------------------------

    /// The layers written in Carve, under the heading `Layer dock-right`, told where it applies:
    /// one item for the layer itself when it is created, renamed or removed, and one per value, which
    /// requires it. A layer started with no setting is not here: there is nothing to save. A layer
    /// emptied or removed says it goes, and its values are not told one by one.
    fn layer_pieces(&self) -> Vec<Piece> {
        let mut pieces = Vec::new();
        for id in self.layers().dirty_ids() {
            let (was, is) = (self.layer_saved_values(id), self.layer_values(id));
            let name = self.layer_name(id);
            let scope = self
                .layer_card(id)
                .targets
                .split(", ")
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(", ");
            // Outside `All settings` a layer of the Library is `Layer {name}`, or the own look of
            // an object.
            let object = matches!(
                self.layer_kind(id),
                crate::all_settings::LayerKind::Object(_)
            );
            let place = (
                if object {
                    format!("{}'s own look", self.layer_title(id))
                } else {
                    crate::all_settings::layer_words(&name)
                },
                if scope.is_empty() {
                    "Nowhere yet".to_owned()
                } else {
                    scope
                },
            );
            let gone = is.is_empty() && !self.layers().is_started(id);
            let renamed = self
                .layers()
                .baseline_name(id)
                .is_some_and(|saved| self.layers().name(id).is_some_and(|own| own != saved));
            let layer = if gone {
                Some(
                    if object {
                        "Own look removed"
                    } else {
                        "Theme layer removed"
                    }
                    .to_owned(),
                )
            } else if self.layers().is_started(id) {
                Some(
                    if object {
                        "Own look started"
                    } else {
                        "Theme layer created"
                    }
                    .to_owned(),
                )
            } else if renamed {
                Some(format!(
                    "Renamed from {}",
                    self.layers().baseline_name(id).unwrap_or(id)
                ))
            } else {
                None
            };
            if let Some(sentence) = layer {
                pieces.push(Piece::new(
                    RecapId::Layer(id.to_owned()),
                    sentence,
                    place.clone(),
                ));
            }
            if gone {
                continue;
            }
            let keys: BTreeSet<&String> = was.keys().chain(is.keys()).collect();
            for key in keys.into_iter().filter(|key| was.get(*key) != is.get(*key)) {
                pieces.push(Piece::value(
                    RecapId::LayerValue {
                        layer: id.to_owned(),
                        key: key.clone(),
                    },
                    self.value_detail(key, was, is, true),
                    place.clone(),
                ));
            }
        }
        pieces
    }

    // -- Effects ----------------------------------------------------------------------------------

    fn effects_pieces(&self) -> Vec<Piece> {
        let effects = self.effects();
        let display = |id: &str| {
            effects
                .draft()
                .effects
                .iter()
                .chain(effects.baseline().effects.iter())
                .find(|effect| effect["id"] == id)
                .and_then(|effect| effect["name"].as_str())
                .map_or_else(|| id.to_owned(), str::to_owned)
        };
        let before = keyed_assignments(&effects.baseline().assignments);
        let after = keyed_assignments(&effects.draft().assignments);
        let find = |list: &'_ [(String, Value)], key: &str| {
            list.iter()
                .find(|(candidate, _)| candidate == key)
                .map(|(_, value)| value.clone())
        };
        let keys: BTreeSet<&str> = before
            .iter()
            .chain(after.iter())
            .map(|(key, _)| key.as_str())
            .collect();
        let mut pieces = Vec::new();
        for key in keys {
            let (was, is) = (find(&before, key), find(&after, key));
            if was == is {
                continue;
            }
            let name = display(key);
            // An Effect whose settings changed is told setting by setting (owner's reviews of
            // 26 Nov), as everything else in the sheet: in the section `Effects`, `Dock
            // magnification › Enabled  on → off`, the old value then the new one; what one Bar
            // or Dock keeps of its own names it (`Bar systray drag motion › Top bar › Enabled`). The
            // box is the Effect's: its assignment is saved whole.
            if let (Some(then), Some(now)) = (&was, &is) {
                // What the Effect declares for a setting: its name on screen, and the value it has
                // while nothing is written for it.
                let catalog = self.effects_catalog();
                let declared = |setting: &str| {
                    catalog
                        .effect(key)?
                        .params
                        .iter()
                        .find(|spec| spec.name == setting)
                        .map(|spec| (spec.label.clone(), spec.default.clone()))
                };
                let lines = assignment_lines(then, now, &declared);
                if !lines.is_empty() {
                    // Where the change is told (owner's review of 26 Nov): what one Bar or Dock
                    // keeps of its own is a change of that object, listed under it as `Effects ›
                    // Bar systray drag motion › Enabled`; what the Effect is for every object it reaches
                    // is under `Effects`. An assignment is saved whole, so one that changed both
                    // ways stays one line under `Effects`, which then names the object.
                    let surfaces: BTreeSet<&String> = lines
                        .iter()
                        .filter_map(|(surface, _)| surface.as_ref())
                        .collect();
                    let generic = lines.iter().any(|(surface, _)| surface.is_none());
                    let own = match (generic, surfaces.len()) {
                        (false, 1) => surfaces.into_iter().next().cloned(),
                        _ => None,
                    };
                    let place = match &own {
                        Some(surface) => self.instance_place(surface),
                        None => (EFFECTS.to_owned(), effect_scope(now)),
                    };
                    // One line reads alone, so it names the Effect; several hang under a sentence
                    // that names it once, and say only what tells them apart (the object).
                    let alone = lines.len() == 1;
                    let mut details: Vec<RecapDetail> = lines
                        .into_iter()
                        .map(|(surface, line)| {
                            let mut detail = RecapDetail::from(line);
                            detail.path = match (&own, surface, alone) {
                                (Some(_), _, true) => format!("{EFFECTS} \u{203a} {name}"),
                                (None, Some(surface), true) => {
                                    format!("{name} \u{203a} {}", self.instance_place(&surface).0)
                                }
                                (None, None, true) => name.clone(),
                                (None, Some(surface), false) => self.instance_place(&surface).0,
                                (_, _, false) => String::new(),
                            };
                            detail
                        })
                        .collect();
                    let heading = match &own {
                        Some(_) => format!("{EFFECTS} \u{203a} {name}"),
                        None => name.clone(),
                    };
                    let id = RecapId::Effect(key.to_owned());
                    pieces.push(if details.len() == 1 {
                        let detail = details.remove(0);
                        let mut piece = Piece::new(id, detail.sentence(), place);
                        piece.value = Some(detail);
                        piece
                    } else {
                        let mut piece = Piece::new(
                            id,
                            format!("{heading}: {} settings changed", details.len()),
                            place,
                        );
                        piece.details = details;
                        piece
                    });
                    continue;
                }
            }
            let (sentence, scope) = match (&was, &is) {
                (None, Some(now)) => (
                    format!("Assigned to {}", effect_scope(now)),
                    effect_scope(now),
                ),
                (Some(then), None) => (
                    format!("Unassigned from {}", effect_scope(then)),
                    effect_scope(then),
                ),
                (Some(then), Some(now)) => {
                    let flipped = enabled(then) != enabled(now);
                    let others = without_enabled(then) != without_enabled(now);
                    let scope_moved = then.get("scope") != now.get("scope");
                    let sentence = if flipped && !others {
                        format!("Switched {}", if enabled(now) { "on" } else { "off" })
                    } else if scope_moved && !flipped {
                        format!("Scope: {} → {}", effect_scope(then), effect_scope(now))
                    } else if flipped {
                        format!(
                            "Switched {} and edited its settings",
                            if enabled(now) { "on" } else { "off" }
                        )
                    } else {
                        "Settings edited".to_owned()
                    };
                    (sentence, effect_scope(now))
                }
                (None, None) => continue,
            };
            pieces.push(Piece::new(
                RecapId::Effect(key.to_owned()),
                format!("{name}: {sentence}"),
                (EFFECTS.to_owned(), scope),
            ));
        }
        if pieces.is_empty()
            && before.iter().map(|(key, _)| key).collect::<Vec<_>>()
                != after.iter().map(|(key, _)| key).collect::<Vec<_>>()
        {
            pieces.push(Piece::new(
                RecapId::Effect(ORDER_KEY.to_owned()),
                "Reordered the Effects".to_owned(),
                (EFFECTS.to_owned(), DESKTOP.to_owned()),
            ));
        }
        for import in effects.imports() {
            pieces.push(Piece::new(
                RecapId::EffectImport(import.effect_id.clone()),
                format!("{}: Imported", display(&import.effect_id)),
                (EFFECTS.to_owned(), DESKTOP.to_owned()),
            ));
        }
        for id in effects.deletions() {
            pieces.push(Piece::new(
                RecapId::EffectDelete(id.clone()),
                format!("{}: Deleted from the library", display(id)),
                (EFFECTS.to_owned(), DESKTOP.to_owned()),
            ));
        }
        pieces
    }

    // -- Dependencies -----------------------------------------------------------------------------

    /// Fills [`RecapItem::requires`]: an Effect needs the new instances it names (and the archive
    /// it imports), and the removal of an instance needs the Effects that no longer name it.
    fn link_dependencies(&self, items: &mut [RecapItem]) {
        let (baseline, draft) = (self.config().baseline(), self.config().draft());
        let names = |config: &Value| -> BTreeSet<String> {
            config
                .get("surface")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|surface| surface.get("name").and_then(Value::as_str))
                .map(str::to_owned)
                .collect()
        };
        let (was, is) = (names(baseline), names(draft));
        let instance = |name: &str| RecapId::Config(format!("surface[{name}]"));
        let effects = self.effects();
        let find = |list: &[Value], key: &str| {
            keyed_assignments(list)
                .into_iter()
                .find(|(candidate, _)| candidate == key)
                .map(|(_, value)| value)
        };
        let mut links: Vec<(RecapId, RecapId)> = Vec::new();
        for item in items.iter() {
            match &item.id {
                RecapId::Effect(key) => {
                    let now = find(&effects.draft().assignments, key);
                    let then = find(&effects.baseline().assignments, key);
                    let refs_now = now.as_ref().map(assignment_refs).unwrap_or_default();
                    let refs_then = then.as_ref().map(assignment_refs).unwrap_or_default();
                    for name in refs_now
                        .iter()
                        .filter(|name| is.contains(*name) && !was.contains(*name))
                    {
                        links.push((item.id.clone(), instance(name)));
                    }
                    for name in refs_then
                        .iter()
                        .filter(|name| was.contains(*name) && !is.contains(*name))
                    {
                        if !refs_now.contains(name) {
                            links.push((instance(name), item.id.clone()));
                        }
                    }
                    if now.is_some() {
                        links.push((item.id.clone(), RecapId::EffectImport(key.clone())));
                    }
                }
                RecapId::EffectDelete(key) => {
                    if find(&effects.draft().assignments, key).is_none() {
                        links.push((item.id.clone(), RecapId::Effect(key.clone())));
                    }
                }
                // A layer started on an instance that does not exist yet needs the instance.
                RecapId::Layer(layer) => {
                    for name in self.composition().targets_of(layer).unwrap_or_default() {
                        if is.contains(name) && !was.contains(name) {
                            links.push((item.id.clone(), instance(name)));
                        }
                    }
                }
                // A value of a layer started here is saved with its creation; that of a layer
                // only renamed does not need the new name.
                RecapId::LayerValue { layer, .. } if self.layers().is_started(layer) => {
                    links.push((item.id.clone(), RecapId::Layer(layer.clone())));
                }
                // The list of layers names a layer started here only once it is created.
                RecapId::Layers => {
                    for layer in self.layers().started() {
                        links.push((item.id.clone(), RecapId::Layer(layer.to_owned())));
                    }
                }
                _ => {}
            }
        }
        let known: BTreeSet<RecapId> = items.iter().map(|item| item.id.clone()).collect();
        for (item, required) in links {
            if !known.contains(&required) || item == required {
                continue;
            }
            if let Some(item) = items.iter_mut().find(|candidate| candidate.id == item)
                && !item.requires.contains(&required)
            {
                item.requires.push(required);
            }
        }
    }
}

fn kind_word(kind: Option<ObjectKind>) -> &'static str {
    kind.map_or("surface", ObjectKind::singular)
}

/// How many modules an instance declares, in any zone, those in standby included: what removing it
/// takes with it.
fn modules_of(instance: &Value) -> usize {
    ZONES
        .iter()
        .filter_map(|zone| instance.get(*zone).and_then(Value::as_array))
        .map(Vec::len)
        .sum()
}

/// `Removes Dock dock-main and its 3 modules`: the object, and what goes with it.
fn removal_sentence(kind: &str, name: &str, modules: usize) -> String {
    match modules {
        0 => format!("Removes {kind} {name}"),
        1 => format!("Removes {kind} {name} and its 1 module"),
        n => format!("Removes {kind} {name} and its {n} modules"),
    }
}

/// The popups an Effect can reach, as its scope names them and as its page labels their switches.
const POPUP_KINDS: [(&str, &str); 3] = [
    ("flyout", "Flyouts"),
    ("panel", "Panels"),
    ("overlay", "Overlays"),
];

/// The section of the sheet that holds the changes of the Effects (owner's review of 26 Nov).
pub const EFFECTS: &str = "Effects";

/// What changed between two states of the assignment of an Effect, one line per setting, the old
/// value then the new one: its switch (`Enabled`), where it applies, each of its settings
/// (`parameters`), and what a Bar or a Dock keeps of its own (`overrides.<name>`), whose line comes
/// with the name of that object. `declared` gives the name and the default of a setting of the
/// Effect. A value an object does not hold is the Effect's own: `on → off`,
/// never `default → edited`.
fn assignment_lines(
    then: &Value,
    now: &Value,
    declared: &dyn Fn(&str) -> Option<(String, Value)>,
) -> Vec<(Option<String>, ChangeLine)> {
    let label = |key: &str| {
        declared(key)
            .map(|(label, _)| label)
            .filter(|label| !label.is_empty())
            .unwrap_or_else(|| capitalised(&key.replace(['_', '-'], " ")))
    };
    let keys_of = |value: Option<&Value>| -> BTreeSet<String> {
        value
            .and_then(Value::as_object)
            .map(|table| table.keys().cloned().collect())
            .unwrap_or_default()
    };
    let line = |label: String, was: Option<&Value>, is: Option<&Value>| ChangeLine {
        label,
        before: describe_value(was),
        after: describe_value(is),
    };
    let mut lines: Vec<(Option<String>, ChangeLine)> = Vec::new();
    // The switch: absent, an assignment is on.
    let on = |assignment: &Value| Value::Bool(enabled(assignment));
    if enabled(then) != enabled(now) {
        lines.push((
            None,
            line("Enabled".to_owned(), Some(&on(then)), Some(&on(now))),
        ));
    }
    if then.get("scope") != now.get("scope") {
        // The popups an Effect reaches are chosen one by one (`Flyouts`, `Panels`, `Overlays`): each
        // one turned on or off is its own line, as its switch on the page. Told as one sentence,
        // both sides read `Flyouts, Panels and Overlays` (owner's review of 26 Nov).
        let popups = |assignment: &Value| -> Option<Vec<String>> {
            let scope = assignment.get("scope")?;
            (scope.get("kind")?.as_str()? == "presentations").then(|| {
                match scope.get("kinds").and_then(Value::as_array) {
                    Some(kinds) => kinds
                        .iter()
                        .filter_map(|kind| kind.as_str().map(str::to_owned))
                        .collect(),
                    // No list: all of them.
                    None => POPUP_KINDS
                        .iter()
                        .map(|(kind, _)| (*kind).to_owned())
                        .collect(),
                }
            })
        };
        match (popups(then), popups(now)) {
            (Some(was), Some(is)) => {
                for (kind, label) in POPUP_KINDS {
                    let (before, after) = (
                        was.iter().any(|own| own == kind),
                        is.iter().any(|own| own == kind),
                    );
                    if before != after {
                        lines.push((
                            None,
                            line(
                                (*label).to_owned(),
                                Some(&Value::Bool(before)),
                                Some(&Value::Bool(after)),
                            ),
                        ));
                    }
                }
            }
            _ => lines.push((
                None,
                ChangeLine {
                    label: "Applies to".to_owned(),
                    before: effect_scope(then),
                    after: effect_scope(now),
                },
            )),
        }
    }
    // The value of a setting of the Effect: what is written, else what the Effect declares.
    let own = |assignment: &'_ Value, key: &str| -> Option<Value> {
        assignment
            .get("parameters")
            .and_then(|table| table.get(key))
            .cloned()
            .or_else(|| declared(key).map(|(_, default)| default))
    };
    let parameters: BTreeSet<String> = keys_of(then.get("parameters"))
        .into_iter()
        .chain(keys_of(now.get("parameters")))
        .collect();
    for key in &parameters {
        let (was, is) = (own(then, key), own(now, key));
        if was != is {
            lines.push((None, line(label(key), was.as_ref(), is.as_ref())));
        }
    }
    // What an object keeps of its own: read against what the Effect gives it without.
    let kept = |assignment: &'_ Value, surface: &str| -> Option<Value> {
        assignment.get("overrides")?.get(surface).cloned()
    };
    let surfaces: BTreeSet<String> = keys_of(then.get("overrides"))
        .into_iter()
        .chain(keys_of(now.get("overrides")))
        .collect();
    for surface in surfaces {
        let (was, is) = (kept(then, &surface), kept(now, &surface));
        if was == is {
            continue;
        }
        let switch = |assignment: &Value, own: &Option<Value>| {
            own.as_ref()
                .and_then(|own| own.get("enabled"))
                .and_then(Value::as_bool)
                .unwrap_or_else(|| enabled(assignment))
        };
        let (before, after) = (switch(then, &was), switch(now, &is));
        if before != after {
            lines.push((
                Some(surface.clone()),
                line(
                    "Enabled".to_owned(),
                    Some(&Value::Bool(before)),
                    Some(&Value::Bool(after)),
                ),
            ));
        }
        let inner: BTreeSet<String> = keys_of(was.as_ref().and_then(|own| own.get("parameters")))
            .into_iter()
            .chain(keys_of(is.as_ref().and_then(|own| own.get("parameters"))))
            .collect();
        for key in inner {
            let value = |assignment: &Value, held: &Option<Value>| -> Option<Value> {
                held.as_ref()
                    .and_then(|held| held.get("parameters"))
                    .and_then(|table| table.get(&key))
                    .cloned()
                    .or_else(|| own(assignment, &key))
            };
            let (before, after) = (value(then, &was), value(now, &is));
            if before != after {
                lines.push((
                    Some(surface.clone()),
                    line(label(&key), before.as_ref(), after.as_ref()),
                ));
            }
        }
    }
    lines
}

/// The two sides of a change as the sheet shows them apart: `110 px` and `96 px`, `off` and `on`.
fn change_sides(
    before: Option<&Value>,
    after: Option<&Value>,
    param: Option<&ConfigParam>,
) -> (String, String) {
    let show = |value: Option<&Value>| match (value, param) {
        (Some(Value::String(text)), Some(param)) => param
            .value_labels
            .iter()
            .flatten()
            .find(|(candidate, _)| candidate == text)
            .map_or_else(|| describe_value(value), |(_, label)| label.clone()),
        _ => describe_value(value),
    };
    let numeric = matches!(after, Some(Value::Number(_)))
        && before.is_none_or(|before| before.is_number() || before.is_null());
    match param
        .and_then(|param| param.unit.as_deref())
        .filter(|_| numeric)
    {
        Some(unit) => {
            let side = |value: Option<&Value>| match value {
                Some(Value::Number(_)) => format!("{} {unit}", show(value)),
                _ => show(value),
            };
            (side(before), side(after))
        }
        None => (show(before), show(after)),
    }
}

/// "Thickness 110 → 96 px", "Show percentage: off → on".
fn change_sentence(
    label: &str,
    before: Option<&Value>,
    after: Option<&Value>,
    param: Option<&ConfigParam>,
) -> String {
    let show = |value: Option<&Value>| match (value, param) {
        (Some(Value::String(text)), Some(param)) => param
            .value_labels
            .iter()
            .flatten()
            .find(|(candidate, _)| candidate == text)
            .map_or_else(|| describe_value(value), |(_, label)| label.clone()),
        _ => describe_value(value),
    };
    let numeric = matches!(after, Some(Value::Number(_)))
        && before.is_none_or(|before| before.is_number() || before.is_null());
    let unit = param
        .and_then(|param| param.unit.as_deref())
        .filter(|_| numeric);
    match unit {
        Some(unit) => format!("{label} {} → {} {unit}", show(before), show(after)),
        None => format!("{label}: {} → {}", show(before), show(after)),
    }
}

fn enabled(assignment: &Value) -> bool {
    assignment
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

fn without_enabled(assignment: &Value) -> Value {
    let mut copy = assignment.clone();
    if let Some(map) = copy.as_object_mut() {
        map.remove("enabled");
    }
    copy
}

/// The instances an assignment names: its `surfaces` scope and its per-instance overrides.
fn assignment_refs(assignment: &Value) -> BTreeSet<String> {
    let scoped = assignment
        .pointer("/scope/ids")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|id| id.as_str().map(str::to_owned));
    let overridden = assignment
        .get("overrides")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|overrides| overrides.keys().cloned());
    scoped.chain(overridden).collect()
}

/// A `per_kind` scope in words: `All Docks, top-bar`.
pub(crate) fn per_kind_words(scope: &Value) -> String {
    let words = |key: &str| -> Vec<String> {
        scope[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    };
    let every = words("all").into_iter().map(|kind| match kind.as_str() {
        "bar" => "All Bars".to_owned(),
        "dock" => "All Docks".to_owned(),
        other => other.to_owned(),
    });
    every.chain(words("ids")).collect::<Vec<_>>().join(", ")
}

/// What an assignment reaches, in the words of the Effects scope.
fn effect_scope(assignment: &Value) -> String {
    match assignment
        .pointer("/scope/kind")
        .and_then(Value::as_str)
        .unwrap_or_default()
    {
        "all_bars" => "All Bars".to_owned(),
        "all_docks" => "All Docks".to_owned(),
        "all_surfaces" => "All Docks and Bars".to_owned(),
        "all_notification_panels" => "Notification panel".to_owned(),
        "presentations" => "Flyouts, Panels and Overlays".to_owned(),
        "surfaces" => {
            let ids: Vec<String> = assignment
                .pointer("/scope/ids")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|id| id.as_str().map(str::to_owned))
                .collect();
            format!("Only {}", ids.join(", "))
        }
        "per_kind" => per_kind_words(&assignment["scope"]),
        _ => DESKTOP.to_owned(),
    }
}

#[cfg(test)]
mod removal_tests {
    use serde_json::json;

    use super::*;

    /// Owner's review of 26 Nov: `Overlays` turned off read `Flyouts, Panels and Overlays →
    /// Flyouts, Panels and Overlays`, the same words on both sides.
    #[test]
    fn a_popup_an_effect_no_longer_reaches_is_told_by_its_name() {
        let then = json!({ "effect": "motion", "enabled": true,
            "scope": { "kind": "presentations", "kinds": ["flyout", "panel", "overlay"] } });
        let now = json!({ "effect": "motion", "enabled": true,
            "scope": { "kind": "presentations", "kinds": ["flyout", "panel"] } });
        let lines = assignment_lines(&then, &now, &|_| None);
        let told: Vec<(&str, &str, &str)> = lines
            .iter()
            .map(|(_, line)| {
                (
                    line.label.as_str(),
                    line.before.as_str(),
                    line.after.as_str(),
                )
            })
            .collect();
        assert_eq!(told, [("Overlays", "on", "off")]);
        // No list is all of them.
        let all = json!({ "effect": "motion", "enabled": true,
            "scope": { "kind": "presentations" } });
        let lines = assignment_lines(&all, &now, &|_| None);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].1.label, "Overlays");
        // Another kind of scope still reads as a sentence, whose two sides differ.
        let docks =
            json!({ "effect": "motion", "enabled": true, "scope": { "kind": "all_docks" } });
        let lines = assignment_lines(&docks, &now, &|_| None);
        assert_eq!(lines.len(), 1);
        assert_ne!(lines[0].1.before, lines[0].1.after);
    }

    #[test]
    fn a_removed_object_says_what_it_takes_with_it() {
        assert_eq!(
            removal_sentence("Dock", "dock-main", 3),
            "Removes Dock dock-main and its 3 modules"
        );
        assert_eq!(
            removal_sentence("Bar", "main", 1),
            "Removes Bar main and its 1 module"
        );
        assert_eq!(removal_sentence("Dock", "empty", 0), "Removes Dock empty");
    }

    #[test]
    fn the_modules_of_an_instance_are_counted_in_every_zone() {
        let dock = json!({
            "type": "dock",
            "start": ["start", { "type": "clock", "enabled": false }],
            "center": ["applications"],
            "end": [],
        });
        assert_eq!(modules_of(&dock), 3);
        assert_eq!(modules_of(&json!({ "type": "dock" })), 0);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_surface_that_goes_without_being_told_is_lost() {
        let baseline =
            json!({ "surface": [{ "name": "main" }, { "name": "side" }, { "type": "bar" }] });
        let sent = json!({ "surface": [{ "name": "side" }] });
        assert_eq!(lost_surfaces(&baseline, &sent, &|_| false), ["main"]);
        assert!(lost_surfaces(&baseline, &sent, &|name| name == "main").is_empty());
        assert!(lost_surfaces(&baseline, &baseline, &|_| false).is_empty());
        assert_eq!(
            lost_surfaces(&baseline, &json!({}), &|_| false),
            ["main", "side"]
        );
    }
}
