//! Setups in the model: a whole desktop that can be sketched, tried on, kept or given back.
//!
//! The core reads the `.gloof-setup` archives and says what is inside ([`SetupAnalysis`],
//! `loof_ipc::setup`); this module decides what **Try on** does with it, without a view or a
//! network:
//!
//! - [`LayoutSketch`]: the layout of a desktop in a few numbers (screens, Status bars and Docks per
//!   edge, Modules per zone), for the card of a Setup and for the line `Its layout has 2 Docks`;
//! - [`plan_try_on`]: splits a Setup into the part that is **live** (Theme, layers, Effects, the live
//!   options of Modules that exist, all written as drafts the shell previews) and the **layout**
//!   (Surfaces and their Modules). A Setup is a whole: Try on takes the layout as drafts too
//!   ([`SettingsModel::try_on_whole`](crate::SettingsModel::try_on_whole)), and it only shows at the
//!   Save, since it restarts the shell;
//! - [`TryOn`]: what was written, so that `Go back` restores exactly that and nothing else. `Keep`
//!   is the single Save of Carve, `Go back` the discard of these writes
//!   ([`SettingsModel::try_on`](crate::SettingsModel::try_on)).
//!
//! A Setup **declares** values; it never erases. An Effect it does not list stays as it is, a
//! Module option it does not set keeps its value. The Theme composition is the exception: a Setup
//! that names a Theme names its layers too, and they replace the current ones.
//!
//! Try on never changes the Windows wallpaper: a Setup that names one only says so
//! ([`WallpaperNote`]), and `Use its wallpaper` is a separate, explicit step of the shell.

use std::collections::{BTreeMap, BTreeSet};

use loof_ipc::setup::{
    Desktop, Dropped, DroppedKind, PackageKind, Screen, ScreenMatch, ScreenRole, SetupAnalysis,
    SetupEffect, SetupManifest, ThemeFallback,
};
use serde_json::{Map, Value};

use crate::cost::Cost;
use crate::drafts::Composition;
use crate::engine::Values;
use crate::nav::ObjectKind;
use crate::objects::{self, Zone};
use crate::overview::Edge;
use crate::registry::Registry;
use crate::setup_contents::SetupContents;
use crate::state::SettingsModel;

/// The label of the band's way back.
pub const GO_BACK: &str = "Go back";
/// The label of the band's way to keep.
pub const KEEP: &str = "Keep";

// ---------------------------------------------------------------------------------------------
// The sketch of a layout
// ---------------------------------------------------------------------------------------------

/// A Status bar or a Dock, as the sketch draws it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectSketch {
    pub kind: ObjectKind,
    pub name: String,
    /// The edge it rests against, inherited from the Defaults when it does not say.
    pub edge: Edge,
    /// The Modules in the Start, Center and End zones.
    pub modules: [usize; 3],
}

impl ObjectSketch {
    /// The Modules of one zone.
    pub fn modules_in(&self, zone: Zone) -> usize {
        self.modules[zone_slot(zone)]
    }

    /// The Modules of the three zones.
    pub fn module_total(&self) -> usize {
        self.modules.iter().sum()
    }
}

fn zone_slot(zone: Zone) -> usize {
    match zone {
        Zone::Start => 0,
        Zone::Center => 1,
        Zone::End => 2,
    }
}

/// A screen of the sketch: a role, never a hardware identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenSketch {
    pub role: ScreenRole,
    /// For an `Ordinal` screen: which one, from 1.
    pub index: Option<u8>,
    pub objects: Vec<ObjectSketch>,
}

impl ScreenSketch {
    /// "Primary screen", "Screen 2".
    pub fn label(&self) -> String {
        match (self.role, self.index) {
            (ScreenRole::Primary, _) => "Primary screen".to_owned(),
            (ScreenRole::Ordinal, Some(index)) => format!("Screen {}", u32::from(index) + 1),
            (ScreenRole::Ordinal, None) => "Another screen".to_owned(),
        }
    }

    /// The objects resting against `edge`, in configuration order.
    pub fn on_edge(&self, edge: Edge) -> impl Iterator<Item = &ObjectSketch> {
        self.objects
            .iter()
            .filter(move |object| object.edge == edge)
    }
}

/// The layout of a desktop in a few numbers: the card of a Setup draws it, the layout offer
/// counts it. Built from a configuration ([`LayoutSketch::of_config`]) or from the layout a Setup
/// carries ([`LayoutSketch::of_desktop`]), the same way.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LayoutSketch {
    /// The primary screen first, then the others by rank. A screen without an object is not here.
    pub screens: Vec<ScreenSketch>,
}

impl LayoutSketch {
    /// The layout of a configuration (`surface[]`, `defaults`): the screens other than the primary
    /// one are ranked in the order the objects name them.
    pub fn of_config(registry: &Registry, config: &Value) -> Self {
        let placed = placed_objects(registry, config);
        let mut others: Vec<String> = Vec::new();
        for (monitor, _) in &placed {
            if !is_primary_text(monitor) && !others.contains(monitor) {
                others.push(monitor.clone());
            }
        }
        Self::group(placed, |monitor| {
            if is_primary_text(monitor) {
                (ScreenRole::Primary, None)
            } else {
                let rank = others
                    .iter()
                    .position(|other| other == monitor)
                    .unwrap_or(0)
                    + 1;
                (ScreenRole::Ordinal, u8::try_from(rank).ok())
            }
        })
    }

