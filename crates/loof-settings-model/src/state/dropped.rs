//! Adopting a core state without permanently losing one's drafts.
//!
//! A `settings_snapshot` received while drafts exist replaces them (the core is the truth). The
//! model nevertheless keeps what was discarded: as long as the user has not edited anything since,
//! [`SettingsModel::restore_dropped_drafts`] replays it **on top of the new state** (three-way
//! merge, see `drafts::rebase`): what the user had changed comes back, the rest follows the core.
//! Revisions are those of the new state: a Save goes out under the current core's guard, and a
//! conflict is then displayed as usual.
//!
//! The view decides the undo delay ([`SettingsModel::forget_dropped_drafts_of`]); the model
//! itself invalidates the undo as soon as anything is modified (a draft is no longer
//! clean: replaying would overwrite what the user just did).

use super::SettingsModel;
use crate::cost::{Entry, PendingChange};
use std::collections::BTreeMap;

use crate::drafts::{CompositionDraft, ConfigDraft, EffectsDraft, ThemeDraft};
use crate::layer_drafts::LayerDrafts;
use crate::updates::UpdateAnswer;

/// The drafts from before an adoption, as they were.
#[derive(Clone, Debug)]
pub(super) struct DroppedDrafts {
    token: u64,
    entries: Vec<PendingChange>,
    config: ConfigDraft,
    theme: ThemeDraft,
    composition: CompositionDraft,
    effects: EffectsDraft,
    layers: LayerDrafts,
    update_answers: BTreeMap<String, UpdateAnswer>,
    surface_edits: Vec<super::SurfaceEdit>,
}

/// What can be restored: the sections that the adoption discarded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DroppedSummary {
    /// Identifies this adoption: a stale undo (another adoption took place) does not
    /// apply.
    pub token: u64,
    pub entries: Vec<PendingChange>,
}

/// The result of a replay.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestoredDrafts {
    /// What is pending again (sections and number of changes).
    pub restored: Vec<PendingChange>,
    /// The sections whose changes are already in the core's new state: nothing to
    /// replay for them.
    pub already_applied: Vec<Entry>,
    /// What could not be replayed, one sentence each (vanished document or Effect…).
    pub lost: Vec<String>,
}

/// Why the undo does not apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestoreError {
    /// No discarded draft is kept.
    Nothing,
    /// The user modified something since the adoption: replaying would overwrite it.
    EditedSince,
}

impl std::fmt::Display for RestoreError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Nothing => "There are no dropped changes to bring back.",
            Self::EditedSince => {
                "You made new changes since the reload: they would be overwritten."
            }
        })
    }
}

impl std::error::Error for RestoreError {}

/// The drafts written to disk while they are pending, so that a Settings that ends without being
/// asked (a crash, a killed process, an update that replaces it) offers them again at its next
/// start. Baselines travel with the drafts: they are replayed on the core's state of that
/// moment, as after an adoption.
#[derive(serde::Serialize, serde::Deserialize)]
struct KeptDrafts {
    /// Raised when the shape changes: a file of another format is not read.
    format: u32,
    config: ConfigDraft,
    theme: ThemeDraft,
    composition: CompositionDraft,
    effects: EffectsDraft,
    layers: LayerDrafts,
    update_answers: BTreeMap<String, UpdateAnswer>,
    surface_edits: Vec<super::SurfaceEdit>,
}

const KEPT_DRAFTS_FORMAT: u32 = 1;

impl SettingsModel {
    /// The pending drafts as the file that keeps them; `None` when nothing is pending: the
    /// file then goes.
    pub fn drafts_to_keep(&self) -> Option<String> {
        if !self.has_pending_changes() {
            return None;
        }
        serde_json::to_string(&KeptDrafts {
            format: KEPT_DRAFTS_FORMAT,
            config: self.config.clone(),
            theme: self.theme.clone(),
            composition: self.composition.clone(),
            effects: self.effects.clone(),
            layers: self.layers.clone(),
            update_answers: self.update_answers.clone(),
            surface_edits: self.surface_edits.clone(),
        })
        .ok()
    }

