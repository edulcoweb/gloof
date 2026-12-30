//! The updates to the Themes and layers gloof ships, answered in the page `Updates` (amended on
//! November 10, 2026), without GPUI.
//!
//! The core compares, key by key, the document gloof ships now, the one the user accepted last and the
//! user's own; its answer is in the snapshot ([`crate::library::ThemeUpdate`]). This module turns it
//! into the readable sections of the page and carries the answers, which all live in the draft until
//! the one Save:
//!
//! - **`Update`** takes what gloof changes, and the conflicts the user gave to gloof (`Use gloof's`),
//!   to the draft. On the desktop the preview shows it at once; a Theme that is not in use changes
//!   nothing on screen, and the core applies it at the Save.
//! - **`Keep mine`** changes no setting: at the Save the reference moves, and this version is not
//!   offered again.
//! - **`Update all`** answers `Update` for every Theme still waiting. It settles no conflict.
//! - **`Go back`**, once an update is saved, brings back the document and the reference from
//!   before it, through the same draft.
//!
//! Each answer has its `Undo` until the Save, and `Discard` takes them all back. The Save sends them
//! as `theme_updates` ([`crate::save::ThemeUpdateParams`]).

use std::collections::{BTreeMap, BTreeSet};

use crate::engine::Values;
use crate::library::{ThemeEntry, ThemeUpdate};
use crate::registry::Registry;
use crate::state::{OpenDocumentError, SettingsModel};
use crate::theme_editor::look::reading::read_value;

/// What the user answered to an update, until the Save.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum UpdateAnswer {
    /// `Update`: what gloof changes goes to the draft.
    Update,
    /// `Keep mine`: nothing changes, the version is not offered again.
    Keep,
    /// `Go back`: the document from before the last update comes back.
    Back,
}

impl UpdateAnswer {
    /// The word `settings.save` carries.
    pub fn wire(self) -> &'static str {
        match self {
            Self::Update => "update",
            Self::Keep => "keep",
            Self::Back => "back",
        }
    }
}

/// A value as the page says it: `38 px`, `66%`, `Accent`, with the color a swatch paints when it is
/// one (the view resolves what it still refers to).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReadableValue {
    pub text: String,
    pub swatch: Option<String>,
}

/// A setting the update changes: `Dock · Icon size  35 px → 38 px`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateLine {
    /// The object the setting belongs to: `Dock`, `Status bar`.
    pub object: String,
    /// The setting: `Icon size`.
    pub setting: String,
    pub before: ReadableValue,
    pub after: ReadableValue,
}

/// A setting the user changed that gloof changes too: it stays the user's, unless they choose
/// `Use gloof's` on its line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictLine {
    pub key: String,
    pub object: String,
    pub setting: String,
    pub yours: ReadableValue,
    pub proposed: ReadableValue,
    /// `Use gloof's` was chosen: the update takes gloof's value for it.
    pub use_gloofs: bool,
}

/// A setting of the user's that the update does not touch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MineLine {
    pub object: String,
    pub setting: String,
    pub value: ReadableValue,
}

/// The group a Theme is listed in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateGroup {
    /// `ON YOUR DESKTOP`: the base or a layer that is on, in the draft's composition.
    OnYourDesktop,
    /// `NOT IN USE`.
    NotInUse,
}

impl UpdateGroup {
    pub fn title(self) -> &'static str {
        match self {
            Self::OnYourDesktop => "ON YOUR DESKTOP",
            Self::NotInUse => "NOT IN USE",
        }
    }
}

/// The section of one Theme or layer in `Updates › Themes`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeUpdateSection {
    pub id: String,
    pub name: String,
    pub layer: bool,
    /// The gloof release that ships the update, none until one is packaged. The versions of
    /// the documents are not shown: they never change for what gloof ships.
    pub shipped_in: Option<String>,
    pub group: UpdateGroup,
    pub changes: Vec<UpdateLine>,
    pub conflicts: Vec<ConflictLine>,
    pub mine: Vec<MineLine>,
    /// The answer given in the draft, if any: the section is then one line with `Undo`.
    pub answer: Option<UpdateAnswer>,
}

impl ThemeUpdateSection {
    /// The user changed this Theme: it has conflicts or settings of their own.
    pub fn is_modified(&self) -> bool {
        !self.conflicts.is_empty() || !self.mine.is_empty()
    }