    /// The layout a Setup carries. `screens` are its logical screens: a Surface names one by id, and
    /// an unknown or missing id reads as the primary screen, like the shell does.
    pub fn of_desktop(registry: &Registry, desktop: &Desktop, screens: &[Screen]) -> Self {
        let config = pseudo_config(desktop, |surface| {
            // A sketch looks at the screen id as is; the mapping to the machine comes later.
            surface
                .get("screen")
                .cloned()
                .map(|screen| ("monitor", screen))
        });
        let placed = placed_objects(registry, &config);
        Self::group(placed, |id| {
            screens
                .iter()
                .find(|screen| screen.id == id)
                .map_or((ScreenRole::Primary, None), |screen| {
                    (screen.role, screen.index)
                })
        })
    }

    fn group(
        placed: Vec<(String, ObjectSketch)>,
        role_of: impl Fn(&str) -> (ScreenRole, Option<u8>),
    ) -> Self {
        let mut screens: Vec<ScreenSketch> = Vec::new();
        for (monitor, object) in placed {
            let (role, index) = role_of(&monitor);
            match screens
                .iter_mut()
                .find(|screen| screen.role == role && screen.index == index)
            {
                Some(screen) => screen.objects.push(object),
                None => screens.push(ScreenSketch {
                    role,
                    index,
                    objects: vec![object],
                }),
            }
        }
        screens.sort_by_key(|screen| (screen.role != ScreenRole::Primary, screen.index));
        Self { screens }
    }

    /// Every object, screen by screen.
    pub fn objects(&self) -> impl Iterator<Item = &ObjectSketch> {
        self.screens.iter().flat_map(|screen| screen.objects.iter())
    }

    /// How many Status bars or Docks there are.
    pub fn count(&self, kind: ObjectKind) -> usize {
        self.objects().filter(|object| object.kind == kind).count()
    }

    pub fn is_empty(&self) -> bool {
        self.screens.is_empty()
    }

    /// The Modules of every object.
    pub fn module_total(&self) -> usize {
        self.objects().map(ObjectSketch::module_total).sum()
    }

    /// "2 Docks", "1 Status bar and 1 Dock", "2 Docks on 2 screens"; "no Status bar or Dock" when
    /// the layout holds none.
    pub fn summary(&self) -> String {
        let part = |kind: ObjectKind| match self.count(kind) {
            0 => None,
            1 => Some(format!("1 {}", kind.singular())),
            count => Some(format!("{count} {}", kind.plural())),
        };
        let parts: Vec<String> = [ObjectKind::StatusBar, ObjectKind::Dock]
            .into_iter()
            .filter_map(part)
            .collect();
        if parts.is_empty() {
            return "no Bar or Dock".to_owned();
        }
        let mut text = parts.join(" and ");
        if self.screens.len() > 1 {
            text.push_str(&format!(" on {} screens", self.screens.len()));
        }
        text
    }
}

fn is_primary_text(monitor: &str) -> bool {
    monitor.is_empty() || monitor == "primary"
}

/// A configuration made of the layout of a Setup, so that the code that reads a configuration
/// reads it too. `rename` turns a Surface's own key into another (`screen` into `monitor`).
fn pseudo_config(
    desktop: &Desktop,
    rename: impl Fn(&Map<String, Value>) -> Option<(&'static str, Value)>,
) -> Value {
    let surfaces: Vec<Value> = desktop
        .surfaces
        .iter()
        .map(|surface| {
            let mut surface = surface.clone();
            if let Some((key, value)) = rename(&surface) {
                surface.remove("screen");
                surface.insert(key.to_owned(), value);
            }
            Value::Object(surface)
        })
        .collect();
    let mut config = Map::new();
    config.insert("surface".to_owned(), Value::Array(surfaces));
    config.insert(
        "defaults".to_owned(),
        Value::Object(desktop.defaults.clone()),
    );
    Value::Object(config)
}

/// The objects of a configuration, each with the text that names its screen.
fn placed_objects(registry: &Registry, config: &Value) -> Vec<(String, ObjectSketch)> {
    let mut placed = Vec::new();
    for kind in [ObjectKind::StatusBar, ObjectKind::Dock] {
        let inherited_edge = objects::inherited_edge(registry, config, kind);
        let defaults = config
            .get("defaults")
            .and_then(|defaults| defaults.get(kind.type_key()));
        for name in crate::nav::object_instances(config, kind) {
            let Some(surface) = objects::find_instance(config, kind, &name) else {
                continue;
            };
            let text = |key: &str| surface.get(key).and_then(Value::as_str).map(str::to_owned);
            let monitor = text("monitor")
                .or_else(|| {
                    defaults
                        .and_then(|defaults| defaults.get("monitor"))
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                })
                .unwrap_or_else(|| "primary".to_owned());
            let edge = text("edge")
                .or_else(|| inherited_edge.clone())
                .unwrap_or_default();
            let mut modules = [0; 3];
            for zone in Zone::ALL {
                modules[zone_slot(zone)] = surface
                    .get(zone.key())
                    .and_then(Value::as_array)
                    .map_or(0, Vec::len);
            }
            placed.push((
                monitor,
                ObjectSketch {
                    kind,
                    edge: Edge::parse(&edge, kind),
                    name,
                    modules,
                },
            ));
        }
    }
    placed
}

// ---------------------------------------------------------------------------------------------
// The plan of a Try on
// ---------------------------------------------------------------------------------------------

/// The Setup being tried on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetupName {
    pub id: String,
    pub name: String,
    pub author: Option<String>,
}

impl SetupName {
    /// "Night Harbor by Mira", or the name alone.
    pub fn with_author(&self) -> String {
        match &self.author {
            Some(author) => format!("{} by {author}", self.name),
            None => self.name.clone(),
        }
    }

