//! Trying on a Setup: the drafts it writes and what `Go back` takes off.
//!
//! [`plan_try_on`](crate::setup::plan_try_on) decides; this module writes. The live part lands in
//! the Theme composition and Effects drafts and in the configuration draft (live options of Modules
//! that exist), which the shell previews like any other draft. The layout of the Setup is never
//! written by [`SettingsModel::start_try_on`] alone; [`SettingsModel::try_on_whole`] takes it too, as a
//! draft that restarts the shell when saved.
//!
//! `Keep` is the single Save of Carve: once saved, nothing is pending and the Try on is over
//! ([`SettingsModel::trying_on`] says so). `Go back` is the discard of exactly what was written.

use loof_ipc::setup::{ExportParams, RemixOf};
use serde_json::Value;

use super::SettingsModel;
use crate::catalog::SetupLibrary;
use crate::library::ThemeLibrary;
use crate::setup::{
    EffectPieces, EffectWrite, GoBack, LayoutPieces, LayoutWrite, LookWrite, OptionWrite, TryOn,
    TryOnError, TryOnPlan, Written, fit_assignment, plan_try_on, read_option, surface_names,
    with_layout, write_option,
};
use loof_ipc::setup::SetupAnalysis;

impl SettingsModel {
    // -----------------------------------------------------------------------------------------
    // The library
    // -----------------------------------------------------------------------------------------

    /// Adopts the `setups` projection of the snapshot (a list of entries, or
    /// `{ available, reason, setups }`).
    pub fn adopt_setups(&mut self, setups: &Value) {
        self.setups = SetupLibrary::from_value(setups);
    }

    /// The Setups of the library.
    pub fn setups(&self) -> &SetupLibrary {
        &self.setups
    }

    /// Keeps what the core said about a Setup of the library.
    pub fn adopt_setup_analysis(&mut self, id: &str, analysis: loof_ipc::setup::SetupAnalysis) {
        self.setups.adopt_analysis(id, analysis);
    }

    // -----------------------------------------------------------------------------------------
    // Try on
    // -----------------------------------------------------------------------------------------

    /// The Setup being tried on, as long as what it wrote is pending. Saving makes it the user's
    /// desktop (`Keep`), and nothing is left to go back from. A Setup that wrote nothing (it only
    /// has a layout to offer, or the desktop already is what it says) stays until `Go back`, `Keep`
    /// or another Try on, so that the band can still offer the layout.
    pub fn trying_on(&self) -> Option<&TryOn> {
        self.try_on
            .as_ref()
            .filter(|token| token.write_count() == 0 || self.has_pending_changes())
    }

    /// Tries a Setup on from what the core said about it: a Setup already being tried on goes back
    /// first, so that the plan is made against the desktop and not against the previous Setup.
    pub fn try_on_setup(&mut self, setup: &SetupAnalysis) -> &TryOn {
        if self.trying_on().is_some() {
            self.go_back();
        }
        let plan = plan_try_on(setup, self);
        self.start_try_on(&plan)
    }

    /// Tries a Setup on as a whole: what it changes now, and its layout as a draft that
    /// shows at the Save (it restarts the shell). A Setup is a set of objects set up together; taking
    /// it is for all of it, and the Keep recap lets the user leave parts out. `Go back` takes off
    /// all of it.
    pub fn try_on_whole(&mut self, setup: &SetupAnalysis) -> &TryOn {
        self.try_on_setup(setup);
        // A Setup with no layout, or whose layout is the desktop's own, has nothing more to take.
        let _ = self.use_try_on_layout();
        self.try_on
            .as_ref()
            .expect("the Try on that was just started")
    }

    /// Writes a plan: its live part lands as drafts the shell previews. The Windows wallpaper and
    /// the layout are not touched. Plan after going back from a Setup that is being tried on
    /// ([`SettingsModel::try_on_setup`] does); a plan made with it in place describes a desktop
    /// that is about to change.
    pub fn start_try_on(&mut self, plan: &TryOnPlan) -> &TryOn {
        if self.trying_on().is_some() {
            self.go_back();
        }
        let mut token = TryOn::new(plan.clone());
        if let Some(step) = &plan.composition {
            let before = self.composition.draft().clone();
            if let Some(base) = &step.to.base {
                self.composition.set_base(base.clone());
            }
            self.composition.set_layers(step.to.layers.clone());
            self.composition.set_targets(step.to.targets.clone());
            token.composition = Some(Written {
                before,
                after: self.composition.draft().clone(),
            });
        }
        for step in &plan.effects {
            self.write_effect(&mut token.effects, &step.effect, &step.assignment);
        }
        let baseline = self.config.baseline().clone();
        for step in &plan.options {
            let before = read_option(self.config.draft(), step);
            let after = step.after.clone();
            let mut written = false;
            self.config.edit(|config| {
                written = write_option(config, &baseline, step, Some(after.clone()));
            });
            if written {
                token.options.push(OptionWrite {
                    step: step.clone(),
                    before,
                    after,
                });
            }
        }
        self.try_on.insert(token)
    }

