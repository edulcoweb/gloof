//! The bundled Effects the Theme carries.
//!
//! The settings of a bundled Effect are keys of the Theme (`effects.<id>.*`): its switch
//! (`enabled`), its parameters, the kinds of popup it plays on (`flyout`, `panel`, `overlay`) and,
//! for an Effect that reaches the Docks and the Bars, which of them (`dock`, `bar`). What an instance
//! keeps different is in its layer, like any other key.
//!
//! The page of an Effect keeps its words and its controls: it reads an [`Assignment`] and edits it
//! with the gestures of the Effects draft. For an Effect of the Theme that assignment is a view:
//!
//! | The assignment                 | Where it is kept                                      |
//! | ------------------------------ | ----------------------------------------------------- |
//! | `enabled`, `parameters`        | the Theme document (sparse: what it does not say is the registry's) |
//! | `overrides.<instance>`         | the layer that styles that instance alone (started on the first write) |
//! | the popups, the Docks, the Bars | the switches of the Theme                            |
//!
//! [`EffectEdit`] runs the very gesture of the draft on that view, then writes what changed into the
//! Theme and the layers: one rule for both, no second copy of the gestures. An Effect the Theme does
//! not carry (a package of its own, a copy) still goes to the Effects draft.

use std::collections::{BTreeMap, BTreeSet};

use loof_style::popup_motion::PresentationKind;
use serde_json::Value;

use crate::effects::{
    Assignment, EffectInfo, KindChoice, KindScope, ParamKind, ParamSpec, Scope, ScopeKind,
    SurfaceOverride, Target, registry_short_id, scope_of_kinds,
};
use crate::engine::Values;
use crate::layer_mode::Host;
use crate::nav::ObjectKind;
use crate::state::SettingsModel;

/// The Theme key of the parameter `name` of the Effect node `node` (`effects.liquid.wave-speed`).
pub fn theme_key(node: &str, name: &str) -> String {
    format!("effects.{node}.{}", name.replace('_', "-"))
}

/// The switch of a kind of popup.
fn popup_switch(kind: PresentationKind) -> &'static str {
    match kind {
        PresentationKind::Flyout => "flyout",
        PresentationKind::Panel => "panel",
        PresentationKind::Overlay => "overlay",
    }
}

/// The switch of a kind of object, for an Effect that reaches the Docks and the Bars.
fn kind_switch(kind: Target) -> Option<&'static str> {
    match kind {
        Target::Dock => Some("dock"),
        Target::Bar => Some("bar"),
        _ => None,
    }
}

fn flag(raw: &str) -> Option<bool> {
    match raw.trim() {
        "1" | "true" | "on" => Some(true),
        "0" | "false" | "off" => Some(false),
        _ => None,
    }
}

/// Writes `text` at `key`, or removes the key for `None`.
fn set(values: &mut Values, key: String, text: Option<String>) {
    match text {
        Some(text) => {
            values.insert(key, text);
        }
        None => {
            values.remove(&key);
        }
    }
}

fn flag_text(on: bool) -> String {
    if on { "1" } else { "0" }.to_owned()
}

impl SettingsModel {
    /// The node of the registry that carries the Effect `effect_id` in the Theme
    /// (`dock-app-response`), `None` for an Effect the Theme does not carry.
    pub fn theme_effect_node(&self, effect_id: &str) -> Option<String> {
        let node = registry_short_id(effect_id);
        self.registry()
            .param(&format!("effects.{node}.enabled"))
            .map(|_| node.to_owned())
    }

    /// What the Theme says of `key`, else the registry's default.
    fn theme_effect_raw(&self, values: &Values, key: &str) -> Option<String> {
        values.get(key).cloned().or_else(|| {
            self.registry()
                .param(key)
                .map(|param| param.default.clone())
        })
    }

    /// A switch of the Theme (`enabled`, `dock`, `flyout`…) as the Theme document says it, else
    /// as the registry does; `None` when the Effect has no such switch.
    pub fn theme_effect_switch(&self, effect_id: &str, name: &str) -> Option<bool> {
        let node = self.theme_effect_node(effect_id)?;
        let key = theme_key(&node, name);
        self.registry().param(&key)?;
        self.theme_effect_raw(self.theme().values(), &key)
            .and_then(|raw| flag(&raw))
    }