    /// The text of the band: `Trying on Night Harbor by Mira`.
    pub fn headline(&self) -> String {
        format!("Trying on {}", self.with_author())
    }
}

/// The base Theme and layers a Setup puts in the composition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompositionStep {
    pub from: Composition,
    pub to: Composition,
}

/// An Effect the Setup assigns.
#[derive(Clone, Debug, PartialEq)]
pub struct EffectStep {
    pub effect: String,
    pub name: String,
    /// The assignment as the Setup declares it, in the shape of `settings.save`.
    pub assignment: Value,
    /// The assignment of the draft before the Try on.
    pub before: Option<Value>,
    /// What gets written for the Surfaces that exist now. `None`: it targets Surfaces only the
    /// Setup's layout has, and waits for the layout to be taken.
    pub fitted: Option<Value>,
}

/// Where a Module option lives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OptionPlace {
    /// An occurrence in a zone of an object.
    Occurrence {
        kind: ObjectKind,
        surface: String,
        zone: Zone,
        index: usize,
    },
    /// The default values of the Module type (Module defaults).
    Defaults,
}

/// A Module option the shell applies without a restart that the Setup sets.
#[derive(Clone, Debug, PartialEq)]
pub struct OptionStep {
    pub module: String,
    pub key: String,
    pub place: OptionPlace,
    pub before: Option<Value>,
    pub after: Value,
}

/// What a layout the Setup carries would replace: the Surfaces and the tables of defaults it names.
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutOffer {
    pub from: LayoutSketch,
    pub to: LayoutSketch,
    /// The Surfaces of the Setup, on this machine's screens (`monitor`).
    pub(crate) surfaces: Vec<Value>,
    /// The tables of `defaults` it carries (`bar`, `dock`, and `modules.<type>` one by one).
    pub(crate) defaults: Map<String, Value>,
    /// The style of each of its Surfaces, by the name of the Surface: what the layout
    /// writes as the drafts of the instances. A Surface with no entry has no style of its own.
    pub(crate) looks: BTreeMap<String, Values>,
    /// Using it restarts the shell. A layout that only moves Modules around, or changes live
    /// options, does not.
    pub restarts: bool,
}

impl LayoutOffer {
    /// `Its layout has 2 Docks`.
    pub fn summary(&self) -> String {
        format!("Its layout has {}", self.to.summary())
    }

    pub fn cost(&self) -> Cost {
        if self.restarts {
            Cost::Restart
        } else {
            Cost::Live
        }
    }
}

/// A package the Setup names that this machine lacks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeftOut {
    pub kind: PackageKind,
    pub id: String,
    /// The Theme used instead, for a base that fell back to the default.
    pub instead: Option<String>,
}

impl LeftOut {
    pub fn sentence(&self) -> String {
        match (self.kind, &self.instead) {
            (PackageKind::Theme, Some(instead)) => {
                format!(
                    "Theme {} is not installed; {instead} is used instead",
                    self.id
                )
            }
            (PackageKind::Theme, None) => {
                format!("Theme {} is not installed; your Theme stays", self.id)
            }
            (PackageKind::Layer, _) => {
                format!("Layer {} is not installed and was left out", self.id)
            }
            (PackageKind::Effect, _) => {
                format!("Effect {} is not installed and was left out", self.id)
            }
        }
    }
}

/// The wallpaper a Setup names. Try on leaves the Windows wallpaper alone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WallpaperNote {
    pub title: Option<String>,
    pub credit: Option<String>,
    pub url: Option<String>,
    /// The archive carries the picture: `Use its wallpaper` can set it.
    pub embedded: bool,
}

/// One line of what a Try on does, in the words of the recap.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrySentence {
    pub sentence: String,
    /// What it reaches: "Whole desktop", "All Docks", "Every Clock".
    pub scope: String,
    pub cost: Cost,
}

/// What Try on does with a Setup, before it does anything.
#[derive(Clone, Debug, PartialEq)]
pub struct TryOnPlan {
    pub setup: SetupName,
    pub composition: Option<CompositionStep>,
    pub effects: Vec<EffectStep>,
    pub options: Vec<OptionStep>,
    pub layout: Option<LayoutOffer>,
    pub left_out: Vec<LeftOut>,
    /// What the archive did not carry (Modules that are code, pinned items, paths): said again, as
    /// the analysis put it.
    pub not_included: Vec<Dropped>,
    pub wallpaper: Option<WallpaperNote>,
    /// What the Setup holds, by name: the sentence of its card and of the band.
    pub contents: SetupContents,
}

impl TryOnPlan {
    /// The live part writes nothing (the layout may still be taken).
    pub fn is_empty_live(&self) -> bool {
        self.composition.is_none()
            && self.options.is_empty()
            && !self.effects.iter().any(|step| step.fitted.is_some())
    }

    /// The Setup changes nothing: the desktop already is what it describes.
    pub fn changes_nothing(&self) -> bool {
        self.is_empty_live() && self.layout.is_none()
    }