    /// Writes one Effect assignment of a Setup into the draft, fitted to the Surfaces that exist.
    /// Records the first state in `records`, so that going back restores it.
    fn write_effect(&mut self, records: &mut Vec<EffectWrite>, effect: &str, assignment: &Value) {
        let names = surface_names(self.config.draft());
        let Some(fitted) = fit_assignment(assignment, &names) else {
            return;
        };
        let mut before = None;
        let mut changed = false;
        self.effects.edit(|content| {
            match content
                .assignments
                .iter_mut()
                .find(|existing| existing["effect"] == effect)
            {
                Some(existing) => {
                    before = Some(existing.clone());
                    if *existing != fitted {
                        *existing = fitted.clone();
                        changed = true;
                    }
                }
                None => {
                    content.assignments.push(fitted.clone());
                    changed = true;
                }
            }
        });
        if !changed {
            return;
        }
        match records.iter_mut().find(|record| record.effect == effect) {
            Some(record) => record.after = fitted,
            None => records.push(EffectWrite {
                effect: effect.to_owned(),
                before,
                after: fitted,
            }),
        }
    }

    /// The layout of the Setup replaces the Surfaces (never merged) and the tables of
    /// defaults it carries, as a draft that restarts the shell when saved. The Effects of the Setup
    /// that target its Surfaces are written too, and references to Surfaces that went away are
    /// removed.
    pub fn use_try_on_layout(&mut self) -> Result<(), TryOnError> {
        if self.trying_on().is_none() {
            return Err(TryOnError::NotTrying);
        }
        let mut token = self.try_on.take().ok_or(TryOnError::NotTrying)?;
        let Some(offer) = token.plan.layout.clone().filter(|_| token.layout.is_none()) else {
            self.try_on = Some(token);
            return Err(TryOnError::NoLayout);
        };
        let names_before = surface_names(self.config.draft());
        let config_before = LayoutPieces::of(self.config.draft());
        let effects_before = EffectPieces::of(self.effects.draft());
        let candidate = with_layout(self.config.draft(), &offer.surfaces, &offer.defaults);
        self.config.set_draft(candidate);
        let names_after = surface_names(self.config.draft());
        if self.effects.is_available() {
            for gone in names_before.difference(&names_after) {
                self.effects.edit(|content| {
                    crate::effects::purge_surface_references(content, gone);
                });
            }
        }
        // The Effects of the Setup that wait for its Surfaces, and those that now reach more of
        // them; they are part of the layout's write, not of the live part's.
        let mut followed = Vec::new();
        for step in &token.plan.effects.clone() {
            self.write_effect(&mut followed, &step.effect, &step.assignment);
        }
        // The style of each Surface of the layout: the layer that targets it alone takes
        // it (one is started when it has none), and a Surface the Setup gives none loses the style its
        // namesake had. The client gives every layer an identifier of its own.
        let mut looks = Vec::new();
        for name in &names_after {
            let after = offer.looks.get(name).cloned().unwrap_or_default();
            let before = self.instance_style(name);
            if before != after {
                self.set_instance_style(name, after.clone());
                looks.push(LookWrite {
                    name: name.clone(),
                    before,
                    after,
                });
            }
        }
        token.layout = Some(LayoutWrite {
            config: Written {
                before: config_before,
                after: LayoutPieces::of(self.config.draft()),
            },
            effects: Written {
                before: effects_before,
                after: EffectPieces::of(self.effects.draft()),
            },
            looks,
        });
        self.try_on = Some(token);
        Ok(())
    }