    /// The parameter a Theme value stands for, in the shape of the Effects draft: a reference to a
    /// Theme setting (`{palette.primary.700}`) becomes `{ "theme": "--primary-700" }`.
    fn effect_value_of(&self, spec: &ParamSpec, raw: &str) -> Option<Value> {
        let raw = raw.trim();
        if let Some(id) = raw
            .strip_prefix('{')
            .and_then(|rest| rest.strip_suffix('}'))
        {
            let name = self.registry().param(id)?.aliases.first()?.clone();
            return Some(serde_json::json!({ "theme": name }));
        }
        Some(match spec.kind {
            ParamKind::Boolean => Value::Bool(flag(raw)?),
            kind if kind.is_number() => {
                serde_json::Number::from_f64(raw.parse().ok()?).map(Value::Number)?
            }
            _ => Value::String(raw.to_owned()),
        })
    }

    /// The text the Theme keeps for a value of the Effects draft, the inverse of
    /// [`Self::effect_value_of`].
    fn theme_text_of(&self, value: &Value) -> Option<String> {
        if let Some(name) = value.get("theme").and_then(Value::as_str) {
            let param = self
                .registry()
                .params()
                .iter()
                .find(|param| param.aliases.iter().any(|alias| alias == name))?;
            return Some(format!("{{{}}}", param.id));
        }
        Some(match value {
            Value::Bool(on) => flag_text(*on),
            Value::Null => return None,
            other => crate::param_values::json_text(other),
        })
    }

    /// The parameters and the switch a document holds for the Effect.
    fn effect_level(
        &self,
        effect: &EffectInfo,
        node: &str,
        values: &Values,
    ) -> (Option<bool>, BTreeMap<String, Value>) {
        let enabled = values
            .get(&theme_key(node, "enabled"))
            .and_then(|raw| flag(raw));
        let parameters = effect
            .params
            .iter()
            .filter_map(|spec| {
                let raw = values.get(&theme_key(node, &spec.name))?;
                Some((spec.name.clone(), self.effect_value_of(spec, raw)?))
            })
            .collect();
        (enabled, parameters)
    }

    /// The instances an Effect can play on, with the kind of object each is.
    fn effect_hosts(&self, effect: &EffectInfo) -> Vec<Host> {
        let mut hosts = Vec::new();
        for (target, kind) in [
            (Target::Dock, ObjectKind::Dock),
            (Target::Bar, ObjectKind::StatusBar),
        ] {
            if effect.targets_kind(target) {
                hosts.extend(
                    self.instance_names_of(kind)
                        .into_iter()
                        .map(|name| Host::new(kind, name)),
                );
            }
        }
        hosts
    }

    /// The Effect of the Theme as an assignment, read from the Theme document (`baseline`: as it was
    /// saved) and from the layer of each instance.
    fn theme_effect_view(&self, effect: &EffectInfo, node: &str, baseline: bool) -> Assignment {
        let theme = if baseline {
            self.theme().baseline_values()
        } else {
            self.theme().values()
        };
        let switch = |name: &str| {
            let key = theme_key(node, name);
            self.registry().param(&key)?;
            self.theme_effect_raw(theme, &key)
                .and_then(|raw| flag(&raw))
        };
        let (_, parameters) = self.effect_level(effect, node, theme);
        let popups: BTreeSet<PresentationKind> = PresentationKind::ALL
            .into_iter()
            .filter(|kind| switch(popup_switch(*kind)) == Some(true))
            .collect();
        let reach = |kind: Target| match kind_switch(kind).and_then(switch) {
            Some(false) => KindScope::None,
            _ if effect.targets_kind(kind) => KindScope::All,
            _ => KindScope::None,
        };
        let on_desktop = effect.targets_kind(Target::Dock) || effect.targets_kind(Target::Bar);
        let (scope, presentations) = if !on_desktop && effect.targets_presentations() {
            (Scope::Presentations(popups), BTreeSet::new())
        } else {
            let scope = scope_of_kinds(&reach(Target::Dock), &reach(Target::Bar));
            let presentations = if effect.pairs_presentations() {
                popups
            } else {
                BTreeSet::new()
            };
            (scope, presentations)
        };
        let overrides = if baseline {
            BTreeMap::new()
        } else {
            self.effect_hosts(effect)
                .into_iter()
                .filter_map(|host| {
                    let layer = self.layer_alone(&host.instance)?;
                    let (enabled, parameters) =
                        self.effect_level(effect, node, self.layer_values(&layer));
                    (enabled.is_some() || !parameters.is_empty()).then_some((
                        host.instance,
                        SurfaceOverride {
                            enabled,
                            parameters,
                        },
                    ))
                })
                .collect()
        };
        Assignment {
            effect: effect.id.clone(),
            enabled: switch("enabled").unwrap_or(true),
            scope,
            parameters,
            overrides,
            presentations,
        }
    }