    /// What Try on changes on this desktop, in one sentence: `Changes your Theme and 1 Layer.` It
    /// counts what the plan writes now (the Theme, the layers, the Effects that have a Surface to
    /// reach, the Module options) and nothing the plan only offers. `None` when nothing is written
    /// (the band then says that the desktop already looks like the Setup). `took_layout`: the
    /// layout was taken too: it is a change that waits for the Keep, and the line says so
    /// (`Changes your Theme now, and your layout when you keep it.`); otherwise it stays.
    pub fn changes_line(&self, took_layout: bool) -> Option<String> {
        let mut parts: Vec<String> = Vec::new();
        if let Some(step) = &self.composition {
            if step.to.base != step.from.base {
                parts.push("your Theme".to_owned());
            }
            if step.to.layers != step.from.layers || step.to.targets != step.from.targets {
                parts.push(match step.to.layers.len() {
                    0 => "your Layers".to_owned(),
                    1 => "1 Layer".to_owned(),
                    count => format!("{count} Layers"),
                });
            }
        }
        let effects = self
            .effects
            .iter()
            .filter(|step| step.fitted.is_some())
            .count();
        match effects {
            0 => {}
            1 => parts.push("1 Effect".to_owned()),
            count => parts.push(format!("{count} Effects")),
        }
        match self.options.len() {
            0 => {}
            1 => parts.push("1 Module option".to_owned()),
            count => parts.push(format!("{count} Module options")),
        }
        let list = |parts: &[String]| match parts.split_last() {
            None => None,
            Some((last, [])) => Some(last.clone()),
            Some((last, rest)) => Some(format!("{} and {last}", rest.join(", "))),
        };
        if took_layout && self.layout.is_some() {
            return Some(match list(&parts) {
                Some(live) => format!("Changes {live} now, and your layout when you keep it."),
                None => "Changes your layout when you keep it.".to_owned(),
            });
        }
        let live = list(&parts)?;
        Some(format!("Changes {live}. Your layout stays."))
    }

    /// What the live part writes, as sentences with their scope: the Theme, the layers, each
    /// Effect, each Module option. `names` turns a Theme id into its name.
    pub fn sentences(&self, theme_name: impl Fn(&str) -> String) -> Vec<TrySentence> {
        let mut lines = Vec::new();
        if let Some(step) = &self.composition {
            let name = |id: &str| theme_name(id);
            if step.to.base != step.from.base {
                let before = step
                    .from
                    .base
                    .as_deref()
                    .map_or_else(|| "none".to_owned(), name);
                let after = step
                    .to
                    .base
                    .as_deref()
                    .map_or_else(|| "none".to_owned(), name);
                lines.push(TrySentence {
                    sentence: format!("Theme: {before} → {after}"),
                    scope: crate::recap::DESKTOP.to_owned(),
                    cost: Cost::Live,
                });
            }
            if step.to.layers != step.from.layers {
                let names = |ids: &[String]| match ids {
                    [] => "none".to_owned(),
                    ids => ids.iter().map(|id| name(id)).collect::<Vec<_>>().join(", "),
                };
                lines.push(TrySentence {
                    sentence: format!(
                        "Layers: {} → {}",
                        names(&step.from.layers),
                        names(&step.to.layers)
                    ),
                    scope: crate::recap::DESKTOP.to_owned(),
                    cost: Cost::Live,
                });
            }
        }
        for step in self.effects.iter() {
            // Only what is written now: an Effect that targets nothing yet waits for the layout.
            let Some(fitted) = &step.fitted else {
                continue;
            };
            let enabled = fitted["enabled"].as_bool().unwrap_or(true);
            let was_on = step
                .before
                .as_ref()
                .map(|before| before["enabled"].as_bool().unwrap_or(true));
            let sentence = match (was_on, enabled) {
                (None, true) | (Some(false), true) => format!("Turns on the Effect {}", step.name),
                (None, false) => format!("Adds the Effect {}, turned off", step.name),
                (Some(true), false) => format!("Turns off the Effect {}", step.name),
                (Some(_), _) => format!("Sets up the Effect {}", step.name),
            };
            lines.push(TrySentence {
                sentence,
                scope: scope_text(&fitted["scope"]),
                cost: Cost::Live,
            });
        }
        for step in &self.options {
            let scope = match &step.place {
                OptionPlace::Occurrence { surface, .. } => surface.clone(),
                OptionPlace::Defaults => {
                    format!(
                        "Every {}",
                        crate::carve::module_noun(&crate::change_lines::capitalised(&step.module))
                    )
                }
            };
            lines.push(TrySentence {
                sentence: format!(
                    "{}: {} → {}",
                    crate::change_lines::capitalised(&step.key.replace('_', " ")),
                    crate::change_lines::describe_value(step.before.as_ref()),
                    crate::change_lines::describe_value(Some(&step.after))
                ),
                scope,
                cost: Cost::Live,
            });
        }
        lines
    }
}