    /// The drafts a previous Settings left on disk, set aside as an adoption sets them aside: the
    /// same "Keep my changes" replays them on the current state ([`Self::dropped_drafts`],
    /// [`Self::restore_dropped_drafts`]). False when the text is not such a file, or holds nothing
    /// to restore; drafts already pending here are never replaced.
    pub fn set_aside_kept_drafts(&mut self, text: &str) -> bool {
        if self.has_pending_changes() {
            return false;
        }
        let Ok(kept) = serde_json::from_str::<KeptDrafts>(text) else {
            return false;
        };
        if kept.format != KEPT_DRAFTS_FORMAT {
            return false;
        }
        let mut config = kept.config;
        let mut theme = kept.theme;
        let mut composition = kept.composition;
        let mut effects = kept.effects;
        let mut layers = kept.layers;
        let mut update_answers = kept.update_answers;
        // The tokens a parameter can reference are the registry's, not a file's.
        effects.set_theme_tokens(crate::effect_tokens::theme_tokens_of_registry(
            &self.registry,
        ));
        // The sections they change, counted as the model counts its own: the kept drafts are put
        // in place for the count, then the current ones come back.
        let swap = |model: &mut Self,
                    config: &mut ConfigDraft,
                    theme: &mut ThemeDraft,
                    composition: &mut CompositionDraft,
                    effects: &mut EffectsDraft,
                    layers: &mut LayerDrafts,
                    answers: &mut BTreeMap<String, UpdateAnswer>| {
            std::mem::swap(&mut model.config, config);
            std::mem::swap(&mut model.theme, theme);
            std::mem::swap(&mut model.composition, composition);
            std::mem::swap(&mut model.effects, effects);
            std::mem::swap(&mut model.layers, layers);
            std::mem::swap(&mut model.update_answers, answers);
        };
        swap(
            self,
            &mut config,
            &mut theme,
            &mut composition,
            &mut effects,
            &mut layers,
            &mut update_answers,
        );
        let entries = self.pending_changes();
        swap(
            self,
            &mut config,
            &mut theme,
            &mut composition,
            &mut effects,
            &mut layers,
            &mut update_answers,
        );
        if entries.is_empty() {
            return false;
        }
        self.keep_dropped(Some(DroppedDrafts {
            token: 0,
            entries,
            config,
            theme,
            composition,
            effects,
            layers,
            update_answers,
            surface_edits: kept.surface_edits,
        }));
        true
    }

    /// Captures the drafts before an adoption replaces them; `None` when nothing is
    /// pending.
    pub(super) fn capture_drafts(&self) -> Option<DroppedDrafts> {
        self.has_pending_changes().then(|| DroppedDrafts {
            token: 0,
            entries: self.pending_changes(),
            config: self.config.clone(),
            theme: self.theme.clone(),
            composition: self.composition.clone(),
            effects: self.effects.clone(),
            layers: self.layers.clone(),
            update_answers: self.update_answers.clone(),
            surface_edits: self.surface_edits.clone(),
        })
    }

    /// The adoption succeeded: what was captured becomes the possible undo. Without a capture
    /// (nothing pending), an undo still kept stays so: the new state came before
    /// any edit.
    pub(super) fn keep_dropped(&mut self, captured: Option<DroppedDrafts>) {
        if let Some(mut dropped) = captured {
            self.dropped_serial += 1;
            dropped.token = self.dropped_serial;
            self.dropped = Some(dropped);
        }
    }

    /// The drafts that the last adoption discarded and that can be restored: `None` without a
    /// kept undo, or as soon as something was modified since.
    pub fn dropped_drafts(&self) -> Option<DroppedSummary> {
        let dropped = self.dropped.as_ref()?;
        (!self.has_pending_changes()).then(|| DroppedSummary {
            token: dropped.token,
            entries: dropped.entries.clone(),
        })
    }

    /// Forgets the kept undo (delay elapsed, or the user took control back).
    pub fn forget_dropped_drafts(&mut self) {
        self.dropped = None;
    }

    /// Like [`Self::forget_dropped_drafts`], but only if the kept undo is that of
    /// `token`: a delay armed for an older adoption does not remove the most recent one.
    pub fn forget_dropped_drafts_of(&mut self, token: u64) {
        if self
            .dropped
            .as_ref()
            .is_some_and(|dropped| dropped.token == token)
        {
            self.dropped = None;
        }
    }

