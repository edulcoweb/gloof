//! The settings of the bundled Effects move from the Effect library to the Theme, once, at startup.
//!
//! Until now `effects/library.toml` held, for each bundled Effect, an assignment: on or off, which
//! Bars, Docks or popups it reached, its parameters, and its overrides per instance. A Theme carries
//! those settings now (`effects.<node>.*`, Theme format 20), and a layer carries what an instance
//! keeps of its own, as for any other setting. [`migrate`] writes:
//!
//! - into the **active Theme**: whether each Effect runs, its parameters, and the popups it animates
//!   (`effects.<node>.flyout|panel|overlay`). The other Themes receive nothing. When the active Theme
//!   is one gloof ships, these become its changes, as any edit of a shipped Theme (the
//!   owner's decision of 2026-12-04, [`destination`]);
//! - into the **layer of each instance** an assignment named, or overrode: whether the Effect runs
//!   there, and its own parameters. The layer is the one that applies to that instance alone, made
//!   when there is none (named after the instance, as Settings names it);
//! - for an Effect that reaches Bars and Docks (Liquid, Bar systray drag motion), whether it runs on
//!   each type: a switch of the Theme each (`effects.<node>.bar|dock`), like the popups'.
//!
//! It follows [`crate::module_designs`] for the order that keeps it whole through a cut at any point:
//! the Theme and the layers first (a layer made here carries a provenance, `migration` and
//! `effects:<target>`, which is how a second run finds it), then `themes/library.toml`, after a
//! `.bak`, then `effects/library.toml` without the assignments, after a `.bak`: this is the commit.
//! A cut before it leaves the assignments, which still drive the Effects
//! ([`crate::effects::EffectRuntime::effect_css`]), for the next start to move again: a key the
//! Theme or a layer already holds is never replaced. Nothing here stops the start.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use loof_style::popup_motion::PresentationKind;

use crate::config;
use loof_ipc::SurfaceId;

use crate::effects::{
    AssignmentScope, EffectRuntime, EffectTarget, SurfaceSet, ThemeDrivenAssignment,
    parameter_to_theme, theme_key,
};
use crate::themes::{ThemeLibrary, ThemeProvenance};

/// The `source` of the provenance of a layer made by [`migrate`].
const SOURCE: &str = "migration";
/// The extension of the copies [`migrate`] keeps of both `library.toml`.
const BACKUP: &str = "toml.effects-in-theme.bak";

/// The Theme that takes the settings of the Effects: the active one. A Theme gloof ships takes them
/// as the user's changes to it, like any edit of a shipped Theme, not as a copy (the
/// owner's decision of 2026-12-04). The one place that choice is made.
fn destination(themes: &ThemeLibrary) -> String {
    themes.active_id().to_owned()
}

/// What the migration writes, by document.
#[derive(Debug, Default, PartialEq)]
struct Plan {
    /// Into the destination Theme.
    theme: BTreeMap<String, String>,
    /// Into the layer of an instance, by its name.
    instances: BTreeMap<String, BTreeMap<String, String>>,
    problems: Vec<String>,
}

fn kind_name(kind: EffectTarget) -> Option<&'static str> {
    match kind {
        EffectTarget::Bar => Some("bar"),
        EffectTarget::Dock => Some("dock"),
        _ => None,
    }
}

fn flag(on: bool) -> String {
    if on { "1" } else { "0" }.to_owned()
}

/// Whether `text` says something else than the registry's default of `key`: a Theme stays sparse.
fn differs(key: &str, text: &str) -> bool {
    let Some(param) = loof_registry::Registry.param(key) else {
        return true;
    };
    let default = param.default.trim();
    let text = text.trim();
    match (default.parse::<f64>(), text.parse::<f64>()) {
        (Ok(default), Ok(text)) => (default - text).abs() > f64::EPSILON,
        _ => default != text,
    }
}

/// The parameters of `moving` as Theme keys, each checked as the Theme checks it. What does not fit
/// is reported and left out: the Effect's default applies there.
fn parameters(
    moving: &ThemeDrivenAssignment,
    values: &BTreeMap<String, crate::effects::ParameterValue>,
    problems: &mut Vec<String>,
) -> BTreeMap<String, String> {
    let mut keys = BTreeMap::new();
    for (name, value) in values {
        let key = theme_key(&moving.node, name);
        let effect = &moving.manifest.name;
        if loof_registry::Registry.param(&key).is_none() {
            problems.push(format!(
                "{effect}: `{name}` is read by nothing and was not moved"
            ));
            continue;
        }
        let Some(text) = parameter_to_theme(value) else {
            problems.push(format!(
                "{effect}: `{name}` refers to a setting the Theme does not know and was not moved"
            ));
            continue;
        };
        if let Err(error) = crate::settings::validate_theme_token(&key, &text) {
            problems.push(format!("{effect}: `{name}` was not moved ({error})"));
            continue;
        }
        keys.insert(key, text);
    }
    keys
}