    /// The assignment the page of an Effect reads: the view of the Theme for an Effect the Theme
    /// carries, the one of the Effects draft for any other (a new, inactive one without it).
    pub fn effect_assignment(&self, effect: &EffectInfo) -> Assignment {
        if let Some(node) = self.theme_effect_node(&effect.id) {
            return self.theme_effect_view(effect, &node, false);
        }
        let surfaces = self.effects_catalog().surfaces.clone();
        self.effects()
            .assignment(&effect.id)
            .unwrap_or_else(|| Assignment::new_inactive(effect, &surfaces))
    }

    /// The Effects draft as the pages of the objects read it: the assignment of each
    /// Effect the Theme carries is its view of the Theme and of the layers. `baseline`: as saved.
    pub fn effects_view(&self, baseline: bool) -> crate::drafts::EffectsContent {
        let mut content = if baseline {
            self.effects().baseline().clone()
        } else {
            self.effects().draft().clone()
        };
        for effect in &self.effects_catalog().effects {
            let Some(node) = self.theme_effect_node(&effect.id) else {
                continue;
            };
            content
                .assignments
                .retain(|value| value.get("effect").and_then(Value::as_str) != Some(&effect.id));
            content
                .assignments
                .push(self.theme_effect_view(effect, &node, baseline).to_value());
        }
        content
    }

    /// The assignments the Effects lines of a page read: the view of the Theme for an Effect it
    /// carries, the draft's for any other that has one.
    pub fn effect_assignments(&self) -> Vec<Assignment> {
        self.effects_catalog()
            .effects
            .iter()
            .filter_map(|effect| match self.theme_effect_node(&effect.id) {
                Some(node) => Some(self.theme_effect_view(effect, &node, false)),
                None => self.effects().assignment(&effect.id),
            })
            .collect()
    }

    /// The mark of an Effect's line on the page of an instance: the
    /// instance keeps settings of its own for it (`Some(true)`, the dot). On the page of all of a
    /// kind or of the popups: an instance keeps some (`Some(false)`, the ring). `None`: no mark.
    pub fn effect_line_mark(&self, effect_id: &str, instance: Option<&str>) -> Option<bool> {
        let effect = self.effects_catalog().effect(effect_id)?.clone();
        let assignment = self.effect_assignment(&effect);
        match instance {
            Some(name) => assignment.overrides.contains_key(name).then_some(true),
            None => (!assignment.overrides.is_empty()).then_some(false),
        }
    }