    /// Where the update comes from, beside the name: `from gloof 0.1.0-beta.11`. `None` until the
    /// release is packaged: the header then says the number of changes alone.
    pub fn origin(&self) -> Option<String> {
        self.shipped_in
            .as_deref()
            .map(|version| format!("from gloof {version}"))
    }

    /// What follows the versions in the header: where the Theme is, or whose it is.
    pub fn tag(&self) -> &'static str {
        match (self.group, self.layer) {
            (UpdateGroup::OnYourDesktop, true) => "Theme layer",
            (UpdateGroup::OnYourDesktop, false) => "Theme",
            (UpdateGroup::NotInUse, _) if self.is_modified() => "Changed by you",
            (UpdateGroup::NotInUse, _) => "As shipped",
        }
    }

    /// The folded header's summary: `3 changes · 1 stays yours`.
    pub fn summary(&self) -> String {
        let mut summary = plural(self.changes.len(), "change");
        if !self.conflicts.is_empty() {
            summary.push_str(&format!(" · {} stays yours", self.conflicts.len()));
        }
        summary
    }

    /// The number of settings `Update` takes: the changes and the conflicts given to gloof.
    pub fn taken(&self) -> usize {
        self.changes.len()
            + self
                .conflicts
                .iter()
                .filter(|conflict| conflict.use_gloofs)
                .count()
    }

    /// The sentence beside `Keep mine` and `Update`: what `Update` does.
    pub fn consequence(&self) -> String {
        let taken = self.taken();
        let them = if taken == 1 { "it" } else { "them" };
        match self.group {
            UpdateGroup::OnYourDesktop => format!(
                "Update adds {}: your desktop previews {them}, Save keeps {them}.",
                plural(taken, "change")
            ),
            UpdateGroup::NotInUse => format!(
                "Update adds {}, and Save keeps {them}. {} is not in use, so nothing moves on your desktop.",
                plural(taken, "change"),
                self.name
            ),
        }
    }

    /// The line that replaces the section once it is answered.
    pub fn answered_line(&self) -> Option<String> {
        Some(match self.answer? {
            UpdateAnswer::Update => format!(
                "{} takes the update in your unsaved changes. Save keeps it.",
                self.name
            ),
            UpdateAnswer::Keep => format!(
                "{} stays as it is. This update will not be offered again.",
                self.name
            ),
            UpdateAnswer::Back => return None,
        })
    }
}

/// A line of `History`: an update that was saved, which `Go back` can still undo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateHistoryLine {
    pub id: String,
    pub name: String,
    /// The day it was saved, as the core wrote it (`2026-11-10`).
    pub date: String,
    /// The gloof release that shipped what the update took, none for an update saved by an
    /// earlier build.
    pub shipped_in: Option<String>,
    /// `Go back` is in the draft: the line says so, with `Undo`.
    pub going_back: bool,
}

impl UpdateHistoryLine {
    /// `Today · Daylight from gloof 0.1.0-beta.11 · updated`, or `Today · Daylight · updated`
    /// without a release, with `today` as `YYYY-MM-DD`.
    pub fn text(&self, today: &str) -> String {
        let origin = self
            .shipped_in
            .as_deref()
            .map(|version| format!(" from gloof {version}"))
            .unwrap_or_default();
        format!(
            "{} · {}{origin} · updated",
            day_words(&self.date, today),
            self.name
        )
    }

    /// `Daylight as it was before the update is back in your unsaved changes. Save keeps it.`
    pub fn going_back_text(&self) -> String {
        format!(
            "{} as it was before the update is back in your unsaved changes. Save keeps it.",
            self.name
        )
    }

    /// `Go back`: the line names the Theme and the update already.
    pub fn go_back_label(&self) -> String {
        "Go back".to_owned()
    }
}

/// Why an answer did nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AnswerError {
    /// There is no update waiting for it, or it was already answered.
    NoUpdate,
    /// There is nothing to go back to.
    NoHistory,
    /// The Theme document is not the one being modified, and the one that is has unsaved changes.
    Busy,
    Open(OpenDocumentError),
}

impl AnswerError {
    pub fn words(&self) -> &'static str {
        match self {
            Self::NoUpdate => "There is no update waiting for it.",
            Self::NoHistory => "There is nothing to go back to.",
            Self::Busy | Self::Open(_) => {
                "Save or discard your unsaved Theme changes first, then answer the update."
            }
        }
    }
}