/// Reads the assignments into what each document takes (see the module documentation).
fn plan(moving: &[ThemeDrivenAssignment], surfaces: &SurfaceSet) -> Plan {
    let mut plan = Plan::default();
    for item in moving {
        let node = item.node.as_str();
        let assignment = &item.assignment;
        let types: BTreeSet<&'static str> = item
            .manifest
            .targets
            .iter()
            .filter_map(|target| kind_name(*target))
            .collect();
        let common = parameters(item, &assignment.parameters, &mut plan.problems);
        plan.theme.extend(common);
        // The popups it animates: a switch each, for an Effect whose registry declares them.
        if let Some(kinds) = assignment.popup_kinds() {
            for kind in PresentationKind::ALL {
                let key = theme_key(node, kind.name());
                if loof_registry::Registry.param(&key).is_some() {
                    plan.theme.insert(key, flag(kinds.contains(&kind)));
                }
            }
        } else if item.manifest.targets.contains(&EffectTarget::Surfaces) {
            for kind in PresentationKind::ALL {
                let key = theme_key(node, kind.name());
                if loof_registry::Registry.param(&key).is_some() {
                    plan.theme.insert(key, flag(false));
                }
            }
        }
        // Which Bars and Docks: the types it reaches whole, and the instances it names.
        let (covered, named): (BTreeSet<&'static str>, Vec<&SurfaceId>) = match &assignment.scope {
            AssignmentScope::AllBars => (["bar"].into(), Vec::new()),
            AssignmentScope::AllDocks => (["dock"].into(), Vec::new()),
            AssignmentScope::AllSurfaces => (types.clone(), Vec::new()),
            AssignmentScope::AllNotificationPanels | AssignmentScope::Presentations { .. } => {
                (BTreeSet::new(), Vec::new())
            }
            AssignmentScope::Surfaces { ids } => (BTreeSet::new(), ids.iter().collect()),
            AssignmentScope::PerKind { all, ids } => (
                all.iter().filter_map(|kind| kind_name(*kind)).collect(),
                ids.iter().collect(),
            ),
        };
        let covered: BTreeSet<&'static str> = covered.intersection(&types).copied().collect();
        let enabled_key = theme_key(node, "enabled");
        // An Effect that reaches Bars and Docks has a switch for each type.
        let switched = |kind: &str| {
            let key = theme_key(node, kind);
            loof_registry::Registry.param(&key).is_some().then_some(key)
        };
        let everywhere = types
            .iter()
            .all(|kind| switched(kind).is_some() || covered.contains(kind));
        let runs = assignment.enabled && (types.is_empty() || (!covered.is_empty() && everywhere));
        plan.theme.insert(enabled_key.clone(), flag(runs));
        if runs {
            for kind in &types {
                if let Some(key) = switched(kind) {
                    plan.theme.insert(key, flag(covered.contains(kind)));
                }
            }
        } else if assignment.enabled && !covered.is_empty() {
            // A type it reached whole, without a switch to say so: each of its instances.
            for (surface, kind) in surfaces {
                if kind_name(*kind).is_some_and(|kind| covered.contains(kind)) {
                    let own = plan
                        .instances
                        .entry(surface.as_str().to_owned())
                        .or_default();
                    own.insert(enabled_key.clone(), flag(true));
                }
            }
        }
        // An instance named one by one runs it, whatever its type does.
        if assignment.enabled {
            for surface in named {
                let own = plan
                    .instances
                    .entry(surface.as_str().to_owned())
                    .or_default();
                own.insert(enabled_key.clone(), flag(true));
                if let Some(key) = surfaces
                    .get(surface)
                    .and_then(|kind| kind_name(*kind))
                    .and_then(switched)
                {
                    own.insert(key, flag(true));
                }
            }
        }
        for (surface, own) in &assignment.overrides {
            let mut keys = parameters(item, &own.parameters, &mut plan.problems);
            if let Some(enabled) = own.enabled {
                keys.insert(enabled_key.clone(), flag(enabled));
            }
            plan.instances
                .entry(surface.as_str().to_owned())
                .or_default()
                .extend(keys);
        }
    }
    plan.theme.retain(|key, text| differs(key, text));
    plan.instances.retain(|_, values| !values.is_empty());
    plan
}