    /// `Go back`: takes off what the Try on wrote, in reverse order. A piece the user changed since
    /// stays as they left it (`kept`). `None` when no Setup is being tried on.
    pub fn go_back(&mut self) -> Option<GoBack> {
        if self.trying_on().is_none() {
            self.try_on = None;
            return None;
        }
        let token = self.try_on.take()?;
        let mut back = GoBack::default();
        let mut tally = |restored: bool| {
            if restored {
                back.restored += 1;
            } else {
                back.kept += 1;
            }
        };
        if let Some(layout) = &token.layout {
            let now = LayoutPieces::of(self.config.draft());
            let config_back = now == layout.config.after;
            if config_back {
                self.config.edit(|config| layout.config.before.put(config));
                // The styles the layout wrote go with it, those the user did not change since.
                for write in layout.looks.iter().rev() {
                    if self.instance_style(&write.name) == write.after {
                        self.set_instance_style(&write.name, write.before.clone());
                    }
                }
            }
            tally(config_back);
            let effects_back = EffectPieces::of(self.effects.draft()) == layout.effects.after;
            if effects_back {
                self.effects
                    .edit(|content| layout.effects.before.put(content));
            }
            tally(effects_back);
        }
        let baseline = self.config.baseline().clone();
        for write in token.options.iter().rev() {
            let back_here =
                read_option(self.config.draft(), &write.step).as_ref() == Some(&write.after);
            if back_here {
                self.config.edit(|config| {
                    write_option(config, &baseline, &write.step, write.before.clone());
                });
            }
            tally(back_here);
        }
        for write in token.effects.iter().rev() {
            let mut back_here = false;
            self.effects.edit(|content| {
                let position = content
                    .assignments
                    .iter()
                    .position(|assignment| assignment["effect"] == write.effect.as_str());
                if let Some(position) = position
                    && content.assignments[position] == write.after
                {
                    match &write.before {
                        Some(before) => content.assignments[position] = before.clone(),
                        None => {
                            content.assignments.remove(position);
                        }
                    }
                    back_here = true;
                }
            });
            tally(back_here);
        }
        if let Some(composition) = &token.composition {
            let back_here = *self.composition.draft() == composition.after;
            if back_here {
                if composition.before == *self.composition.active() {
                    self.composition.discard();
                } else {
                    if let Some(base) = &composition.before.base {
                        self.composition.set_base(base.clone());
                    }
                    self.composition
                        .set_layers(composition.before.layers.clone());
                    self.composition
                        .set_targets(composition.before.targets.clone());
                }
            }
            tally(back_here);
        }
        Some(back)
    }

    /// `Keep` once the Save went through: the Try on is over. (Without this call the model notices
    /// by itself that nothing is pending any more.)
    pub fn keep_try_on(&mut self) {
        self.try_on = None;
    }

    // -----------------------------------------------------------------------------------------
    // Share and remix
    // -----------------------------------------------------------------------------------------

    /// The Setup the saved desktop is a remix of, if its Themes come from one (6.5): a Theme
    /// of the active composition that was imported with a Setup, or a copy of such a Theme (the
    /// copy a first edit makes keeps the provenance of its source). The base Theme is looked at
    /// first, then the layers. `Share` writes it in the manifest, so that `Remix of … by …` can be
    /// said by whoever opens the result.
    pub fn remix_of(&self) -> Option<RemixOf> {
        let library = self.library.as_ref()?;
        let active = self.composition.active();
        let setup_id = active
            .base
            .iter()
            .chain(active.layers.iter())
            .find_map(|id| origin_setup(library, id, 0))?;
        Some(match self.setups.entry(&setup_id) {
            Some(entry) => RemixOf {
                id: entry.id.clone(),
                name: entry.name.clone(),
                author: entry.author.clone(),
            },
            // The Setup left the library; its identity stays on the Theme.
            None => RemixOf {
                name: setup_id.clone(),
                id: setup_id,
                author: None,
            },
        })
    }

    /// The parameters of `Share` as far as the model knows them: the layout is part of it, the
    /// wallpaper is not embedded, and the remix provenance is filled in. The share sheet adds the
    /// name, the author and the wallpaper's credit.
    pub fn share_draft(&self) -> ExportParams {
        ExportParams {
            id: None,
            name: String::new(),
            author: None,
            description: None,
            remix_of: self.remix_of(),
            wallpaper: None,
            include_desktop: true,
            keep: false,
        }
    }

    /// How many changes `Share` leaves out because they are drafts: it captures what is saved.
    pub fn unsaved_for_share(&self) -> usize {
        self.pending_changes()
            .iter()
            .map(|change| change.count)
            .sum()
    }
}

/// The Setup a Theme comes from: its provenance names one (`setup` with the id as the item, or
/// `setup:<id>`), or it is a copy of a Theme that does.
fn origin_setup(library: &ThemeLibrary, theme_id: &str, depth: usize) -> Option<String> {
    let provenance = library.theme(theme_id)?.provenance.as_ref()?;
    match provenance.source.as_str() {
        "setup" => provenance.item.clone().filter(|id| !id.is_empty()),
        source if source.starts_with("setup:") => {
            Some(source["setup:".len()..].to_owned()).filter(|id| !id.is_empty())
        }
        "duplicate" if depth < 8 => origin_setup(library, provenance.item.as_deref()?, depth + 1),
        _ => None,
    }
}