/// `1 change`, `3 changes`.
fn plural(count: usize, word: &str) -> String {
    format!("{count} {word}{}", if count == 1 { "" } else { "s" })
}

/// `Today`, `Yesterday`, or `Nov 8` (with the year when it is not this one), for `YYYY-MM-DD` dates.
/// A date that does not read is shown as it is.
pub fn day_words(date: &str, today: &str) -> String {
    let parse = |text: &str| -> Option<(i32, u32, u32)> {
        let mut parts = text.splitn(3, '-');
        Some((
            parts.next()?.parse().ok()?,
            parts.next()?.parse().ok()?,
            parts.next()?.parse().ok()?,
        ))
    };
    let (Some(day), Some(now)) = (parse(date), parse(today)) else {
        return date.to_owned();
    };
    if day == now {
        return "Today".to_owned();
    }
    if days_from_civil(now) - days_from_civil(day) == 1 {
        return "Yesterday".to_owned();
    }
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let month = MONTHS
        .get(day.1.saturating_sub(1) as usize)
        .copied()
        .unwrap_or("?");
    if day.0 == now.0 {
        format!("{month} {}", day.2)
    } else {
        format!("{month} {}, {}", day.2, day.0)
    }
}

/// Days since 1970-01-01 of a civil date (Howard Hinnant's algorithm).
fn days_from_civil((year, month, day): (i32, u32, u32)) -> i64 {
    let year = i64::from(year) - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month = i64::from(month);
    let day_of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The object and the setting of a key: `Dock` and `Icon size` for `dock.items.icon-size`. The
/// object is the label of the root node; the setting, the label of the parameter.
fn object_and_setting(registry: &Registry, key: &str) -> (String, String) {
    let root = key.split('.').next().unwrap_or(key);
    let object = registry
        .node(root)
        .map(|node| node.label.clone())
        .filter(|label| !label.is_empty())
        .unwrap_or_else(|| root.to_owned());
    let setting = registry
        .param(key)
        .map(|param| param.label.clone())
        .filter(|label| !label.is_empty())
        .unwrap_or_else(|| key.to_owned());
    (object, setting)
}

/// A value of `key` as the page says it. `None` is the registry default.
pub(crate) fn readable(
    registry: &Registry,
    values: &Values,
    key: &str,
    raw: Option<&String>,
) -> ReadableValue {
    let raw = match raw {
        Some(raw) => raw.clone(),
        None => match registry.param(key) {
            Some(param) => param.default.clone(),
            None => {
                return ReadableValue {
                    text: "default".to_owned(),
                    swatch: None,
                };
            }
        },
    };
    let reading = read_value(registry, values, key, &raw);
    ReadableValue {
        text: reading.text,
        swatch: reading.swatch,
    }
}

impl SettingsModel {
    /// The answer the draft holds for `id`, if any.
    pub fn update_answer(&self, id: &str) -> Option<UpdateAnswer> {
        self.update_answers.get(id).copied()
    }

    /// The update waiting for a Theme or layer, unless the draft has already answered it: the badge
    /// of the Library, the mark of Composition and the counter of the sidebar.
    pub fn update_waiting(&self, id: &str) -> Option<&ThemeUpdate> {
        if self.update_answers.contains_key(id) {
            return None;
        }
        self.library()?.theme(id)?.update.as_ref()
    }

    /// The Theme or layer is part of the composition of the draft: the base, or a layer that is on.
    pub fn update_is_on_desktop(&self, id: &str) -> bool {
        let composition = self.composition();
        composition.draft().base.as_deref() == Some(id)
            || composition
                .layer_slots()
                .iter()
                .any(|slot| slot.id == id && slot.enabled)
    }

    /// The Themes and layers that have an update, answered or not: the desktop first (the base, then
    /// the layers in order), then the rest in the order of the library.
    fn update_ids(&self) -> Vec<String> {
        let Some(library) = self.library() else {
            return Vec::new();
        };
        let composition = self.composition();
        let mut ids: Vec<String> = composition
            .draft()
            .base
            .iter()
            .cloned()
            .chain(
                composition
                    .layer_slots()
                    .iter()
                    .filter(|slot| slot.enabled)
                    .map(|slot| slot.id.clone()),
            )
            .collect();
        let mut seen: BTreeSet<String> = ids.iter().cloned().collect();
        for entry in &library.themes {
            if seen.insert(entry.id.clone()) {
                ids.push(entry.id.clone());
            }
        }
        ids.into_iter()
            .filter(|id| {
                library
                    .theme(id)
                    .is_some_and(|entry| entry.update.is_some())
            })
            .collect()
    }

    /// The Themes and layers whose update waits for an answer, in the order of the page.
    pub fn updates_waiting(&self) -> Vec<String> {
        self.update_ids()
            .into_iter()
            .filter(|id| !self.update_answers.contains_key(id))
            .collect()
    }

    /// The number the sidebar shows on `Updates`.
    pub fn theme_updates_waiting(&self) -> usize {
        self.updates_waiting().len()
    }

    /// The sections of `Updates › Themes`, answered or not, in the order of the page.
    pub fn theme_update_sections(&self) -> Vec<ThemeUpdateSection> {
        self.update_ids()
            .iter()
            .filter_map(|id| self.theme_update_section(id))
            .collect()
    }

    /// The section of `id`, with the labels and values the page reads (never a raw key).
    pub fn theme_update_section(&self, id: &str) -> Option<ThemeUpdateSection> {
        let entry = self.library()?.theme(id)?;
        let update = entry.update.as_ref()?;
        let registry = self.registry();
        let values = &entry.values;
        let chosen = self.use_shipped.get(id);
        Some(ThemeUpdateSection {
            id: id.to_owned(),
            name: entry.name.clone(),
            layer: entry.is_layer(),
            shipped_in: update
                .shipped_in
                .clone()
                .filter(|version| !version.is_empty()),
            group: if self.update_is_on_desktop(id) {
                UpdateGroup::OnYourDesktop
            } else {
                UpdateGroup::NotInUse
            },
            changes: update
                .changes
                .iter()
                .map(|change| {
                    let (object, setting) = object_and_setting(registry, &change.key);
                    UpdateLine {
                        object,
                        setting,
                        before: readable(registry, values, &change.key, change.before.as_ref()),
                        after: readable(registry, values, &change.key, change.after.as_ref()),
                    }
                })
                .collect(),
            conflicts: update
                .kept
                .iter()
                .map(|kept| {
                    let (object, setting) = object_and_setting(registry, &kept.key);
                    ConflictLine {
                        key: kept.key.clone(),
                        object,
                        setting,
                        yours: readable(registry, values, &kept.key, kept.yours.as_ref()),
                        proposed: readable(registry, values, &kept.key, kept.proposed.as_ref()),
                        use_gloofs: chosen.is_some_and(|keys| keys.contains(&kept.key)),
                    }
                })
                .collect(),
            mine: update
                .mine
                .iter()
                .map(|mine| {
                    let (object, setting) = object_and_setting(registry, &mine.key);
                    MineLine {
                        object,
                        setting,
                        value: readable(registry, values, &mine.key, mine.value.as_ref()),
                    }
                })
                .collect(),
            answer: self.update_answer(id),
        })
    }

    /// The lines of `History`: the saved updates `Go back` can still undo, in the order of the
    /// library.
    pub fn update_history(&self) -> Vec<UpdateHistoryLine> {
        let Some(library) = self.library() else {
            return Vec::new();
        };
        library
            .themes
            .iter()
            .filter_map(|entry| {
                let before = entry.before.as_ref()?;
                Some(UpdateHistoryLine {
                    id: entry.id.clone(),
                    name: entry.name.clone(),
                    date: before.date.clone(),
                    shipped_in: before
                        .shipped_in
                        .clone()
                        .filter(|version| !version.is_empty()),
                    going_back: self.update_answer(&entry.id) == Some(UpdateAnswer::Back),
                })
            })
            .collect()
    }

    /// `Use gloof's` (`on`) or `Keep 44 px` on a conflict of an update that is not answered yet.
    pub fn set_use_gloofs(&mut self, id: &str, key: &str, on: bool) -> Result<(), AnswerError> {
        let update = self.update_waiting(id).ok_or(AnswerError::NoUpdate)?;
        if !update.kept.iter().any(|kept| kept.key == key) {
            return Err(AnswerError::NoUpdate);
        }
        let keys = self.use_shipped.entry(id.to_owned()).or_default();
        if on {
            keys.insert(key.to_owned());
        } else {
            keys.remove(key);
            if keys.is_empty() {
                self.use_shipped.remove(id);
            }
        }
        Ok(())
    }

    /// The values `Update` writes, key by key: what gloof changes, and the conflicts given to gloof
    /// (`None`: the key is removed).
    fn update_writes(&self, id: &str, update: &ThemeUpdate) -> BTreeMap<String, Option<String>> {
        let chosen = self.use_shipped.get(id);
        update
            .changes
            .iter()
            .map(|change| (change.key.clone(), change.after.clone()))
            .chain(
                update
                    .kept
                    .iter()
                    .filter(|kept| chosen.is_some_and(|keys| keys.contains(&kept.key)))
                    .map(|kept| (kept.key.clone(), kept.proposed.clone())),
            )
            .collect()
    }

    /// The values `Undo` of `Update` puts back: what the Theme had before, key by key.
    fn update_reverts(&self, id: &str, update: &ThemeUpdate) -> BTreeMap<String, Option<String>> {
        let chosen = self.use_shipped.get(id);
        update
            .changes
            .iter()
            .map(|change| (change.key.clone(), change.before.clone()))
            .chain(
                update
                    .kept
                    .iter()
                    .filter(|kept| chosen.is_some_and(|keys| keys.contains(&kept.key)))
                    .map(|kept| (kept.key.clone(), kept.yours.clone())),
            )
            .collect()
    }

    /// Writes `writes` to the draft of `id`, a Theme or layer on the desktop: the layer draft, or
    /// the Theme document opened for it. `replace` sets the whole document instead.
    fn write_to_draft(
        &mut self,
        id: &str,
        layer: bool,
        writes: &BTreeMap<String, Option<String>>,
        replace: Option<Values>,
    ) -> Result<(), AnswerError> {
        let apply = |mut values: Values| {
            if let Some(whole) = &replace {
                return whole.clone();
            }
            for (key, value) in writes {
                match value {
                    Some(value) => {
                        values.insert(key.clone(), value.clone());
                    }
                    None => {
                        values.remove(key);
                    }
                }
            }
            values
        };
        if layer {
            self.open_layer(id);
            let values = apply(self.layer_values(id).clone());
            self.layers_mut().set_values(id, values);
        } else {
            self.open_document(id).map_err(|error| match error {
                OpenDocumentError::UnsavedDraft => AnswerError::Busy,
                other => AnswerError::Open(other),
            })?;
            let values = apply(self.theme().values().clone());
            self.theme_mut().set_values(values);
        }
        Ok(())
    }

    fn entry_of(&self, id: &str) -> Option<&ThemeEntry> {
        self.library()?.theme(id)
    }

    /// `Update`: what gloof changes, and the conflicts given to gloof, go to the draft. On the
    /// desktop the preview shows them; a Theme that is not in use changes nothing on screen.
    pub fn answer_update(&mut self, id: &str) -> Result<(), AnswerError> {
        let update = self
            .update_waiting(id)
            .ok_or(AnswerError::NoUpdate)?
            .clone();
        if self.update_is_on_desktop(id) {
            let layer = self.entry_of(id).is_some_and(ThemeEntry::is_layer);
            let writes = self.update_writes(id, &update);
            self.write_to_draft(id, layer, &writes, None)?;
        }
        self.update_answers
            .insert(id.to_owned(), UpdateAnswer::Update);
        Ok(())
    }

    /// `Keep mine`: nothing changes; at the Save this version is no longer offered.
    pub fn answer_keep(&mut self, id: &str) -> Result<(), AnswerError> {
        self.update_waiting(id).ok_or(AnswerError::NoUpdate)?;
        self.update_answers
            .insert(id.to_owned(), UpdateAnswer::Keep);
        Ok(())
    }

    /// `Update all`: `Update` for every Theme still waiting, with the `Use gloof's` already chosen.
    /// Returns how many were answered; the first refusal stops it, the others stay answered.
    pub fn answer_update_all(&mut self) -> Result<usize, AnswerError> {
        let waiting = self.updates_waiting();
        for id in &waiting {
            self.answer_update(id)?;
        }
        Ok(waiting.len())
    }

    /// `Go back`: the document from before the last saved update comes back to the draft.
    pub fn answer_go_back(&mut self, id: &str) -> Result<(), AnswerError> {
        if self.update_answers.contains_key(id) {
            return Err(AnswerError::NoHistory);
        }
        let (layer, before) = {
            let entry = self.entry_of(id).ok_or(AnswerError::NoHistory)?;
            let before = entry.before.as_ref().ok_or(AnswerError::NoHistory)?;
            (entry.is_layer(), before.values.clone())
        };
        if self.update_is_on_desktop(id) {
            self.write_to_draft(id, layer, &BTreeMap::new(), Some(before))?;
        }
        self.update_answers
            .insert(id.to_owned(), UpdateAnswer::Back);
        Ok(())
    }

    /// `Undo` of an answer: the draft is as it was before it. The section opens again.
    pub fn undo_update_answer(&mut self, id: &str) -> Result<(), AnswerError> {
        let answer = self
            .update_answers
            .get(id)
            .copied()
            .ok_or(AnswerError::NoUpdate)?;
        let on_desktop = self.update_is_on_desktop(id);
        let (layer, update, saved) = {
            let entry = self.entry_of(id).ok_or(AnswerError::NoUpdate)?;
            (entry.is_layer(), entry.update.clone(), entry.values.clone())
        };
        match answer {
            UpdateAnswer::Update if on_desktop => {
                if let Some(update) = &update {
                    let reverts = self.update_reverts(id, update);
                    self.write_to_draft(id, layer, &reverts, None)?;
                }
            }
            UpdateAnswer::Back if on_desktop => {
                self.write_to_draft(id, layer, &BTreeMap::new(), Some(saved))?;
            }
            _ => {}
        }
        self.update_answers.remove(id);
        Ok(())
    }

    /// The answers the draft holds, each with the sentence of the recap, in the order of the library:
    /// `Daylight: update from gloof 0.1.0-beta.11`. The versions of the documents are not said: they
    /// never change for what gloof ships.
    pub(crate) fn answered_updates(&self) -> Vec<(String, String)> {
        let Some(library) = self.library() else {
            return Vec::new();
        };
        library
            .themes
            .iter()
            .filter_map(|entry| {
                let answer = self.update_answers.get(&entry.id)?;
                let shipped_in = entry
                    .update
                    .as_ref()
                    .and_then(|update| update.shipped_in.as_deref())
                    .filter(|version| !version.is_empty());
                let sentence = match (answer, shipped_in) {
                    (UpdateAnswer::Update, Some(version)) => {
                        format!("{}: update from gloof {version}", entry.name)
                    }
                    (UpdateAnswer::Update, None) => format!("{}: update", entry.name),
                    (UpdateAnswer::Keep, _) => {
                        format!(
                            "{}: keep yours, this update is not offered again",
                            entry.name
                        )
                    }
                    (UpdateAnswer::Back, _) => {
                        format!("{}: back to before the update", entry.name)
                    }
                };
                Some((entry.id.clone(), sentence))
            })
            .collect()
    }

    /// The answers the Save sends, each with the conflicts given to gloof.
    pub(crate) fn theme_update_params(&self) -> BTreeMap<String, crate::save::ThemeUpdateParams> {
        self.update_answers
            .iter()
            .map(|(id, answer)| {
                let use_shipped = match answer {
                    UpdateAnswer::Update => self
                        .use_shipped
                        .get(id)
                        .map(|keys| keys.iter().cloned().collect())
                        .unwrap_or_default(),
                    _ => Vec::new(),
                };
                (
                    id.clone(),
                    crate::save::ThemeUpdateParams {
                        answer: answer.wire().to_owned(),
                        use_shipped,
                    },
                )
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_read_as_today_yesterday_or_a_short_date() {
        assert_eq!(day_words("2026-11-10", "2026-11-10"), "Today");
        assert_eq!(day_words("2026-11-09", "2026-11-10"), "Yesterday");
        assert_eq!(day_words("2026-10-31", "2026-11-01"), "Yesterday");
        assert_eq!(day_words("2026-11-08", "2026-11-10"), "Nov 8");
        assert_eq!(day_words("2025-12-31", "2026-01-01"), "Yesterday");
        assert_eq!(day_words("2025-03-02", "2026-11-10"), "Mar 2, 2025");
        assert_eq!(day_words("someday", "2026-11-10"), "someday");
    }
}