fn scope_text(scope: &Value) -> String {
    match scope["kind"].as_str().unwrap_or("") {
        "all_docks" => "All Docks".to_owned(),
        "all_bars" => "All Bars".to_owned(),
        "all_surfaces" => "All Docks and Bars".to_owned(),
        "all_notification_panels" => "Notification panel".to_owned(),
        "presentations" => "Popups".to_owned(),
        "per_kind" => crate::recap::per_kind_words(scope),
        _ => {
            let ids: Vec<&str> = scope["ids"]
                .as_array()
                .map(|ids| ids.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            if ids.is_empty() {
                "Selected objects".to_owned()
            } else {
                ids.join(", ")
            }
        }
    }
}

/// A group of things the archive left out, as a sentence: `2 Modules not included (weather, notes)`.
pub fn dropped_sentence(dropped: &Dropped) -> String {
    let count = dropped.count;
    let plural = |one: &str, many: &str| if count == 1 { one } else { many }.to_owned();
    let names = if dropped.names.is_empty() {
        String::new()
    } else {
        format!(" ({})", dropped.names.join(", "))
    };
    match dropped.kind {
        DroppedKind::ThirdPartyModules => format!(
            "{count} {} not included{names}",
            plural("Module is", "Modules are")
        ),
        DroppedKind::PinnedItems => "Pinned items are not included".to_owned(),
        DroppedKind::LocalPaths => format!(
            "{count} {} on the author's computer left out",
            plural("path", "paths")
        ),
        DroppedKind::InvalidValues => {
            format!("{count} {} set aside", plural("value was", "values were"))
        }
        DroppedKind::UnmatchedSurfaces => format!(
            "{count} {} no screen of yours{names}, so {} the primary screen",
            plural("Surface has", "Surfaces have"),
            plural("it goes to", "they go to")
        ),
        DroppedKind::MissingEffects => format!(
            "{count} {} not installed and not included{names}",
            plural("Effect is", "Effects are")
        ),
    }
}

/// The assignment of a Setup's Effect, in the shape the Effects draft holds. `None` when it names
/// no scope and the draft has none to keep.
fn assignment_of(effect: &SetupEffect, current: Option<&Value>) -> Option<Value> {
    let mut assignment = Map::new();
    assignment.insert("effect".to_owned(), Value::String(effect.id.clone()));
    assignment.insert("enabled".to_owned(), Value::Bool(effect.enabled));
    let scope = if effect.scope.is_empty() {
        current.and_then(|current| current.get("scope")).cloned()?
    } else {
        Value::Object(effect.scope.clone())
    };
    assignment.insert("scope".to_owned(), scope);
    if !effect.params.is_empty() {
        assignment.insert(
            "parameters".to_owned(),
            Value::Object(effect.params.clone()),
        );
    }
    if !effect.overrides.is_empty() {
        assignment.insert(
            "overrides".to_owned(),
            Value::Object(effect.overrides.clone()),
        );
    }
    Some(Value::Object(assignment))
}

/// The assignment as it can be written while only the Surfaces in `names` exist: a scope by id and
/// the per-Surface overrides keep what exists. `None` when nothing it targets exists.
pub(crate) fn fit_assignment(assignment: &Value, names: &BTreeSet<String>) -> Option<Value> {
    let mut fitted = assignment.clone();
    let scope = fitted.get_mut("scope").and_then(Value::as_object_mut)?;
    if scope.get("kind").and_then(Value::as_str) == Some("surfaces") {
        let kept: Vec<Value> = scope
            .get("ids")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|id| id.as_str().is_some_and(|id| names.contains(id)))
            .cloned()
            .collect();
        if kept.is_empty() {
            return None;
        }
        scope.insert("ids".to_owned(), Value::Array(kept));
    }
    if let Some(overrides) = fitted.get_mut("overrides").and_then(Value::as_object_mut) {
        overrides.retain(|surface, _| names.contains(surface));
        if overrides.is_empty() {
            fitted.as_object_mut()?.remove("overrides");
        }
    }
    Some(fitted)
}

/// The names of the Status bars and Docks of a configuration.
pub(crate) fn surface_names(config: &Value) -> BTreeSet<String> {
    [ObjectKind::StatusBar, ObjectKind::Dock]
        .into_iter()
        .flat_map(|kind| crate::nav::object_instances(config, kind))
        .collect()
}

/// What Try on does with `setup` on this desktop. Reads the drafts (the Setup lands on top of what
/// is being edited, and `Go back` takes it off again), writes nothing.
pub fn plan_try_on(setup: &SetupAnalysis, model: &SettingsModel) -> TryOnPlan {
    let manifest = &setup.manifest;
    let mut left_out = Vec::new();
    let composition = plan_composition(manifest, model, &mut left_out);
    let effects = plan_effects(manifest, model, &mut left_out);
    let (options, layout) = plan_desktop(setup, model);
    let contents = SetupContents::of(model, setup, &left_out);
    TryOnPlan {
        setup: SetupName {
            id: manifest.id.clone(),
            name: manifest.name.clone(),
            author: manifest.author.clone(),
        },
        composition,
        effects,
        options,
        layout,
        left_out,
        not_included: setup.dropped.clone(),
        wallpaper: manifest.wallpaper.as_ref().map(|wallpaper| WallpaperNote {
            title: wallpaper.title.clone(),
            credit: wallpaper.credit.clone(),
            url: wallpaper.url.clone(),
            embedded: wallpaper.embedded_file.is_some(),
        }),
        contents,
    }
}

fn plan_composition(
    manifest: &SetupManifest,
    model: &SettingsModel,
    left_out: &mut Vec<LeftOut>,
) -> Option<CompositionStep> {
    let theme = &manifest.theme;
    if theme.base.is_none() && theme.layers.is_empty() {
        return None;
    }
    let library = model.library()?;
    let from = model.composition().draft().clone();
    let mut to = from.clone();
    if let Some(base) = &theme.base {
        match library.theme(&base.id).filter(|entry| !entry.is_layer()) {
            Some(entry) => to.base = Some(entry.id.clone()),
            None => {
                // The default Theme only when the Setup asked for it; otherwise the Theme stays.
                let default = (base.fallback == ThemeFallback::Bundled)
                    .then(|| {
                        library
                            .themes
                            .iter()
                            .find(|entry| entry.undeletable && !entry.is_layer())
                    })
                    .flatten();
                left_out.push(LeftOut {
                    kind: PackageKind::Theme,
                    id: base.id.clone(),
                    instead: default.map(|entry| entry.name.clone()),
                });
                if let Some(default) = default {
                    to.base = Some(default.id.clone());
                }
            }
        }
    }
    // The Setup's layers replace the current ones, and say where they apply.
    to.layers.clear();
    to.targets.clear();
    for layer in &theme.layers {
        match library.theme(&layer.id).filter(|entry| entry.is_layer()) {
            Some(entry) => {
                to.layers.push(entry.id.clone());
                if !layer.targets.is_empty() {
                    let mut targets = layer.targets.clone();
                    targets.sort();
                    to.targets.insert(entry.id.clone(), targets);
                }
            }
            None => left_out.push(LeftOut {
                kind: PackageKind::Layer,
                id: layer.id.clone(),
                instead: None,
            }),
        }
    }
    (to != from).then_some(CompositionStep { from, to })
}