    /// Replays the drafts discarded by the last adoption onto the core's new state.
    ///
    /// Refused (and the undo forgotten) when something was modified since. On
    /// success, the undo is consumed.
    pub fn restore_dropped_drafts(&mut self) -> Result<RestoredDrafts, RestoreError> {
        let Some(dropped) = self.dropped.take() else {
            return Err(RestoreError::Nothing);
        };
        if self.has_pending_changes() {
            return Err(RestoreError::EditedSince);
        }
        let mut lost = Vec::new();
        // The sections of which a part could not be replayed.
        let mut lost_entries = Vec::new();

        // Configuration: the draft's instance renames and deletions follow (they
        // migrated or removed references in the Effects draft, replayed below).
        if dropped.config.is_dirty() && self.config.replay(&dropped.config) {
            self.surface_edits = dropped.surface_edits.clone();
        }

        // Theme document: the same document, if it still exists; otherwise reported.
        if dropped.theme.is_dirty() {
            // Drafts kept on disk come to a Settings that opened another document: theirs
            // opens again, if the library still has it.
            if self.theme.document_id() != dropped.theme.document_id()
                && let Some(id) = dropped.theme.document_id()
            {
                let _ = self.open_document(id);
            }
            if self.theme.document_id() == dropped.theme.document_id() {
                self.theme.replay(&dropped.theme);
            } else {
                let name = dropped
                    .theme
                    .document_id()
                    .map_or_else(|| "the Theme".to_owned(), |id| format!("Theme `{id}`"));
                lost.push(format!("changes to {name}, which no longer exists"));
                lost_entries.push(Entry::Theme);
            }
        }

        // Layers: before the composition, which lists the layers started in the draft.
        if dropped.layers.is_dirty() {
            let library = self.library.as_ref();
            let missing = self.layers.replay(&dropped.layers, |id| {
                library
                    .and_then(|library| library.theme(id))
                    .filter(|theme| theme.is_layer())
                    .map(|theme| {
                        (
                            theme.name.clone(),
                            theme.revision.clone(),
                            theme.values.clone(),
                        )
                    })
            });
            if !missing.is_empty() {
                lost_entries.push(Entry::Theme);
            }
            lost.extend(
                missing
                    .into_iter()
                    .map(|name| format!("changes to layer {name}, which no longer exists")),
            );
        }

        // Composition: the base and the layers that still exist, or were started in the draft.
        if dropped.composition.is_dirty() {
            let library = self.library.as_ref();
            let layers = &self.layers;
            let base_exists = |id: &str| {
                library
                    .and_then(|library| library.theme(id))
                    .is_some_and(|theme| !theme.is_layer())
            };
            let layer_exists = |id: &str| {
                layers.is_started(id)
                    || library
                        .and_then(|library| library.theme(id))
                        .is_some_and(|theme| theme.is_layer())
            };
            let (_, missing) =
                self.composition
                    .replay(&dropped.composition, base_exists, layer_exists);
            if !missing.is_empty() {
                lost_entries.push(Entry::Theme);
            }
            lost.extend(
                missing
                    .into_iter()
                    .map(|what| format!("the composition's {what}, which no longer exists")),
            );
        }

        // Effects.
        if dropped.effects.is_dirty() {
            let (_, missing) = self.effects.replay(&dropped.effects);
            if !missing.is_empty() {
                lost_entries.push(Entry::Effects);
            }
            lost.extend(
                missing
                    .into_iter()
                    .map(|what| format!("changes to {what}, which is not installed")),
            );
        }

        // Answers to updates: those the core still offers.
        for (id, answer) in &dropped.update_answers {
            let entry = self.library.as_ref().and_then(|library| library.theme(id));
            let offered = entry.is_some_and(|entry| match answer {
                UpdateAnswer::Back => entry.before.is_some(),
                _ => entry.update.is_some(),
            });
            if offered {
                self.update_answers.insert(id.clone(), *answer);
            } else {
                let name = entry.map_or(id.as_str(), |entry| entry.name.as_str());
                lost.push(format!(
                    "the answer to the update of {name}, which is no longer offered"
                ));
                lost_entries.push(Entry::Theme);
            }
        }

        // The sections that have nothing pending anymore while they had, without having lost
        // anything: the core already has the same changes.
        let restored = self.pending_changes();
        let already_applied = dropped
            .entries
            .iter()
            .map(|before| before.entry)
            .filter(|entry| {
                !lost_entries.contains(entry)
                    && !restored.iter().any(|pending| pending.entry == *entry)
            })
            .collect();
        Ok(RestoredDrafts {
            restored,
            already_applied,
            lost,
        })
    }
}