/// Writes `values` into the layer that applies to the instance `target` alone: the one a
/// cut run made, else the one that applies to it alone, else a new one named `name`. A key the layer
/// holds is kept. Returns its identifier.
fn write_layer(
    themes: &mut ThemeLibrary,
    layers: &[String],
    targets: &crate::themes::LayerTargets,
    target: &str,
    name: &str,
    values: &BTreeMap<String, String>,
) -> Result<String, String> {
    let item = format!("effects:{target}");
    let known = themes
        .layer_from(SOURCE, &item)
        .map(|profile| profile.id.clone())
        .or_else(|| {
            layers
                .iter()
                .rev()
                .find(|id| {
                    !themes.is_bundled(id)
                        && targets
                            .get(*id)
                            .is_some_and(|list| list.len() == 1 && list[0] == target)
                })
                .cloned()
        });
    match known {
        Some(id) => {
            let profile = themes
                .profile(&id)
                .ok_or_else(|| format!("the layer `{id}` is missing"))?;
            let mut merged = profile.values.clone();
            for (key, value) in values {
                merged.entry(key.clone()).or_insert_with(|| value.clone());
            }
            if merged != profile.values {
                let prepared = themes.prepare_update(&id, None, None, None, merged, false)?;
                themes.write_profile(&prepared)?;
                themes.publish_profile(prepared);
            }
            Ok(id)
        }
        None => {
            let prepared = themes.prepare_new_layer(
                name,
                values.clone(),
                Some(ThemeProvenance {
                    source: SOURCE.to_owned(),
                    item: Some(item),
                }),
                &[],
            )?;
            themes.write_profile(&prepared)?;
            let id = prepared.id().to_owned();
            themes.publish_profile(prepared);
            Ok(id)
        }
    }
}

/// Moves the settings of the bundled Effects from the Effect library into the active Theme and the
/// layers (see the module documentation). Returns what went wrong or was left out, for the
/// diagnostics; none of it stops the start.
pub(crate) fn migrate(effects: &EffectRuntime, themes: &mut ThemeLibrary) -> Vec<String> {
    let moving = effects.theme_driven_assignments();
    if moving.is_empty() {
        return Vec::new();
    }
    let plan = plan(&moving, &effects.running_surfaces());
    let mut problems: Vec<String> = plan
        .problems
        .iter()
        .map(|problem| format!("Effects into the Theme: {problem}"))
        .collect();
    let fail = |problems: &mut Vec<String>, error: String| {
        problems.push(format!(
            "the Effects' settings could not move into the Theme ({error}): the next start tries again"
        ));
    };

    // 1. The Theme.
    let theme = destination(themes);
    let Some(profile) = themes.profile(&theme) else {
        fail(&mut problems, format!("the Theme `{theme}` is missing"));
        return problems;
    };
    let mut merged = profile.values.clone();
    for (key, value) in &plan.theme {
        merged.entry(key.clone()).or_insert_with(|| value.clone());
    }
    if merged != profile.values {
        let written = themes
            .prepare_update(&theme, None, None, None, merged, false)
            .and_then(|prepared| {
                themes.write_profile(&prepared)?;
                Ok(prepared)
            });
        match written {
            Ok(prepared) => themes.publish_profile(prepared),
            Err(error) => {
                fail(&mut problems, error);
                return problems;
            }
        }
    }

    // 2. The layers, then the composition that wears them.
    let mut layers = themes.active_layer_ids().to_vec();
    let mut targets = themes.layer_targets().clone();
    for (instance, values) in &plan.instances {
        match write_layer(themes, &layers, &targets, instance, instance, values) {
            Ok(id) => {
                if !layers.contains(&id) {
                    layers.push(id.clone());
                }
                let list = targets.entry(id).or_default();
                if !list.contains(instance) {
                    list.push(instance.clone());
                    list.sort();
                }
            }
            Err(error) => {
                fail(&mut problems, error);
                return problems;
            }
        }
    }
    let base = themes.active_id().to_owned();
    match themes.prepare_composition(&base, &layers, &targets, &BTreeSet::new()) {
        Ok(Some(activation)) => {
            let state = themes.root().join("library.toml");
            let backup = config::backup_path(&state, BACKUP);
            if state.exists()
                && !backup.exists()
                && let Err(error) = fs::copy(&state, &backup)
            {
                fail(
                    &mut problems,
                    format!("no copy of the Theme library: {error}"),
                );
                return problems;
            }
            if let Err(error) = themes.write_activation(&activation) {
                fail(&mut problems, error);
                return problems;
            }
            themes.publish_activation(activation);
        }
        Ok(None) => {}
        Err(error) => {
            fail(&mut problems, error);
            return problems;
        }
    }

    // 3. The commit: the Effect library forgets the assignments.
    let state = effects.root().join("library.toml");
    if let Err(error) =
        effects.release_theme_driven_assignments(&config::backup_path(&state, BACKUP))
    {
        fail(&mut problems, error.to_string());
    }
    problems
}

#[cfg(test)]
#[path = "effects_in_theme_tests.rs"]
mod tests;