fn plan_effects(
    manifest: &SetupManifest,
    model: &SettingsModel,
    left_out: &mut Vec<LeftOut>,
) -> Vec<EffectStep> {
    let effects = model.effects();
    let names = surface_names(model.config().draft());
    let mut steps = Vec::new();
    for effect in &manifest.effects {
        let installed = effects
            .is_available()
            .then(|| {
                effects
                    .draft()
                    .effects
                    .iter()
                    .find(|installed| installed["id"] == effect.id.as_str())
            })
            .flatten();
        let Some(installed) = installed else {
            left_out.push(LeftOut {
                kind: PackageKind::Effect,
                id: effect.id.clone(),
                instead: None,
            });
            continue;
        };
        let before = effects
            .draft()
            .assignments
            .iter()
            .find(|assignment| assignment["effect"] == effect.id.as_str())
            .cloned();
        let Some(assignment) = assignment_of(effect, before.as_ref()) else {
            left_out.push(LeftOut {
                kind: PackageKind::Effect,
                id: effect.id.clone(),
                instead: None,
            });
            continue;
        };
        let fitted = fit_assignment(&assignment, &names);
        if fitted.is_some() && fitted == before {
            continue;
        }
        steps.push(EffectStep {
            effect: effect.id.clone(),
            name: installed["name"].as_str().unwrap_or(&effect.id).to_owned(),
            assignment,
            before,
            fitted,
        });
    }
    steps
}

/// The layout of a Setup on this machine: its Surfaces name `screen`s, the analysis says which
/// monitor each is proposed to, and the primary screen takes the ones with no counterpart.
fn surfaces_on_this_machine(desktop: &Desktop, matches: &[ScreenMatch]) -> Vec<Value> {
    desktop
        .surfaces
        .iter()
        .map(|surface| {
            let mut surface = surface.clone();
            if let Some(Value::String(screen)) = surface.remove("screen") {
                let monitor = matches
                    .iter()
                    .find(|candidate| candidate.screen == screen)
                    .and_then(|candidate| candidate.monitor.clone())
                    .unwrap_or_else(|| "primary".to_owned());
                surface.insert("monitor".to_owned(), Value::String(monitor));
            }
            Value::Object(surface)
        })
        .collect()
}

/// The Surface without the reference to a style of the archive.
fn without_look(mut surface: Value) -> Value {
    if let Some(object) = surface.as_object_mut() {
        object.remove("look");
    }
    surface
}

/// The styles a Setup carries, by the name of the Surface that points at them.
fn looks_of(manifest: &SetupManifest, surfaces: &[Value]) -> BTreeMap<String, Values> {
    surfaces
        .iter()
        .filter_map(|surface| {
            let name = surface.get("name")?.as_str()?;
            let look = surface.get("look")?.as_str()?;
            let carried = manifest
                .looks
                .iter()
                .find(|candidate| candidate.id == look)?;
            Some((name.to_owned(), carried.values.clone()))
        })
        .collect()
}