    /// The instances that keep settings of their own for an Effect, by their name: what the ring of
    /// its line says.
    pub fn effect_own_instances(&self, effect_id: &str) -> Vec<String> {
        self.effects_catalog()
            .effect(effect_id)
            .map(|effect| {
                self.effect_assignment(effect)
                    .overrides
                    .into_keys()
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Whether the Effect has something to play on the object of a page (owner's review of 5 Dec):
    /// an Effect whose zones all belong to a module (`module.systray.drag`) fits an object, or a
    /// kind, only where that module is placed. Any other fits every object its targets name.
    pub fn effect_fits(&self, effect: &EffectInfo, object: &crate::carve::Object) -> bool {
        use crate::carve::Object;
        use crate::objects::{Zone, occurrences};
        let modules: Vec<&str> = effect
            .zones
            .iter()
            .filter_map(|zone| zone.strip_prefix("module.")?.split('.').next())
            .collect();
        if modules.is_empty() || modules.len() != effect.zones.len() {
            return true;
        }
        let placed: Vec<String> = match object {
            Object::Instance { kind, name } => {
                let config = self.config().draft();
                Zone::ALL
                    .into_iter()
                    .flat_map(|zone| occurrences(config, *kind, name, zone))
                    .map(|occurrence| occurrence.module_type)
                    .collect()
            }
            Object::Type { kind } => self
                .kind_modules(*kind)
                .into_iter()
                .map(|module| module.module_type)
                .collect(),
            _ => return true,
        };
        modules
            .iter()
            .any(|module| placed.iter().any(|placed| placed == module))
    }

    /// The window of the line of an Effect on the page of `object`: the line is a row like the
    /// others, its sign and its window say what an instance keeps of its own for the Effect.
    pub fn effect_line_window(
        &self,
        effect_id: &str,
        selection: &crate::carve::Selection,
    ) -> Option<crate::row_window::RowWindow> {
        use crate::carve::Object;
        let object = selection.object();
        let catalog = self.effects_catalog();
        let effect = catalog.effect(effect_id)?;
        let (popup_own, popup_keepers) = match object {
            Object::Popups => self.popups_apart(effect, selection),
            _ => (None, Vec::new()),
        };
        let page = match object {
            Object::Instance { name, .. } => name.clone(),
            Object::Type { kind } => kind.defaults_label().to_owned(),
            Object::Popups => "Popups".to_owned(),
            _ => return None,
        };
        let own = match object {
            Object::Instance { kind, name } => self
                .effect_line_mark(effect_id, Some(name))
                .map(|_| (name.clone(), kind.defaults_label().to_lowercase())),
            _ => None,
        };
        let keepers = match object {
            Object::Instance { .. } => Vec::new(),
            Object::Type { kind } => self.effect_keepers(effect_id, &catalog, Some(*kind)),
            _ => self.effect_keepers(effect_id, &catalog, None),
        };
        Some(crate::row_window::effect_line_window(
            crate::row_window::EffectLineParts {
                name: effect.name.clone(),
                crumb: format!("{page} \u{203a} Effects"),
                description: effect.description.clone(),
                own,
                keepers,
                popup_own,
                popup_keepers,
            },
        ))
    }

    /// The kinds of popup an Effect sets apart: on the page of all the popups, those whose
    /// state is not the one most kinds have; on the page of a kind, that kind when the other kinds
    /// agree on another state. Each with whether the Effect plays there.
    fn popups_apart(
        &self,
        effect: &EffectInfo,
        selection: &crate::carve::Selection,
    ) -> PopupsApart {
        if !effect.targets_presentations() {
            return (None, Vec::new());
        }
        let assignment = self.effect_assignment(effect);
        let states: Vec<(PresentationKind, bool)> = PresentationKind::ALL
            .into_iter()
            .map(|kind| (kind, assignment.applies_to_presentation(kind)))
            .collect();
        match crate::theme_editor::look::funnel::popup_kind(selection) {
            Some(here) => {
                let mine = states.iter().any(|(kind, on)| *kind == here && *on);
                let others: Vec<bool> = states
                    .iter()
                    .filter(|(kind, _)| *kind != here)
                    .map(|(_, on)| *on)
                    .collect();
                let apart = others
                    .first()
                    .is_some_and(|agreed| others.iter().all(|on| on == agreed) && *agreed != mine);
                (apart.then_some((here, mine)), Vec::new())
            }
            None => {
                let on = states.iter().filter(|(_, on)| *on).count();
                let most = on * 2 > states.len();
                let apart = states.into_iter().filter(|(_, on)| *on != most).collect();
                (None, apart)
            }
        }
    }

    /// The instances (of `kind`, when given) that keep settings of their own for an Effect.
    fn effect_keepers(
        &self,
        effect_id: &str,
        catalog: &crate::effects::Catalog,
        kind: Option<ObjectKind>,
    ) -> Vec<crate::inherit_mark::Holder> {
        self.effect_own_instances(effect_id)
            .into_iter()
            .filter_map(|name| {
                let surface = catalog.surfaces.iter().find(|surface| surface.id == name)?;
                let of = match surface.kind {
                    Target::Dock => ObjectKind::Dock,
                    Target::Bar => ObjectKind::StatusBar,
                    _ => return None,
                };
                kind.is_none_or(|kind| kind == of)
                    .then_some(crate::inherit_mark::Holder { kind: of, name })
            })
            .collect()
    }

    /// The value Save last stored for a parameter at this level, `None` when the level inherited
    /// there (see `EffectsDraft::saved_parameter`).
    pub fn effect_saved_parameter(
        &self,
        effect_id: &str,
        surface: Option<&str>,
        name: &str,
    ) -> Option<Value> {
        let Some(node) = self.theme_effect_node(effect_id) else {
            return self.effects().saved_parameter(effect_id, surface, name);
        };
        let catalog = self.effects_catalog();
        let spec = catalog.effect(effect_id)?.param(name)?.clone();
        let key = theme_key(&node, name);
        let raw = match surface {
            None => self.theme().baseline_values().get(&key)?.clone(),
            Some(instance) => {
                let layer = self.layer_alone(instance)?;
                let saved = self
                    .layers()
                    .baseline(&layer)
                    .unwrap_or_else(|| self.layer_values(&layer));
                saved.get(&key)?.clone()
            }
        };
        self.effect_value_of(&spec, &raw)
    }

    /// The assignments of Effects the Theme carries that are in the Effects draft: what an old Setup
    /// brought at Try on (format 1), each with the Effect it is for.
    fn setup_effects_for_theme(&self) -> Vec<(String, Value)> {
        self.effects()
            .draft()
            .assignments
            .iter()
            .filter_map(|value| {
                let id = value.get("effect")?.as_str()?;
                self.theme_effect_node(id)?;
                Some((id.to_owned(), value.clone()))
            })
            .collect()
    }

    /// Does the Effects draft hold settings an old Setup brought for Effects the Theme carries?
    /// `Keep` then needs the active Theme open as the document, to move them into it.
    pub fn has_setup_effects_for_theme(&self) -> bool {
        !self.setup_effects_for_theme().is_empty()
    }

    /// What an old Setup brought for the Effects the Theme carries ([`Self::has_setup_effects_for_theme`])
    /// moves into the open Theme and the layers at Keep, as the migration of the profile does, and
    /// leaves the draft. Returns how many moved.
    pub fn move_setup_effects_into_theme(&mut self) -> usize {
        let carried = self.setup_effects_for_theme();
        let mut moved = 0;
        for (id, value) in carried {
            self.effects_mut().edit(|content| {
                content
                    .assignments
                    .retain(|existing| existing.get("effect").and_then(Value::as_str) != Some(&id));
            });
            if self.edit_effect().put_assignment(&id, value) {
                moved += 1;
            }
        }
        moved
    }

    /// The gestures of the page of an Effect, wherever the Effect is kept.
    pub fn edit_effect(&mut self) -> EffectEdit<'_> {
        EffectEdit { model: self }
    }

    /// Writes `after` where the Effect of the Theme is kept, against `before`: the Theme, then the
    /// layer of each instance whose settings changed (started when it has none).
    fn write_theme_effect(
        &mut self,
        effect: &EffectInfo,
        node: &str,
        before: &Assignment,
        after: &Assignment,
    ) -> bool {
        let mut theme = self.theme().values().clone();
        if before.enabled != after.enabled {
            set(
                &mut theme,
                theme_key(node, "enabled"),
                Some(flag_text(after.enabled)),
            );
        }
        for kind in PresentationKind::ALL {
            let (was, is) = (
                before.popup_kinds().contains(&kind),
                after.popup_kinds().contains(&kind),
            );
            let key = theme_key(node, popup_switch(kind));
            if was != is && self.registry().param(&key).is_some() {
                set(&mut theme, key, Some(flag_text(is)));
            }
        }
        let surfaces = self.effects_catalog().surfaces.clone();
        for kind in [Target::Dock, Target::Bar] {
            let Some(name) = kind_switch(kind) else {
                continue;
            };
            let key = theme_key(node, name);
            if self.registry().param(&key).is_none() {
                continue;
            }
            let on = |assignment: &Assignment| match assignment.scope.of_kind(kind, &surfaces) {
                KindScope::All => Some(true),
                KindScope::None => Some(false),
                KindScope::Specific(_) => None,
            };
            if let Some(is) = on(after)
                && on(before) != Some(is)
            {
                set(&mut theme, key, Some(flag_text(is)));
            }
        }
        for spec in &effect.params {
            let (was, is) = (
                before.parameters.get(&spec.name),
                after.parameters.get(&spec.name),
            );
            if was != is {
                let text = is.and_then(|value| self.theme_text_of(value));
                set(&mut theme, theme_key(node, &spec.name), text);
            }
        }
        // Sparse: a value the registry would give anyway is not written.
        let prefix = format!("effects.{node}.");
        let defaults: BTreeMap<String, String> = self
            .registry()
            .params()
            .iter()
            .filter(|param| param.id.starts_with(&prefix))
            .map(|param| (param.id.clone(), param.default.clone()))
            .collect();
        theme.retain(|key, raw| defaults.get(key) != Some(raw));
        let changed = theme != *self.theme().values();
        if changed {
            self.theme_mut().set_values(theme);
        }

        // The instances.
        let hosts = self.effect_hosts(effect);
        let instances: BTreeSet<&String> = before
            .overrides
            .keys()
            .chain(after.overrides.keys())
            .collect();
        let mut layers_changed = false;
        for instance in instances {
            let (was, is) = (
                before.overrides.get(instance),
                after.overrides.get(instance),
            );
            if was == is {
                continue;
            }
            let Some(host) = hosts.iter().find(|host| host.instance == *instance) else {
                continue;
            };
            let mut writes: Vec<(String, Option<String>)> = Vec::new();
            let enabled = |level: Option<&SurfaceOverride>| level.and_then(|own| own.enabled);
            if enabled(was) != enabled(is) {
                writes.push((theme_key(node, "enabled"), enabled(is).map(flag_text)));
            }
            for spec in &effect.params {
                let value = |level: Option<&SurfaceOverride>| {
                    level
                        .and_then(|own| own.parameters.get(&spec.name))
                        .cloned()
                };
                if value(was) != value(is) {
                    let text = value(is).and_then(|value| self.theme_text_of(&value));
                    writes.push((theme_key(node, &spec.name), text));
                }
            }
            if writes.is_empty() {
                continue;
            }
            let layer = match self.layer_alone(&host.instance) {
                Some(layer) => layer,
                None if writes.iter().any(|(_, text)| text.is_some()) => self.start_layer(host),
                None => continue,
            };
            self.edit_layer_values(&layer, |values| {
                for (key, text) in writes {
                    set(values, key, text);
                }
            });
            layers_changed = true;
        }
        changed || layers_changed
    }
}

/// The gestures of the page of an Effect (see the module): the same names and the same rules as
/// those of the Effects draft, for an Effect of the Theme as for any other.
pub struct EffectEdit<'a> {
    model: &'a mut SettingsModel,
}

impl EffectEdit<'_> {
    /// Runs `gesture` on the Effects draft for an Effect the Theme does not carry; for one it
    /// carries, on a copy of the draft that holds the Theme's view of it, then writes the result
    /// into the Theme and the layers.
    fn run(
        &mut self,
        effect_id: &str,
        gesture: impl FnOnce(&mut crate::drafts::EffectsDraft) -> bool,
    ) -> bool {
        let Some(node) = self.model.theme_effect_node(effect_id) else {
            return gesture(self.model.effects_mut());
        };
        let catalog = self.model.effects_catalog();
        let Some(effect) = catalog.effect(effect_id).cloned() else {
            return false;
        };
        let before = self.model.theme_effect_view(&effect, &node, false);
        let mut scratch = self.model.effects().clone();
        scratch.edit(|content| {
            content
                .assignments
                .retain(|value| value.get("effect").and_then(Value::as_str) != Some(effect_id));
            content.assignments.push(before.to_value());
        });
        if !gesture(&mut scratch) {
            return false;
        }
        // Switched off with nothing else, the draft forgets the assignment: the Theme keeps it off.
        let after = scratch.assignment(effect_id).unwrap_or_else(|| Assignment {
            enabled: false,
            parameters: BTreeMap::new(),
            overrides: BTreeMap::new(),
            ..before.clone()
        });
        self.model
            .write_theme_effect(&effect, &node, &before, &after)
    }

    pub fn set_effect_enabled(&mut self, effect_id: &str, enabled: bool) -> bool {
        self.run(effect_id, |draft| {
            draft.set_effect_enabled(effect_id, enabled)
        })
    }

    /// `Reset settings`: for an Effect of the Theme, the Theme forgets what it says of it, its
    /// switch included, and the Effect takes the registry's defaults again.
    pub fn reset_effect(&mut self, effect_id: &str) -> bool {
        let Some(node) = self.model.theme_effect_node(effect_id) else {
            return self.model.effects_mut().reset_effect(effect_id);
        };
        let prefix = format!("effects.{node}.");
        let mut theme = self.model.theme().values().clone();
        theme.retain(|key, _| !key.starts_with(&prefix));
        if theme == *self.model.theme().values() {
            return false;
        }
        self.model.theme_mut().set_values(theme);
        true
    }

    pub fn set_scope_kind(&mut self, effect_id: &str, kind: ScopeKind) -> bool {
        self.run(effect_id, |draft| draft.set_scope_kind(effect_id, kind))
    }

    pub fn set_scope_none(&mut self, effect_id: &str) -> bool {
        self.run(effect_id, |draft| draft.set_scope_none(effect_id))
    }

    pub fn set_kind_scope(&mut self, effect_id: &str, kind: Target, choice: KindChoice) -> bool {
        self.run(effect_id, |draft| {
            draft.set_kind_scope(effect_id, kind, choice)
        })
    }

    pub fn set_scope_surface(&mut self, effect_id: &str, surface_id: &str, included: bool) -> bool {
        self.run(effect_id, |draft| {
            draft.set_scope_surface(effect_id, surface_id, included)
        })
    }

    pub fn set_scope_presentation(
        &mut self,
        effect_id: &str,
        kind: PresentationKind,
        included: bool,
    ) -> bool {
        self.run(effect_id, |draft| {
            draft.set_scope_presentation(effect_id, kind, included)
        })
    }

    /// The switch of an Effect on a page where it plays: the Docks or the Bars of a kind
    /// page, all the popups or one kind of them. It turns the Effect on or off there alone, the
    /// other places unchanged; an Effect that was off comes on only there.
    pub fn switch_here(&mut self, effect_id: &str, here: SwitchPlace, on: bool) -> bool {
        let Some(effect) = self.model.effects_catalog().effect(effect_id).cloned() else {
            return false;
        };
        let was_on = self.model.effect_assignment(&effect).enabled;
        let popups: Vec<PresentationKind> = match here {
            SwitchPlace::Popups(Some(kind)) => vec![kind],
            SwitchPlace::Popups(None) => PresentationKind::ALL.to_vec(),
            SwitchPlace::Kind(_) => Vec::new(),
        };
        let mut changed = false;
        if on && !was_on {
            changed |= self.set_effect_enabled(effect_id, true);
            for kind in PresentationKind::ALL {
                if !popups.contains(&kind) {
                    changed |= self.set_scope_presentation(effect_id, kind, false);
                }
            }
            for target in [Target::Dock, Target::Bar] {
                if here != SwitchPlace::Kind(target) {
                    changed |= self.set_kind_on(effect_id, target, false);
                }
            }
        }
        match here {
            SwitchPlace::Kind(target) => changed |= self.set_kind_on(effect_id, target, on),
            SwitchPlace::Popups(_) => {
                for kind in popups {
                    changed |= self.set_scope_presentation(effect_id, kind, on);
                }
            }
        }
        changed
    }

    /// A switch of the Theme for the Docks or the Bars (`effects.<id>.dock|bar`): where the Effect
    /// plays, for an Effect of the Theme that reaches both. Nothing for any other.
    pub fn set_kind_on(&mut self, effect_id: &str, kind: Target, on: bool) -> bool {
        let (Some(node), Some(name)) = (self.model.theme_effect_node(effect_id), kind_switch(kind))
        else {
            return false;
        };
        let key = theme_key(&node, name);
        let Some(default) = self
            .model
            .registry()
            .param(&key)
            .map(|param| param.default.clone())
        else {
            return false;
        };
        let mut theme = self.model.theme().values().clone();
        let text = flag_text(on);
        if text == default {
            theme.remove(&key);
        } else {
            theme.insert(key, text);
        }
        if theme == *self.model.theme().values() {
            return false;
        }
        self.model.theme_mut().set_values(theme);
        true
    }

    pub fn set_parameter(
        &mut self,
        effect_id: &str,
        surface: Option<&str>,
        name: &str,
        value: Value,
    ) -> bool {
        self.run(effect_id, |draft| {
            draft.set_parameter(effect_id, surface, name, value)
        })
    }

    pub fn pick_choice(
        &mut self,
        effect_id: &str,
        surface: Option<&str>,
        name: &str,
        picked: Value,
        inherited: &Value,
    ) -> bool {
        self.run(effect_id, |draft| {
            draft.pick_choice(effect_id, surface, name, picked, inherited)
        })
    }

    pub fn clear_parameter(&mut self, effect_id: &str, surface: Option<&str>, name: &str) -> bool {
        self.run(effect_id, |draft| {
            draft.clear_parameter(effect_id, surface, name)
        })
    }

    /// « ↶ Undo unsaved change »: back to what Save last stored at this level.
    pub fn undo_parameter(&mut self, effect_id: &str, surface: Option<&str>, name: &str) -> bool {
        match self.model.effect_saved_parameter(effect_id, surface, name) {
            Some(saved) => self.set_parameter(effect_id, surface, name, saved),
            None => self.clear_parameter(effect_id, surface, name),
        }
    }

    pub fn set_override(&mut self, effect_id: &str, surface: &str, active: bool) -> bool {
        self.run(effect_id, |draft| {
            draft.set_override(effect_id, surface, active)
        })
    }

    /// Writes a whole assignment of the Effect where it is kept: the one of a Setup.
    pub fn put_assignment(&mut self, effect_id: &str, assignment: Value) -> bool {
        self.run(effect_id, |draft| {
            draft.edit(|content| {
                content
                    .assignments
                    .retain(|value| value.get("effect").and_then(Value::as_str) != Some(effect_id));
                content.assignments.push(assignment);
            });
            true
        })
    }

    /// The switch of an Effect on the line of an instance (the section `Effects` of a Dock or a
    /// Bar): off for this one only, or following again (`objects::set_instance_effect`).
    pub fn set_instance_effect(
        &mut self,
        effect_id: &str,
        kind: ObjectKind,
        name: &str,
        on: bool,
    ) -> bool {
        self.run(effect_id, |draft| {
            draft.edit(|content| {
                crate::objects::set_instance_effect(content, effect_id, kind, name, on)
            })
        })
    }

    pub fn set_override_enabled(
        &mut self,
        effect_id: &str,
        surface: &str,
        enabled: Option<bool>,
    ) -> bool {
        // An instance of the Theme's view has its own settings only once its layer holds one: the
        // override is opened for the switch to land in it.
        self.run(effect_id, |draft| {
            draft.set_override(effect_id, surface, true);
            draft.set_override_enabled(effect_id, surface, enabled)
        })
    }

    /// Clears the values the core refused; an Effect of the Theme has none of its own (the Theme
    /// validates what it holds).
    pub fn clear_refused_values(&mut self, effect_id: &str) -> bool {
        if self.model.theme_effect_node(effect_id).is_some() {
            return false;
        }
        self.model.effects_mut().clear_refused_values(effect_id)
    }

    /// The Effects draft itself, for what only it does (imports, deletions).
    pub fn draft(&mut self) -> &mut crate::drafts::EffectsDraft {
        self.model.effects_mut()
    }
}

/// Writing the parameters of an Effect, in the Effects draft or through [`EffectEdit`]: what a
/// gesture that writes several of them at once (a preset of Popup motion) needs.
pub trait ParamWrites {
    fn set_parameter(
        &mut self,
        effect_id: &str,
        surface: Option<&str>,
        name: &str,
        value: Value,
    ) -> bool;
    fn clear_parameter(&mut self, effect_id: &str, surface: Option<&str>, name: &str) -> bool;
}

impl ParamWrites for crate::drafts::EffectsDraft {
    fn set_parameter(
        &mut self,
        effect_id: &str,
        surface: Option<&str>,
        name: &str,
        value: Value,
    ) -> bool {
        crate::drafts::EffectsDraft::set_parameter(self, effect_id, surface, name, value)
    }

    fn clear_parameter(&mut self, effect_id: &str, surface: Option<&str>, name: &str) -> bool {
        crate::drafts::EffectsDraft::clear_parameter(self, effect_id, surface, name)
    }
}

impl ParamWrites for EffectEdit<'_> {
    fn set_parameter(
        &mut self,
        effect_id: &str,
        surface: Option<&str>,
        name: &str,
        value: Value,
    ) -> bool {
        EffectEdit::set_parameter(self, effect_id, surface, name, value)
    }

    fn clear_parameter(&mut self, effect_id: &str, surface: Option<&str>, name: &str) -> bool {
        EffectEdit::clear_parameter(self, effect_id, surface, name)
    }
}

/// A kind of popup set apart on its own page, and the kinds set apart on the page of all of them.
type PopupsApart = (
    Option<(PresentationKind, bool)>,
    Vec<(PresentationKind, bool)>,
);

/// Where the switch of an Effect stands: the page of the Docks or of the Bars, or the page of
/// the popups, all of them (`None`) or one kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwitchPlace {
    Kind(Target),
    Popups(Option<PresentationKind>),
}

#[cfg(test)]
#[path = "theme_effects_tests.rs"]
mod tests;