/// `config` with the Setup's layout in it: the Surfaces replaced, the tables of defaults it carries
/// replaced one by one (`modules` per Module type), everything else untouched.
pub(crate) fn with_layout(
    config: &Value,
    surfaces: &[Value],
    defaults: &Map<String, Value>,
) -> Value {
    let mut candidate = config.clone();
    if !candidate.is_object() {
        candidate = Value::Object(Map::new());
    }
    let root = candidate.as_object_mut().expect("an object");
    if !surfaces.is_empty() {
        root.insert("surface".to_owned(), Value::Array(surfaces.to_vec()));
    }
    if !defaults.is_empty() {
        let table = root
            .entry("defaults".to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
        if !table.is_object() {
            *table = Value::Object(Map::new());
        }
        let table = table.as_object_mut().expect("an object");
        for (key, value) in defaults {
            match (key.as_str(), value) {
                ("modules", Value::Object(modules)) => {
                    let kept = table
                        .entry("modules".to_owned())
                        .or_insert_with(|| Value::Object(Map::new()));
                    if !kept.is_object() {
                        *kept = Value::Object(Map::new());
                    }
                    let kept = kept.as_object_mut().expect("an object");
                    for (module, options) in modules {
                        kept.insert(module.clone(), options.clone());
                    }
                }
                _ => {
                    table.insert(key.clone(), value.clone());
                }
            }
        }
    }
    candidate
}

fn plan_desktop(
    setup: &SetupAnalysis,
    model: &SettingsModel,
) -> (Vec<OptionStep>, Option<LayoutOffer>) {
    let Some(desktop) = &setup.manifest.desktop else {
        return (Vec::new(), None);
    };
    let config = model.config().draft();
    let live = model.config_schema().live_options();
    let surfaces = surfaces_on_this_machine(desktop, &setup.screens);
    // The references of the archive (`look`) mean nothing to this configuration: the styles go to the
    // drafts of the instances, and the Save gives each one a layer of its own.
    let looks = looks_of(&setup.manifest, &surfaces);
    let surfaces: Vec<Value> = surfaces.into_iter().map(without_look).collect();
    let options = live_option_steps(config, desktop, &surfaces, &live);

    // What the config looks like once the live options are in; whatever still differs from the
    // Setup's layout is the offer.
    let mut applied = config.clone();
    for step in &options {
        write_option(
            &mut applied,
            model.config().baseline(),
            step,
            Some(step.after.clone()),
        );
    }
    let candidate = with_layout(&applied, &surfaces, &desktop.defaults);
    if layout_key(&candidate) == layout_key(&applied) {
        return (options, None);
    }
    let restarts =
        !loof_ipc::live_config::differs_only_by_live_options(&applied, &candidate, &live);
    let registry = model.registry();
    let offer = LayoutOffer {
        from: LayoutSketch::of_config(registry, config),
        to: LayoutSketch::of_desktop(registry, desktop, &setup.manifest.screens),
        surfaces,
        defaults: desktop.defaults.clone(),
        looks,
        restarts,
    };
    (options, Some(offer))
}

/// A configuration as the layout comparison reads it: a Surface that names no monitor is on the
/// primary one, as the shell reads it, so that a Setup is not a different layout for writing
/// `monitor = "primary"` where the user's file leaves it out.
fn layout_key(config: &Value) -> Value {
    let mut key = config.clone();
    if let Some(surfaces) = key.get_mut("surface").and_then(Value::as_array_mut) {
        for surface in surfaces.iter_mut().filter_map(Value::as_object_mut) {
            surface
                .entry("monitor".to_owned())
                .or_insert_with(|| Value::String("primary".to_owned()));
        }
    }
    key
}

/// The live options of Modules that exist on both sides: an occurrence of the same type in the
/// same zone of an object of the same name (the n-th of that type in the zone), and the defaults
/// of a Module type. Only what the Setup declares is written.
fn live_option_steps(
    config: &Value,
    desktop: &Desktop,
    surfaces: &[Value],
    live: &loof_ipc::live_config::LiveOptions,
) -> Vec<OptionStep> {
    let is_live =
        |module: &str, key: &str| live.modules.contains(&(module.to_owned(), key.to_owned()));
    let mut steps = Vec::new();
    for surface in surfaces {
        let Some(kind) = surface
            .get("type")
            .and_then(Value::as_str)
            .and_then(ObjectKind::of_type_key)
        else {
            continue;
        };
        let Some(name) = surface.get("name").and_then(Value::as_str) else {
            continue;
        };
        if objects::find_instance(config, kind, name).is_none() {
            continue;
        }
        for zone in Zone::ALL {
            let wanted: Vec<(String, Map<String, Value>)> = surface
                .get(zone.key())
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(objects::declaration_parts)
                .collect();
            let present = objects::occurrences(config, kind, name, zone);
            let mut counts: std::collections::HashMap<&str, usize> =
                std::collections::HashMap::new();
            for (module, options) in &wanted {
                let seen = counts.entry(module.as_str()).or_insert(0);
                let rank = *seen;
                *seen += 1;
                let Some(occurrence) = present
                    .iter()
                    .filter(|occurrence| &occurrence.module_type == module)
                    .nth(rank)
                else {
                    continue;
                };
                for (key, after) in options {
                    if !is_live(module, key) || occurrence.options.get(key) == Some(after) {
                        continue;
                    }
                    steps.push(OptionStep {
                        module: module.clone(),
                        key: key.clone(),
                        place: OptionPlace::Occurrence {
                            kind,
                            surface: name.to_owned(),
                            zone,
                            index: occurrence.index,
                        },
                        before: occurrence.options.get(key).cloned(),
                        after: after.clone(),
                    });
                }
            }
        }
    }
    let wanted = desktop
        .defaults
        .get("modules")
        .and_then(Value::as_object)
        .into_iter()
        .flatten();
    for (module, options) in wanted {
        let Some(options) = options.as_object() else {
            continue;
        };
        for (key, after) in options {
            let before = config
                .get("defaults")
                .and_then(|defaults| defaults.get("modules"))
                .and_then(|modules| modules.get(module))
                .and_then(|options| options.get(key));
            if !is_live(module, key) || before == Some(after) {
                continue;
            }
            steps.push(OptionStep {
                module: module.clone(),
                key: key.clone(),
                place: OptionPlace::Defaults,
                before: before.cloned(),
                after: after.clone(),
            });
        }
    }
    steps
}

/// Writes (`Some`) or removes (`None`) the option of a step in `config`. `false` when the place
/// does not hold the Module any more.
pub(crate) fn write_option(
    config: &mut Value,
    baseline: &Value,
    step: &OptionStep,
    value: Option<Value>,
) -> bool {
    match &step.place {
        OptionPlace::Occurrence {
            kind,
            surface,
            zone,
            index,
        } => {
            let here = objects::occurrence_at(config, *kind, surface, *zone, *index);
            if here.is_none_or(|occurrence| occurrence.module_type != step.module) {
                return false;
            }
            objects::set_occurrence_option(config, *kind, surface, *zone, *index, &step.key, value)
        }
        OptionPlace::Defaults => {
            objects::set_module_default(config, baseline, &step.module, &step.key, value);
            true
        }
    }
}

/// The option of a step as `config` holds it now.
pub(crate) fn read_option(config: &Value, step: &OptionStep) -> Option<Value> {
    match &step.place {
        OptionPlace::Occurrence {
            kind,
            surface,
            zone,
            index,
        } => objects::occurrence_at(config, *kind, surface, *zone, *index)
            .filter(|occurrence| occurrence.module_type == step.module)
            .and_then(|occurrence| occurrence.options.get(&step.key).cloned()),
        OptionPlace::Defaults => config
            .get("defaults")
            .and_then(|defaults| defaults.get("modules"))
            .and_then(|modules| modules.get(&step.module))
            .and_then(|options| options.get(&step.key))
            .cloned(),
    }
}

// ---------------------------------------------------------------------------------------------
// Reading an archive (nothing is written)
// ---------------------------------------------------------------------------------------------

/// `settings.setup.inspect` for an archive the user chose: what it holds and what importing it
/// would do. Writes nothing.
pub fn inspect_archive_request(filename: &str, archive_base64: &str) -> (&'static str, Value) {
    (
        loof_ipc::setup::method::INSPECT,
        serde_json::json!({ "filename": filename, "archive_base64": archive_base64 }),
    )
}

/// `settings.setup.inspect` for a Setup of the library, the bundled ones included: the analysis
/// Try on starts from, and the card of the Setup draws with.
pub fn inspect_library_request(id: &str) -> (&'static str, Value) {
    (
        loof_ipc::setup::method::INSPECT,
        serde_json::json!({ "id": id }),
    )
}

/// The analysis in the answer to `settings.setup.inspect`.
pub fn analysis_of(response: &Value) -> Result<SetupAnalysis, String> {
    serde_json::from_value::<loof_ipc::setup::InspectResult>(response.clone())
        .map(|result| result.analysis)
        .map_err(|error| format!("The core's answer about this desktop could not be read: {error}"))
}

// ---------------------------------------------------------------------------------------------
// What a Try on wrote
// ---------------------------------------------------------------------------------------------

/// A value before and after Try on wrote it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Written<T> {
    pub before: T,
    pub after: T,
}

/// The pieces of the configuration a layout replaces: the Surfaces and the defaults.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LayoutPieces {
    pub surface: Option<Value>,
    pub defaults: Option<Value>,
}

impl LayoutPieces {
    pub fn of(config: &Value) -> Self {
        Self {
            surface: config.get("surface").cloned(),
            defaults: config.get("defaults").cloned(),
        }
    }

    pub fn put(&self, config: &mut Value) {
        let Some(root) = config.as_object_mut() else {
            return;
        };
        for (key, value) in [("surface", &self.surface), ("defaults", &self.defaults)] {
            match value {
                Some(value) => {
                    root.insert(key.to_owned(), value.clone());
                }
                None => {
                    root.remove(key);
                }
            }
        }
    }
}

/// The pieces of the Effects draft that follow the Surfaces: the assignments and the list of the
/// Surfaces they can target.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct EffectPieces {
    pub assignments: Vec<Value>,
    pub surfaces: Vec<Value>,
}

impl EffectPieces {
    pub fn of(content: &crate::drafts::EffectsContent) -> Self {
        Self {
            assignments: content.assignments.clone(),
            surfaces: content.surfaces.clone(),
        }
    }

    pub fn put(&self, content: &mut crate::drafts::EffectsContent) {
        content.assignments = self.assignments.clone();
        content.surfaces = self.surfaces.clone();
    }
}

/// What taking the layout wrote: the layout, and the Effects it had to follow (the Surfaces they target
/// came or went).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LayoutWrite {
    pub config: Written<LayoutPieces>,
    pub effects: Written<EffectPieces>,
    /// The styles of the instances the layout wrote: what each held before and after.
    pub looks: Vec<LookWrite>,
}

/// The style of one instance, written by a layout.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LookWrite {
    pub name: String,
    pub before: Values,
    pub after: Values,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct EffectWrite {
    pub effect: String,
    pub before: Option<Value>,
    pub after: Value,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct OptionWrite {
    pub step: OptionStep,
    pub before: Option<Value>,
    pub after: Value,
}

/// A Setup being tried on: the plan, and exactly what was written for it. `Go back` takes off
/// what is still as it was written; a piece the user changed since stays theirs.
#[derive(Clone, Debug, PartialEq)]
pub struct TryOn {
    pub(crate) plan: TryOnPlan,
    pub(crate) composition: Option<Written<Composition>>,
    pub(crate) effects: Vec<EffectWrite>,
    pub(crate) options: Vec<OptionWrite>,
    pub(crate) layout: Option<LayoutWrite>,
}

impl TryOn {
    pub(crate) fn new(plan: TryOnPlan) -> Self {
        Self {
            plan,
            composition: None,
            effects: Vec::new(),
            options: Vec::new(),
            layout: None,
        }
    }

    pub fn setup(&self) -> &SetupName {
        &self.plan.setup
    }

    pub fn plan(&self) -> &TryOnPlan {
        &self.plan
    }

    /// `Trying on Night Harbor by Mira`.
    pub fn headline(&self) -> String {
        self.plan.setup.headline()
    }

    /// The layout was taken too: it is a draft, and shows at the Keep.
    pub fn used_layout(&self) -> bool {
        self.layout.is_some()
    }

    /// The layout the Setup carries and the user has not taken (yet): the offer of the band.
    pub fn layout_offer(&self) -> Option<&LayoutOffer> {
        self.plan.layout.as_ref().filter(|_| self.layout.is_none())
    }

    /// How many pieces of the desktop were written.
    pub fn write_count(&self) -> usize {
        usize::from(self.composition.is_some())
            + self.effects.len()
            + self.options.len()
            + usize::from(self.layout.is_some())
    }
}

/// What `Go back` did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GoBack {
    /// Pieces put back as they were.
    pub restored: usize,
    /// Pieces the user changed after Try on wrote them: they stay as they are.
    pub kept: usize,
}

/// Why taking the layout did nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TryOnError {
    /// No Setup is being tried on.
    NotTrying,
    /// The Setup has no layout to take, or it is already taken.
    NoLayout,
}

impl std::fmt::Display for TryOnError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::NotTrying => "No desktop is being tried on.",
            Self::NoLayout => "There is no layout of this desktop left to use.",
        })
    }
}

impl std::error::Error for TryOnError {}
