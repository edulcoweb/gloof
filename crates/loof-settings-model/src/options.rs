//! Carve's `Options` face and its `Add` tool: what the configuration
//! shows for a [`Selection`], where a write goes, and what can be added next to it.
//!
//! Everything here is the pure model behind the face; the view only paints it. It reuses the
//! logic of the Objects pages ([`crate::objects`]) instead of copying it, and adds the three things
//! a face on a *selection* needs that a page on a *route* did not:
//!
//! - **The scope** ([`Scope`]). One row, two places it can be written: `Only this Dock` writes the
//!   instance, `All Docks` the type defaults; `Only this Battery` writes the occurrence, `Every
//!   Battery` the Module defaults. [`target_for`] maps a selection and a scope to the [`Target`], the
//!   place in the configuration document ([`write_field`] and [`fields_in`] work on it).
//! - **The plan** ([`OptionsPlan`]): the ordered sections of rows, the zone and position of a placed
//!   module, the scope choices, and for each row whether it applies live (◐) or restarts the shell
//!   (↻).
//! - **Add** ([`AddPlan`]): the Modules that the selected object accepts, where each lands, or the
//!   objects (Dock, Status bar) with the edges of each screen they can be put on. A module is never
//!   offered without an object.
//!
//! # Writing
//!
//! A write goes through [`write_field`], with `None` to remove the override. Choosing the value that
//! already applies without an override (the inherited value) removes the key instead of
//! materializing it: [`committed_value`] is that rule, and [`write_value`] applies it.
//!
//! # Live or restart
//!
//! A row is [`Cost::Live`] when the registry declares its parameter `live = true`, whatever
//! its [`Target`]; every other row costs a restart. Placing, moving and removing a Module is live
//! too (`composition`), while adding an *object* is not: [`AddObjects`] does not apply live.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::carve::{Object, Selection, all_modules_words};
use crate::catalog::ModuleLibrary;
use crate::config_schema::ConfigSchema;
use crate::cost::Cost;
use crate::nav::ObjectKind;
use crate::objects::{self, Field, Zone};
use crate::overview::{Edge, MonitorInfo, Rect};
use crate::registry::Registry;
use crate::state::SettingsModel;

// ---------------------------------------------------------------------------------------------
// Where a write goes
// ---------------------------------------------------------------------------------------------

/// What a row writes: a place in the configuration document.
///
/// The same four places as the Objects pages (`Target` of the GPUI crate, which keeps its own for
/// now and converts later).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    /// A property of an instance: `surface[name].<key>`.
    Instance(ObjectKind, String),
    /// A default value of the type: `defaults.<type>.<key>` ("Defaults").
    TypeDefaults(ObjectKind),
    /// The default of a Module type: `defaults.modules.<type>.<key>`.
    ModuleDefaults(String),
    /// The option of a Module type in every Dock, or every Bar:
    /// `defaults.<kind>.modules.<type>.<key>`.
    KindModuleDefaults {
        kind: ObjectKind,
        module_type: String,
    },
    /// An option of a Module occurrence in a zone of an instance.
    Occurrence {
        kind: ObjectKind,
        name: String,
        zone: Zone,
        index: usize,
    },
}

impl Target {
    /// The scope this place is: the instance and the occurrence are `Here`, the defaults are `All`.
    pub fn scope(&self) -> Scope {
        match self {
            Self::Instance(..) | Self::Occurrence { .. } => Scope::Here,
            Self::TypeDefaults(_) | Self::ModuleDefaults(_) | Self::KindModuleDefaults { .. } => {
                Scope::All
            }
        }
    }

    /// What the rows of this place inherit from, as their source chip names it (`↖ Defaults`):
    /// "Defaults" for an instance, "Module defaults" for an occurrence, nothing for a default value
    /// itself.
    pub fn source_label(&self) -> Option<&'static str> {
        match self {
            Self::Instance(kind, _) => Some(kind.defaults_label()),
            Self::Occurrence { .. } => Some("Module defaults"),
            Self::TypeDefaults(_) | Self::ModuleDefaults(_) => None,
            Self::KindModuleDefaults { .. } => Some("Module defaults"),
        }
    }
}

/// The rows of a place, read from `config` (the draft, or the reference to compare with it), in
/// registry order with their inheritance. An occurrence that does not exist has none.
pub fn fields_in(
    registry: &Registry,
    schema: &ConfigSchema,
    config: &Value,
    target: &Target,
) -> Vec<Field> {
    match target {
        Target::Instance(kind, name) => objects::instance_fields(registry, config, *kind, name),
        Target::TypeDefaults(kind) => objects::defaults_fields(registry, config, *kind),
        Target::ModuleDefaults(module_type) => {
            objects::module_fields(registry, schema, config, module_type, None, None)
        }
        Target::KindModuleDefaults { kind, module_type } => {
            objects::kind_module_fields(registry, schema, config, module_type, *kind)
        }
        Target::Occurrence {
            kind,
            name,
            zone,
            index,
        } => {
            let Some(occurrence) = objects::occurrence_at(config, *kind, name, *zone, *index)
            else {
                return Vec::new();
            };
            objects::module_fields(
                registry,
                schema,
                config,
                &occurrence.module_type,
                Some(&occurrence.options),
                Some(*kind),
            )
        }
    }
}

/// [`fields_in`] with the rows that do not apply now (their condition fails), each with its
/// reason ([`Field::inactive`]): what the `Options` face shows, greyed. Everything that
/// reads or writes a value keeps to [`fields_in`].
pub fn rows_in(
    registry: &Registry,
    schema: &ConfigSchema,
    config: &Value,
    target: &Target,
) -> Vec<Field> {
    match target {
        Target::Instance(kind, name) => objects::instance_rows(registry, config, *kind, name),
        Target::TypeDefaults(kind) => objects::defaults_rows(registry, config, *kind),
        Target::ModuleDefaults(module_type) => {
            objects::module_rows(registry, schema, config, module_type, None, None)
        }
        Target::KindModuleDefaults { kind, module_type } => {
            objects::kind_module_rows(registry, schema, config, module_type, *kind)
        }
        Target::Occurrence {
            kind,
            name,
            zone,
            index,
        } => {
            let Some(occurrence) = objects::occurrence_at(config, *kind, name, *zone, *index)
            else {
                return Vec::new();
            };
            objects::module_rows(
                registry,
                schema,
                config,
                &occurrence.module_type,
                Some(&occurrence.options),
                Some(*kind),
            )
        }
    }
}

/// One row of a place, if it has it.
pub fn field_in(
    registry: &Registry,
    schema: &ConfigSchema,
    config: &Value,
    target: &Target,
    key: &str,
) -> Option<Field> {
    fields_in(registry, schema, config, target)
        .into_iter()
        .find(|field| field.key == key)
}

/// The **saved** override of a row (what `↶ Undo unsaved change` restores): its value in the
/// reference configuration. An occurrence that does not yet exist at this place in `baseline`
/// (added, moved, of another type) has nothing saved.
pub fn saved_explicit(
    registry: &Registry,
    schema: &ConfigSchema,
    baseline: &Value,
    draft: &Value,
    target: &Target,
    key: &str,
) -> Option<Value> {
    if let Target::Occurrence {
        kind,
        name,
        zone,
        index,
    } = target
    {
        let same_module = objects::occurrence_at(draft, *kind, name, *zone, *index)
            .zip(objects::occurrence_at(baseline, *kind, name, *zone, *index))
            .is_some_and(|(now, saved)| now.module_type == saved.module_type);
        if !same_module {
            return None;
        }
    }
    field_in(registry, schema, baseline, target, key).and_then(|field| field.explicit)
}

/// Writes (`Some`) or removes (`None`, the place inherits again) a row in `config`, `baseline`
/// being the reference configuration: a value brought back to the reference leaves the draft clean
/// (emptied `defaults` tables go). Returns `false` when the instance or the occurrence does not
/// exist; a default value is always written.
pub fn write_field(
    config: &mut Value,
    baseline: &Value,
    target: &Target,
    key: &str,
    value: Option<Value>,
) -> bool {
    match target {
        Target::Instance(kind, name) => {
            objects::set_instance_field(config, baseline, *kind, name, key, value)
        }
        Target::TypeDefaults(kind) => {
            objects::set_default_field(config, baseline, *kind, key, value);
            true
        }
        Target::ModuleDefaults(module_type) => {
            objects::set_module_default(config, baseline, module_type, key, value);
            true
        }
        Target::KindModuleDefaults { kind, module_type } => {
            objects::set_kind_module_default(config, baseline, *kind, module_type, key, value);
            true
        }
        Target::Occurrence {
            kind,
            name,
            zone,
            index,
        } => objects::set_occurrence_option(config, *kind, name, *zone, *index, key, value),
    }
}

/// Writes (`Some`) or removes (`None`) a **row** of a place, as the user chose it on screen: what
/// [`write_field`] does, and for the rows that present more than one stored key, those keys
/// together:
///
/// - A Dock's `Visibility` ([`objects::VISIBILITY`]) writes `on_top` and `auto_hide` (`Auto-hide`
///   writes `auto_hide` alone: it does not read `on_top`, which keeps the position the Dock goes
///   back to). Each switch is written only when it differs from what the place inherits, so an
///   instance that picks its type's position inherits again; `None` (`Reset`) removes both; a
///   position brought back to the saved one restores both keys as they were saved.
/// - A Status bar's thickness carries its reserved space along while the reserve follows it
///   ([`objects::reserve_follows_thickness`]): the two values stay independent in the
///   configuration, the gesture keeps them equal. Brought back to its saved value, the
///   thickness brings the reserve back to its saved value too.
pub fn write_row(
    registry: &Registry,
    schema: &ConfigSchema,
    config: &mut Value,
    baseline: &Value,
    target: &Target,
    key: &str,
    value: Option<Value>,
) -> bool {
    match (target, key) {
        (
            Target::Instance(ObjectKind::Dock, _) | Target::TypeDefaults(ObjectKind::Dock),
            objects::VISIBILITY,
        ) => write_visibility(registry, schema, config, baseline, target, value),
        (
            Target::Instance(ObjectKind::StatusBar, _)
            | Target::TypeDefaults(ObjectKind::StatusBar),
            "thickness",
        ) => write_bar_thickness(registry, schema, config, baseline, target, value),
        (
            Target::Instance(ObjectKind::StatusBar, _)
            | Target::TypeDefaults(ObjectKind::StatusBar),
            "reserved",
        ) => write_bar_reserve(registry, schema, config, baseline, target, value),
        _ => write_field(config, baseline, target, key, value),
    }
}

/// The effective value of a row of a place.
fn effective_at(
    registry: &Registry,
    schema: &ConfigSchema,
    config: &Value,
    target: &Target,
    key: &str,
) -> Option<Value> {
    field_in(registry, schema, config, target, key).and_then(|field| field.effective().cloned())
}

fn same(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => objects::loosely_equal(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// A Status bar's reserve set apart from its thickness: the bar keeps the thickness it shows. A bar
/// with no thickness written fills its band, so the thickness it had is written first;
/// brought back to its saved value, the reserve takes the thickness back to its saved state when
/// that shows the same.
fn write_bar_reserve(
    registry: &Registry,
    schema: &ConfigSchema,
    config: &mut Value,
    baseline: &Value,
    target: &Target,
    value: Option<Value>,
) -> bool {
    let shown = effective_at(registry, schema, config, target, "thickness");
    if !write_field(config, baseline, target, "reserved", value.clone()) {
        return false;
    }
    let saved = written_at(baseline, target, "thickness");
    if same(
        value.as_ref(),
        written_at(baseline, target, "reserved").as_ref(),
    ) && !same(
        written_at(config, target, "thickness").as_ref(),
        saved.as_ref(),
    ) {
        let mut trial = config.clone();
        write_field(&mut trial, baseline, target, "thickness", saved);
        if same(
            effective_at(registry, schema, &trial, target, "thickness").as_ref(),
            shown.as_ref(),
        ) {
            *config = trial;
        }
    }
    let now = effective_at(registry, schema, config, target, "thickness");
    if let Some(shown) = shown
        && !same(now.as_ref(), Some(&shown))
        && let Some(thickness) = field_in(registry, schema, config, target, "thickness")
    {
        write_field(
            config,
            baseline,
            target,
            "thickness",
            committed_value(&thickness, shown),
        );
    }
    true
}

/// The value `key` holds at a place of `config`, written there.
fn written_at(config: &Value, target: &Target, key: &str) -> Option<Value> {
    match target {
        Target::Instance(kind, name) => objects::find_instance(config, *kind, name)?
            .get(key)
            .cloned(),
        Target::TypeDefaults(kind) => config
            .get("defaults")?
            .get(kind.type_key())?
            .get(key)
            .cloned(),
        _ => None,
    }
}

fn write_visibility(
    registry: &Registry,
    schema: &ConfigSchema,
    config: &mut Value,
    baseline: &Value,
    target: &Target,
    value: Option<Value>,
) -> bool {
    let keys = [objects::ON_TOP, objects::AUTO_HIDE];
    let Some(value) = value else {
        return keys
            .into_iter()
            .all(|key| write_field(config, baseline, target, key, None));
    };
    let Some(switches) = value.as_str().and_then(objects::switches_of) else {
        return false;
    };
    let saved = field_in(registry, schema, baseline, target, objects::VISIBILITY)
        .and_then(|field| field.explicit);
    if saved.as_ref() == Some(&value) {
        return keys.into_iter().all(|key| {
            let saved = written_at(baseline, target, key);
            write_field(config, baseline, target, key, saved)
        });
    }
    let instance = match target {
        Target::Instance(_, name) => Some(name.as_str()),
        _ => None,
    };
    let Some(parts) = objects::dock_switches(registry, config, instance) else {
        return false;
    };
    let wanted = [switches.0, Some(switches.1)];
    keys.into_iter()
        .zip(parts)
        .zip(wanted)
        .all(|((key, (_, inherited)), on)| {
            // `Auto-hide` leaves `on_top` as it is.
            let Some(on) = on else {
                return true;
            };
            let inherited = objects::switch_or(inherited.as_ref(), objects::switch_default(key));
            let write = (on != inherited).then_some(Value::Bool(on));
            write_field(config, baseline, target, key, write)
        })
}

fn write_bar_thickness(
    registry: &Registry,
    schema: &ConfigSchema,
    config: &mut Value,
    baseline: &Value,
    target: &Target,
    value: Option<Value>,
) -> bool {
    let follows = objects::reserve_follows_thickness(&fields_in(registry, schema, config, target));
    if !write_field(config, baseline, target, "thickness", value.clone()) {
        return false;
    }
    if !follows {
        return true;
    }
    let saved = written_at(baseline, target, "thickness");
    let back_to_saved = match (&value, &saved) {
        (Some(value), Some(saved)) => objects::loosely_equal(value, saved),
        (None, None) => true,
        _ => false,
    };
    let reserve = if back_to_saved {
        written_at(baseline, target, "reserved")
    } else {
        let after = fields_in(registry, schema, config, target);
        let thickness = after
            .iter()
            .find(|field| field.key == "thickness")
            .and_then(Field::effective)
            .cloned();
        match (
            thickness,
            after.iter().find(|field| field.key == "reserved"),
        ) {
            (Some(thickness), Some(reserved)) => committed_value(reserved, thickness),
            _ => return true,
        }
    };
    write_field(config, baseline, target, "reserved", reserve)
}

/// What choosing `value` on a row writes: nothing (`None`: the key is removed) when it equals the
/// value that already applies without an override, otherwise the value itself.
pub fn committed_value(field: &Field, value: Value) -> Option<Value> {
    match &field.inherited {
        Some(inherited) if objects::loosely_equal(inherited, &value) => None,
        _ => Some(value),
    }
}

/// [`write_field`] of a value chosen on a row, under the rule of [`committed_value`].
pub fn write_value(
    config: &mut Value,
    baseline: &Value,
    target: &Target,
    field: &Field,
    value: Value,
) -> bool {
    write_field(
        config,
        baseline,
        target,
        &field.key,
        committed_value(field, value),
    )
}

// ---------------------------------------------------------------------------------------------
// The Launcher, turned on by its shortcut
// ---------------------------------------------------------------------------------------------

/// The shortcut the Launcher is offered when it is turned on without one. The core is asked first
/// (`settings.launcher.check_shortcut`): a combination it refuses never reaches the draft.
pub const LAUNCHER_SHORTCUT: &str = "Ctrl+Alt+Space";

/// The shortcut to put in when the Launcher is turned on, its shortcut being `current`: the
/// product's when none is set, nothing when the user already chose one (turning the Launcher off
/// then on keeps it).
pub fn launcher_shortcut_to_offer(current: &str) -> Option<&'static str> {
    current.trim().is_empty().then_some(LAUNCHER_SHORTCUT)
}

/// What the Launcher's page says once it has a shortcut.
pub fn launcher_press_sentence(shortcut: &str) -> String {
    format!("Press {} to open it", shortcut.trim())
}

/// The Launcher is off in `config` (the draft): `launcher.enabled` is not `true`, as the product
/// default says. Its entry then reads `Off` next to its name.
pub fn launcher_is_off(config: &Value) -> bool {
    !matches!(
        config
            .get("launcher")
            .and_then(|launcher| launcher.get("enabled")),
        Some(Value::Bool(true))
    )
}

// ---------------------------------------------------------------------------------------------
// Scope
// ---------------------------------------------------------------------------------------------

/// Where a change of the page applies: to the selected thing alone, or to all of its kind. The
/// same for the configuration and the Theme.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// `This dock only`, `This Battery only`: the instance, the occurrence; on the Theme side, the
    /// object's own layer.
    Here,
    /// `All docks`, `All Battery modules`: the type defaults, the Module defaults; the Theme.
    #[default]
    All,
}

impl Scope {
    pub const ALL: [Scope; 2] = [Scope::Here, Scope::All];

    /// The scope a page opens on when nothing asks otherwise: all the objects of the kind, the
    /// parent first, whatever the object.
    pub fn default_for(_object: &Object) -> Scope {
        Scope::All
    }

    /// All the objects of the kind: what a selection serializes without saying so.
    pub fn is_all(&self) -> bool {
        *self == Scope::All
    }
}

/// The scopes `object` offers, with their label, all of them first: `All docks` ·
/// `This dock only`, `All bars` · `This bar only`; a placed module has the scope of its object. A
/// type or a module type has no `Here` (a module type says `All Battery modules`, as
/// the catalog names it); the root and the Launcher have no scope at all (the Launcher's options
/// exist once).
pub fn scope_choices(schema: &ConfigSchema, object: &Object) -> Vec<(Scope, String)> {
    let module_label = |module_type: &str| {
        schema
            .module_definition(module_type)
            .map_or_else(|| module_type.to_owned(), |module| module.label.clone())
    };
    match object {
        // The popups have no `Options`, and the list of the modules and « Shared by all modules »
        // have no option of their own (the defaults are the module types').
        Object::Root
        | Object::Launcher
        | Object::Popups
        | Object::Modules
        | Object::Composition
        | Object::AllModules
        | Object::Effect { .. }
        | Object::Effects => Vec::new(),
        Object::Type { kind } => vec![(Scope::All, kind.all_words())],
        Object::Instance { kind, .. } => vec![
            (Scope::All, kind.all_words()),
            (Scope::Here, kind.this_only()),
        ],
        // A placed module takes the scope of its object: its place in the ladder is the
        // object's, not its fellows'.
        Object::Module { kind, .. } => vec![
            (Scope::All, kind.all_words()),
            (Scope::Here, kind.this_only()),
        ],
        Object::ModuleType { module_type } => {
            vec![(Scope::All, all_modules_words(&module_label(module_type)))]
        }
    }
}

/// The place the face writes for `selection` under `scope`; `None` when the object has no such
/// scope (a type has no `Here`) or no options of this kind (the root; the Launcher, whose options
/// are not Objects rows). The face and the Theme part of the selection do not matter.
pub fn target_for(selection: &Selection, scope: Scope) -> Option<Target> {
    match (selection.object(), scope) {
        (Object::Instance { kind, name }, Scope::Here) => {
            Some(Target::Instance(*kind, name.clone()))
        }
        (Object::Instance { kind, .. } | Object::Type { kind }, Scope::All) => {
            Some(Target::TypeDefaults(*kind))
        }
        (
            Object::Module {
                kind,
                instance,
                zone,
                index,
                ..
            },
            Scope::Here,
        ) => Some(Target::Occurrence {
            kind: *kind,
            name: instance.clone(),
            zone: *zone,
            index: *index,
        }),
        (
            Object::Module {
                kind, module_type, ..
            },
            Scope::All,
        ) => Some(Target::KindModuleDefaults {
            kind: *kind,
            module_type: module_type.clone(),
        }),
        (Object::ModuleType { module_type }, Scope::All) => {
            Some(Target::ModuleDefaults(module_type.clone()))
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------------
// The plan of the Options face
// ---------------------------------------------------------------------------------------------

/// A row of the face, with what it costs.
#[derive(Clone, Debug, PartialEq)]
pub struct PlanField {
    pub field: Field,
    /// `Live` (◐) when the running shell applies the change without a restart, `Restart` (↻)
    /// otherwise.
    pub cost: Cost,
}

/// A titled group of rows. A module's options keep the registry's groups ([`objects::option_sections`]);
/// the rows without a group come first under [`objects::UNGROUPED_OPTIONS`], which is also the only
/// section of an instance's properties (the view may leave its title out).
#[derive(Clone, Debug, PartialEq)]
pub struct OptionsSection {
    pub title: String,
    pub fields: Vec<PlanField>,
}

/// Where a placed module sits: its zone and its position in it. Moving it is `Zone [Start|Center|End]`
/// and `Position ◂ ▸` until the drag does it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    pub zone: Zone,
    pub index: usize,
    /// The number of modules in the zone.
    pub count: usize,
}

impl Placement {
    pub fn can_move_earlier(&self) -> bool {
        self.index > 0
    }

    pub fn can_move_later(&self) -> bool {
        self.index + 1 < self.count
    }

    /// The zones to choose from, the current one first selected by the view.
    pub fn zones(&self) -> [Zone; 3] {
        Zone::ALL
    }
}

/// What the `Options` face shows for a selection.
#[derive(Clone, Debug, PartialEq)]
pub struct OptionsPlan {
    pub object: Object,
    /// The scope shown: the one asked for when the object has it, else [`Scope::default_for`].
    pub scope: Scope,
    /// The scope tool: empty when the object has no scope (root, Launcher).
    pub scopes: Vec<(Scope, String)>,
    /// The place the rows write; `None` for the root and the Launcher.
    pub target: Option<Target>,
    /// The rows, in sections, in the order of the Objects pages.
    pub sections: Vec<OptionsSection>,
    /// Zone and position, for a placed module that exists.
    pub placement: Option<Placement>,
    /// The Launcher: its rows are not Objects rows (the view lists them); every one is live.
    pub launcher: bool,
}

impl OptionsPlan {
    /// All the rows, in display order.
    pub fn fields(&self) -> impl Iterator<Item = &PlanField> {
        self.sections.iter().flat_map(|section| &section.fields)
    }

    /// Some row changes with a restart of the shell.
    pub fn restarts(&self) -> bool {
        self.fields().any(|row| row.cost == Cost::Restart)
    }

    /// The row with this storage key.
    pub fn field(&self, key: &str) -> Option<&PlanField> {
        self.fields().find(|row| row.field.key == key)
    }
}

/// The plan of the `Options` face for `selection` under `scope`. `bar_minimum` is the smallest
/// Status bar thickness the active Theme allows ([`objects::bar_minimum_height`]), to warn on the
/// thickness row of a Status bar; `None` skips the warning.
pub fn options_plan(
    registry: &Registry,
    schema: &ConfigSchema,
    config: &Value,
    selection: &Selection,
    scope: Scope,
    bar_minimum: Option<f32>,
) -> OptionsPlan {
    let object = selection.object().clone();
    let scopes = scope_choices(schema, &object);
    let scope = if scopes.iter().any(|(offered, _)| *offered == scope) {
        scope
    } else {
        Scope::default_for(&object)
    };
    let target = target_for(selection, scope);
    let placement = placement_of(config, &object);
    // A module whose place holds another type (or nothing) shows no rows: the selection is stale.
    let stale =
        matches!(object, Object::Module { .. }) && scope == Scope::Here && placement.is_none();
    let mut fields = match &target {
        // A row that does not apply now stays in the page, greyed, with its reason.
        Some(target) if !stale => rows_in(registry, schema, config, target),
        _ => Vec::new(),
    };
    if let (Some(minimum), Some(kind)) = (bar_minimum, object.kind())
        && kind == ObjectKind::StatusBar
        && matches!(target, Some(Target::Instance(..) | Target::TypeDefaults(_)))
    {
        objects::warn_below_theme_minimum(&mut fields, minimum);
    }
    let sections = objects::option_sections(&fields)
        .into_iter()
        .map(|(title, rows)| OptionsSection {
            title: title.to_owned(),
            fields: rows
                .into_iter()
                .map(|field| PlanField {
                    cost: if field.live {
                        Cost::Live
                    } else {
                        Cost::Restart
                    },
                    field: field.clone(),
                })
                .collect(),
        })
        .collect();
    OptionsPlan {
        placement,
        launcher: object == Object::Launcher,
        object,
        scope,
        scopes,
        target,
        sections,
    }
}

/// Where the module `object` sits in `config`, when it is a placed module that exists there.
pub fn placement_of(config: &Value, object: &Object) -> Option<Placement> {
    let Object::Module {
        kind,
        instance,
        zone,
        index,
        module_type,
    } = object
    else {
        return None;
    };
    let occurrence = objects::occurrence_at(config, *kind, instance, *zone, *index)?;
    (occurrence.module_type == *module_type).then(|| Placement {
        zone: *zone,
        index: *index,
        count: objects::occurrences(config, *kind, instance, *zone).len(),
    })
}

impl SettingsModel {
    /// The rows of a place in the configuration draft.
    pub fn option_fields(&self, target: &Target) -> Vec<Field> {
        fields_in(
            self.registry(),
            self.config_schema(),
            self.config().draft(),
            target,
        )
    }

    /// The **saved** override of a row (`↶ Undo unsaved change`).
    pub fn saved_option(&self, target: &Target, key: &str) -> Option<Value> {
        saved_explicit(
            self.registry(),
            self.config_schema(),
            self.config().baseline(),
            self.config().draft(),
            target,
            key,
        )
    }

    /// Writes (`Some`) or removes (`None`) a row in the configuration draft.
    pub fn write_option(&mut self, target: &Target, key: &str, value: Option<Value>) {
        let mut draft = self.config().draft().clone();
        write_row(
            self.registry(),
            self.config_schema(),
            &mut draft,
            self.config().baseline(),
            target,
            key,
            value,
        );
        self.config_mut().edit(|config| *config = draft);
    }

    /// Whether the defaults of the type of `object` have a row to show. A module with no option has
    /// none, and `Defaults for every Separator ›` would lead to an empty page.
    pub fn options_have_defaults(&self, object: &Object) -> bool {
        object.all_of().is_some_and(|all| {
            self.options_plan(&Selection::new(all), Scope::All)
                .fields()
                .next()
                .is_some()
        })
    }

    /// The plan of the `Options` face for a selection, under the scope the tool is on.
    pub fn options_plan(&self, selection: &Selection, scope: Scope) -> OptionsPlan {
        let bar_minimum = (selection.object().kind() == Some(ObjectKind::StatusBar))
            .then(|| objects::bar_minimum_height(self.registry(), &self.active_theme_values()));
        options_plan(
            self.registry(),
            self.config_schema(),
            self.config().draft(),
            selection,
            scope,
            bar_minimum,
        )
    }

    /// The `Options` face of the selection shows options that apply without a restart: the
    /// Module defaults and the occurrence of a type that has some, the Launcher, or an instance,
    /// whose Modules come and go without one and may hold live options. The ↻ of the face
    /// then gains a ◐. Successor of `page_holds_live_options`.
    pub fn selection_holds_live_options(&self, selection: &Selection) -> bool {
        let live = self.config_schema().live_options();
        let is_live = |kind: &str| live.modules.iter().any(|(module, _)| module == kind);
        let (kind, name) = match selection.object() {
            Object::Launcher => return true,
            Object::Module { module_type, .. } | Object::ModuleType { module_type } => {
                return is_live(module_type);
            }
            Object::Instance { kind, name } => (*kind, name),
            Object::Root
            | Object::Type { .. }
            | Object::Popups
            | Object::Modules
            | Object::Composition
            | Object::AllModules
            | Object::Effect { .. }
            | Object::Effects => {
                return false;
            }
        };
        let Some(surface) = objects::find_instance(self.config().draft(), kind, name) else {
            return false;
        };
        live.composition
            || Zone::ALL
                .iter()
                .filter_map(|zone| surface.get(zone.key())?.as_array())
                .flatten()
                .filter_map(|module| module.as_str().or_else(|| module.get("type")?.as_str()))
                .any(is_live)
    }
}

// ---------------------------------------------------------------------------------------------
// Add
// ---------------------------------------------------------------------------------------------

/// The zone a new Module of `module_type` lands in on a `kind`, when nothing selected says
/// otherwise: the center. (A single place for a later rule per Module, such as a menu at the start.)
pub fn default_zone(kind: ObjectKind, module_type: &str) -> Zone {
    let _ = (kind, module_type);
    Zone::Center
}

/// A Module that `Add` offers.
#[derive(Clone, Debug, PartialEq)]
pub struct AddableModule {
    pub module_type: String,
    /// The Module's name, as the catalog gives it.
    pub label: String,
    /// The catalog's description, in full (the view keeps its first sentence).
    pub description: Option<String>,
    /// The zone it lands in when the view does not choose another: the zone of the selected
    /// module, else [`default_zone`].
    pub zone: Zone,
}

/// `Add` on an object (or a module in it): the Modules that object accepts.
#[derive(Clone, Debug, PartialEq)]
pub struct AddModules {
    pub kind: ObjectKind,
    pub instance: String,
    /// `Add to Dock main`.
    pub title: String,
    /// Installed Modules and those already placed once-only are left out ([`objects::addable_modules`]).
    pub entries: Vec<AddableModule>,
    /// The selected module: a new one is inserted right after it, in its zone.
    pub after: Option<(Zone, usize)>,
}

impl AddModules {
    /// The entry for a Module type.
    pub fn entry(&self, module_type: &str) -> Option<&AddableModule> {
        self.entries
            .iter()
            .find(|entry| entry.module_type == module_type)
    }

    /// Adds `module_type` in `config` and returns the module to select, on its zone row. `zone`
    /// overrides the entry's (the zone last used): the Module goes right after the selected one when
    /// it is in that zone, otherwise at the end of the zone. `None` when the Module is not offered
    /// (installed, or placed once already) or the instance is gone.
    pub fn add(&self, config: &mut Value, module_type: &str, zone: Option<Zone>) -> Option<Object> {
        let entry = self.entry(module_type)?;
        let zone = zone.unwrap_or(entry.zone);
        let index = match self.after {
            Some((after_zone, after)) if after_zone == zone => objects::insert_module(
                config,
                self.kind,
                &self.instance,
                zone,
                after + 1,
                module_type,
            )?,
            _ => objects::add_module(config, self.kind, &self.instance, zone, module_type)?,
        };
        Some(Object::module(
            self.kind,
            self.instance.clone(),
            zone,
            index,
            module_type,
        ))
    }

    /// Adds `module_type` in `config` at position `index` of `zone` (past the end: at the end), the
    /// Modules after it shift along: a Place on a zone, where `add` follows the selection. Returns
    /// the module to select. `None` when the Module is not offered or the instance is gone.
    pub fn add_at(
        &self,
        config: &mut Value,
        module_type: &str,
        zone: Zone,
        index: usize,
    ) -> Option<Object> {
        self.entry(module_type)?;
        let index =
            objects::insert_module(config, self.kind, &self.instance, zone, index, module_type)?;
        Some(Object::module(
            self.kind,
            self.instance.clone(),
            zone,
            index,
            module_type,
        ))
    }
}

/// An edge of a screen an object can be put on.
#[derive(Clone, Debug, PartialEq)]
pub struct EdgeChoice {
    pub edge: Edge,
    /// Where the new object would sit, as fractions of the desktop box ([`crate::overview::DropZone`]).
    pub rect: Rect,
    /// The objects already on this edge of this screen; the new one stacks after them.
    pub stacked: usize,
}

impl EdgeChoice {
    /// Nothing is on this edge yet.
    pub fn is_free(&self) -> bool {
        self.stacked == 0
    }
}

/// A screen and the edges an object can be put on.
#[derive(Clone, Debug, PartialEq)]
pub struct ScreenEdges {
    /// 1 for the primary screen, then in core order.
    pub number: usize,
    pub label: String,
    pub primary: bool,
    /// The `monitor` value the new instance gets: `primary`, or the core's target.
    pub target: String,
    pub edges: Vec<EdgeChoice>,
}

/// An object type `Add` offers and where it can go.
#[derive(Clone, Debug, PartialEq)]
pub struct ObjectChoice {
    pub kind: ObjectKind,
    /// `Dock`, `Status bar`.
    pub label: &'static str,
    pub screens: Vec<ScreenEdges>,
}

/// `Add` with no object selected (or a type, the Launcher): only objects. A new object is part of the
/// draft and shows nothing before Save: it appears then, the host relaunched with it, the shell not
/// restarted.
#[derive(Clone, Debug, PartialEq)]
pub struct AddObjects {
    pub choices: Vec<ObjectChoice>,
}

impl AddObjects {
    pub fn choice(&self, kind: ObjectKind) -> Option<&ObjectChoice> {
        self.choices.iter().find(|choice| choice.kind == kind)
    }

    /// A new object needs no restart: the Save relaunches the host alone with it.
    pub fn cost(&self) -> Cost {
        Cost::Live
    }

    /// Puts a new object of `kind` on `edge` of the screen `monitor` (an `ScreenEdges::target`) and
    /// returns the object to select: the instance, with the name it got. `None` if the type, the
    /// screen or the edge is not offered.
    pub fn add(
        &self,
        config: &mut Value,
        kind: ObjectKind,
        monitor: &str,
        edge: Edge,
    ) -> Option<Object> {
        let offered =
            self.choice(kind)?.screens.iter().any(|screen| {
                screen.target == monitor && screen.edges.iter().any(|e| e.edge == edge)
            });
        if !offered {
            return None;
        }
        let name = objects::add_instance_at(config, kind, monitor, Some(edge.key()));
        Some(Object::instance(kind, name))
    }
}

/// An edge of a screen, as the footprint the new object of a type would take there: what the layer of
/// the desktop shows while the `Add` sheet waits for a click on an edge.
#[derive(Clone, Debug, PartialEq)]
pub struct EdgePlace {
    pub kind: ObjectKind,
    /// The `monitor` value the new instance gets: [`ScreenEdges::target`].
    pub monitor: String,
    pub edge: Edge,
    /// How far the object reaches from the edge, in logical pixels: the thickness it gets from the
    /// defaults, not the one of the map's sketch.
    pub thickness: f32,
    /// Along a side, what the Status bars and Docks that reserve the top and the bottom of that
    /// screen leave at either end, in logical pixels. Nothing on the top or the bottom.
    pub insets: (f32, f32),
    /// `Top`, or `Screen 2 · Top` where there are several screens.
    pub label: String,
    /// The objects of the same type that stand on this edge in the draft: the edge is refused then
    /// (the shell cannot stack a new object after them). One the draft removed frees its edge at
    /// once. An object of the other type does not take it: a Dock stands above the Bar of its edge.
    pub taken_by: Vec<String>,
}

impl EdgePlace {
    /// Nothing stands on this edge.
    pub fn is_free(&self) -> bool {
        self.taken_by.is_empty()
    }

    /// What this edge is to the object `carried` that is dragged or placed onto it from Home.
    pub fn aim_for(&self, carried: &str) -> EdgeAim {
        if self.taken_by.iter().any(|name| name == carried) {
            EdgeAim::Own
        } else if self.is_free() {
            EdgeAim::Free
        } else {
            EdgeAim::Taken
        }
    }
}

/// An edge aimed at by an object carried on Home's map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeAim {
    /// Nothing stands there: let go, the object goes there.
    Free,
    /// The object already stands there: not a refusal, but letting go changes nothing.
    Own,
    /// Another object stands there: refused, as in Place (the shell stacks no object after it).
    Taken,
}

/// What a product object is when the defaults say nothing readable: a Status bar's band and a Dock's
/// height, in logical pixels.
const BAR_THICKNESS: f32 = 40.;
const DOCK_THICKNESS: f32 = 110.;

/// What the bands the Status bars and Docks reserve leave at the two ends of a side of the screen
/// `monitor` (the top, then the bottom), in logical pixels: nothing on the top or the bottom. Read on
/// the draft: Save takes the removed objects away before it puts the new ones.
fn reserved_around(sitting: &[Sitting], monitor: usize, edge: Edge) -> (f32, f32) {
    if !edge.is_vertical() {
        return (0., 0.);
    }
    let reserved = |on: Edge| -> f32 {
        sitting
            .iter()
            .filter(|object| object.monitor == monitor && object.edge == on)
            .fold(0., |total, object| total + object.reserved)
    };
    (reserved(Edge::Top), reserved(Edge::Bottom))
}

/// `Top`, or `Screen 2 · Top` where there are several screens.
fn place_label(many: bool, number: usize, edge: Edge) -> String {
    if many {
        format!("Screen {number} \u{b7} {}", edge_name(edge))
    } else {
        edge_name(edge).to_owned()
    }
}

/// An object of a configuration, where it sits: the screen of the map, its edge and the band it
/// reserves at the top or the bottom of that screen (0 when it reserves none).
struct Sitting {
    kind: ObjectKind,
    name: String,
    monitor: usize,
    edge: Edge,
    reserved: f32,
    /// The thickness the object has, when it says one.
    thickness: Option<f32>,
}

/// What `Add` offers for a selection.
#[derive(Clone, Debug, PartialEq)]
pub enum AddPlan {
    /// An instance, or a module in one: the Modules it accepts.
    Modules(AddModules),
    /// Nothing selected, a type (its kind alone), the Launcher or a module type: the objects.
    Objects(AddObjects),
}

/// The Modules `Add` offers on the instance `name` of `kind`, inserted after `after`.
pub fn add_modules_plan(
    schema: &ConfigSchema,
    installed: &ModuleLibrary,
    config: &Value,
    kind: ObjectKind,
    name: &str,
    after: Option<(Zone, usize)>,
) -> AddModules {
    let entries = objects::addable_modules(schema, installed, config, kind, name)
        .into_iter()
        .map(|module| AddableModule {
            zone: after.map_or_else(|| default_zone(kind, &module.type_name), |(zone, _)| zone),
            module_type: module.type_name.clone(),
            label: module.label.clone(),
            description: module.description.clone(),
        })
        .collect();
    AddModules {
        kind,
        instance: name.to_owned(),
        title: format!("Add to {}", kind.title(name)),
        entries,
        after,
    }
}

/// `Top`, `Bottom`, `Left`, `Right`.
fn edge_name(edge: Edge) -> &'static str {
    match edge {
        Edge::Top => "Top",
        Edge::Bottom => "Bottom",
        Edge::Left => "Left",
        Edge::Right => "Right",
    }
}

impl SettingsModel {
    /// What `Add` offers for a selection. `monitors` are the core's screens (`monitors` of the
    /// snapshot), for the edges of a new object.
    pub fn add_plan(&self, selection: &Selection, monitors: &[MonitorInfo]) -> AddPlan {
        let config = self.config().draft();
        let on_instance = |kind: ObjectKind, name: &str, after| {
            objects::find_instance(config, kind, name).map(|_| {
                AddPlan::Modules(add_modules_plan(
                    self.config_schema(),
                    self.modules(),
                    config,
                    kind,
                    name,
                    after,
                ))
            })
        };
        let planned = match selection.object() {
            Object::Instance { kind, name } => on_instance(*kind, name, None),
            Object::Module {
                kind,
                instance,
                zone,
                index,
                ..
            } => on_instance(*kind, instance, Some((*zone, *index))),
            _ => None,
        };
        planned.unwrap_or_else(|| {
            let only = match selection.object() {
                Object::Type { kind } => Some(*kind),
                _ => None,
            };
            AddPlan::Objects(self.add_objects_plan(only, monitors))
        })
    }

    /// The edges of the desktop for a new object of `kind`: each edge its type takes, on each screen,
    /// with the objects that stand there **in the draft**, what the editor shows. An object the draft
    /// added takes its edge already; one it removed frees it at once, though it is on the desktop
    /// until Save, which takes it away before it puts the new one. A taken edge is red on the
    /// desktop, a refusal that names its occupant.
    pub fn edge_places(&self, kind: ObjectKind, monitors: &[MonitorInfo]) -> Vec<EdgePlace> {
        let screens = crate::overview::map_screens(monitors);
        let map = self.screen_map(monitors);
        let sitting = self.sitting_in(self.config().draft(), &screens);
        let thickness = self.new_object_thickness(kind);
        let many = map.monitors.len() > 1;
        let mut places = Vec::new();
        for (index, monitor) in map.monitors.iter().enumerate() {
            for &edge in crate::overview::placeable_edges(kind) {
                let mut taken_by: Vec<String> = Vec::new();
                // An object of the other type shares the edge: a Dock stands above the Bar of
                // its edge. Only one of the same type takes it.
                for object in sitting.iter().filter(|object| {
                    object.kind == kind && object.monitor == index && object.edge == edge
                }) {
                    if !taken_by.contains(&object.name) {
                        taken_by.push(object.name.clone());
                    }
                }
                places.push(EdgePlace {
                    kind,
                    monitor: monitor.target.clone(),
                    edge,
                    thickness,
                    insets: reserved_around(&sitting, index, edge),
                    label: place_label(many, monitor.number, edge),
                    taken_by,
                });
            }
        }
        places
    }

    /// The footprints of the new objects of the draft, of both types: those the saved configuration
    /// does not hold. Save makes them real, Discard takes them away; until then the desktop shows
    /// where they will be.
    pub fn draft_places(&self, monitors: &[MonitorInfo]) -> Vec<EdgePlace> {
        let screens = crate::overview::map_screens(monitors);
        let map = self.screen_map(monitors);
        let sitting = [self.config().draft(), self.config().baseline()]
            .map(|config| self.sitting_in(config, &screens));
        let many = map.monitors.len() > 1;
        sitting[0]
            .iter()
            .filter(|object| {
                !sitting[1]
                    .iter()
                    .any(|saved| saved.kind == object.kind && saved.name == object.name)
            })
            .filter_map(|object| {
                let monitor = map.monitors.get(object.monitor)?;
                Some(EdgePlace {
                    kind: object.kind,
                    monitor: monitor.target.clone(),
                    edge: object.edge,
                    thickness: object
                        .thickness
                        .unwrap_or_else(|| self.new_object_thickness(object.kind)),
                    insets: reserved_around(&sitting[0], object.monitor, object.edge),
                    label: place_label(many, monitor.number, object.edge),
                    taken_by: vec![object.name.clone()],
                })
            })
            .collect()
    }

    /// Where each object of `config` sits among `screens` (the screens of the map).
    fn sitting_in(&self, config: &Value, screens: &[MonitorInfo]) -> Vec<Sitting> {
        let mut sitting = Vec::new();
        for kind in [ObjectKind::StatusBar, ObjectKind::Dock] {
            for name in crate::nav::object_instances(config, kind) {
                // An object in standby has no window: it takes no edge and reserves nothing.
                if objects::instance_in_standby(config, kind, &name) {
                    continue;
                }
                let fields = objects::instance_fields(self.registry(), config, kind, &name);
                let effective = |key: &str| {
                    fields
                        .iter()
                        .find(|field| field.key == key)
                        .map(Field::effective_text)
                        .unwrap_or_default()
                };
                let number = |key: &str| effective(key).parse::<f32>().ok().filter(|n| *n > 0.);
                let (monitor, missing) =
                    crate::overview::resolve_monitor(screens, &effective("monitor"));
                // An object whose screen is missing has no window either: it holds no
                // edge of the screen it would fall back to.
                if missing {
                    continue;
                }
                // A Status bar keeps its band unless it is null; a Dock when it is set to.
                let reserved = match kind {
                    ObjectKind::StatusBar => number("reserved"),
                    // `Reserve screen space`, a row of its own, absent under `Auto-hide`.
                    ObjectKind::Dock => (effective(objects::RESERVES_SPACE) == "true")
                        .then(|| number("thickness"))
                        .flatten(),
                };
                sitting.push(Sitting {
                    kind,
                    name,
                    monitor,
                    edge: Edge::parse(&effective("edge"), kind),
                    reserved: reserved.unwrap_or(0.),
                    thickness: number("thickness"),
                });
            }
        }
        sitting
    }

    /// The thickness a new object of `kind` gets, read where the object reads it: the defaults of
    /// its type in the draft, else the product's.
    fn new_object_thickness(&self, kind: ObjectKind) -> f32 {
        objects::defaults_fields(self.registry(), self.config().draft(), kind)
            .iter()
            .find(|field| field.key == "thickness")
            .and_then(|field| field.effective())
            .and_then(Value::as_f64)
            .map(|thickness| thickness as f32)
            .filter(|thickness| *thickness > 0.)
            .unwrap_or(match kind {
                ObjectKind::StatusBar => BAR_THICKNESS,
                ObjectKind::Dock => DOCK_THICKNESS,
            })
    }

    /// The objects `Add` offers, with the edges of each screen they can be put on; `only` keeps one
    /// type.
    pub fn add_objects_plan(
        &self,
        only: Option<ObjectKind>,
        monitors: &[MonitorInfo],
    ) -> AddObjects {
        let map = self.screen_map(monitors);
        let choices = [ObjectKind::Dock, ObjectKind::StatusBar]
            .into_iter()
            .filter(|kind| only.is_none_or(|only| only == *kind))
            .map(|kind| {
                let zones = map.drop_zones(kind);
                let screens = map
                    .monitors
                    .iter()
                    .enumerate()
                    .map(|(index, monitor)| ScreenEdges {
                        number: monitor.number,
                        label: monitor.label.clone(),
                        primary: monitor.primary,
                        target: monitor.target.clone(),
                        edges: zones
                            .iter()
                            .filter(|zone| zone.monitor == index)
                            .map(|zone| EdgeChoice {
                                edge: zone.edge,
                                rect: zone.rect,
                                stacked: map
                                    .objects
                                    .iter()
                                    .filter(|object| {
                                        object.monitor == index && object.edge == zone.edge
                                    })
                                    .count(),
                            })
                            .collect(),
                    })
                    .collect();
                ObjectChoice {
                    kind,
                    label: kind.singular(),
                    screens,
                }
            })
            .collect();
        AddObjects { choices }
    }

    /// The sheet the `+` of `Bars` or `Docks` opens: each screen, each edge the kind rests
    /// against, and on a taken one the object that stands there in the draft, by its name.
    pub fn add_object_sheet(&self, kind: ObjectKind, monitors: &[MonitorInfo]) -> AddObjectSheet {
        let map = self.screen_map(monitors);
        let config = self.config().draft();
        let places = self.edge_places(kind, monitors);
        let screens = map
            .monitors
            .iter()
            .map(|monitor| AddScreen {
                number: monitor.number,
                target: monitor.target.clone(),
                edges: places
                    .iter()
                    .filter(|place| place.monitor == monitor.target)
                    .map(|place| AddEdge {
                        edge: place.edge,
                        label: edge_name(place.edge),
                        // What stands there is of the same kind: a Bar and a Dock share an
                        // edge.
                        taken_by: place.taken_by.first().map(|name| {
                            let title = objects::instance_title_on(
                                self.registry(),
                                config,
                                kind,
                                name,
                                monitors,
                            );
                            taken_reason(kind, name, &title)
                        }),
                    })
                    .collect(),
            })
            .collect();
        AddObjectSheet { kind, screens }
    }
}

/// An edge the sheet `Add a bar` / `Add a dock` offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddEdge {
    pub edge: Edge,
    /// `Top`, `Bottom`, `Left`, `Right`.
    pub label: &'static str,
    /// Why it cannot be chosen: `The bottom dock is there.` `None` when it is free.
    pub taken_by: Option<String>,
}

/// A screen of the sheet, numbered as Home's map numbers them (`Screen 1` is the main one).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddScreen {
    pub number: usize,
    /// The `monitor` value the new object gets.
    pub target: String,
    pub edges: Vec<AddEdge>,
}

impl AddScreen {
    /// `Screen 2`.
    pub fn label(&self) -> String {
        format!("Screen {}", self.number)
    }

    /// The first edge nothing stands on, in the order of the sheet.
    pub fn first_free(&self) -> Option<Edge> {
        self.edges
            .iter()
            .find(|edge| edge.taken_by.is_none())
            .map(|edge| edge.edge)
    }
}

/// The sheet `Add a bar` / `Add a dock`: a Bar and a Dock are added the same way, an edge
/// and, with several screens, a screen; the new object is an unsaved change, and its page opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddObjectSheet {
    pub kind: ObjectKind,
    pub screens: Vec<AddScreen>,
}

impl AddObjectSheet {
    /// `Add a bar`, `Add a dock`.
    pub fn title(&self) -> &'static str {
        crate::column::add_label(self.kind)
    }

    /// The screen choice is shown only when there are several.
    pub fn many_screens(&self) -> bool {
        self.screens.len() > 1
    }

    /// The screen of `target`, the main one when it is not there any more.
    pub fn screen(&self, target: &str) -> Option<&AddScreen> {
        self.screens
            .iter()
            .find(|screen| screen.target == target)
            .or_else(|| self.screens.first())
    }

    /// Adds the object on `edge` of the screen `target` and returns it, to open its page. `None`
    /// for an edge that is not offered or is taken.
    pub fn add(&self, config: &mut Value, target: &str, edge: Edge) -> Option<Object> {
        let screen = self.screens.iter().find(|screen| screen.target == target)?;
        screen
            .edges
            .iter()
            .find(|offered| offered.edge == edge && offered.taken_by.is_none())?;
        let name = objects::add_instance_at(config, self.kind, &screen.target, Some(edge.key()));
        Some(Object::instance(self.kind, name))
    }
}

/// `The bottom dock is there.` for an object gloof named, `Dock games is there.` for one the user
/// named; the screen is the sheet's own, so its title does not repeat it.
fn taken_reason(kind: ObjectKind, name: &str, title: &str) -> String {
    let title = title.split(" \u{b7} ").next().unwrap_or(title);
    if loof_ipc::object_names::is_given_name(kind.noun(), name) {
        format!("The {} is there.", title.to_lowercase())
    } else {
        format!("{title} is there.")
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::overview::placeable_edges;
    use crate::state::Snapshot;

    const DOCK: ObjectKind = ObjectKind::Dock;
    const BAR: ObjectKind = ObjectKind::StatusBar;

    fn registry_json() -> Value {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/registry.json");
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    fn registry() -> Registry {
        Registry::from_value(&registry_json()).unwrap()
    }

    fn config() -> Value {
        json!({
            "defaults": {
                "dock": { "thickness": 96, "auto_hide": true },
                "modules": { "applications": { "windows": "this_monitor" } }
            },
            "surface": [
                { "type": "bar", "name": "top", "start": ["start"], "center": [],
                  "end": ["bat", "datetime"] },
                { "type": "dock", "name": "main-dock", "thickness": 120.0,
                  "start": ["start"],
                  "center": ["applications", { "type": "separator" }, "systray"],
                  "end": [{ "type": "system_menu", "icons": false }] },
                { "type": "dock", "name": "side-dock" }
            ]
        })
    }

    fn model_with(config: Value) -> SettingsModel {
        let mut model = SettingsModel::new();
        model
            .adopt_snapshot(&Snapshot {
                revision: "sha256:config".to_owned(),
                config,
                registry: registry_json(),
                appearance: json!({ "available": false }),
                effects: json!({ "available": false }),
            })
            .expect("valid snapshot");
        model
    }

    fn model() -> SettingsModel {
        model_with(config())
    }

    fn schema() -> ConfigSchema {
        ConfigSchema::from_registry(&registry())
    }

    fn dock() -> Selection {
        Selection::new(Object::instance(DOCK, "main-dock")).with_face(crate::Face::Options)
    }

    fn module(kind: ObjectKind, instance: &str, zone: Zone, index: usize, ty: &str) -> Selection {
        Selection::new(Object::module(kind, instance, zone, index, ty))
            .with_face(crate::Face::Options)
    }

    // -- Scope -----------------------------------------------------------------------------------

    #[test]
    fn a_scope_maps_every_object_to_its_place_in_the_configuration() {
        let target = |object: Object, scope| target_for(&Selection::new(object), scope);
        assert_eq!(target(Object::Root, Scope::Here), None);
        assert_eq!(target(Object::Root, Scope::All), None);
        assert_eq!(target(Object::Launcher, Scope::Here), None);
        assert_eq!(target(Object::Launcher, Scope::All), None);
        let docks = Object::Type { kind: DOCK };
        assert_eq!(target(docks.clone(), Scope::Here), None);
        assert_eq!(target(docks, Scope::All), Some(Target::TypeDefaults(DOCK)));
        let main = Object::instance(DOCK, "main-dock");
        assert_eq!(
            target(main.clone(), Scope::Here),
            Some(Target::Instance(DOCK, "main-dock".into()))
        );
        assert_eq!(target(main, Scope::All), Some(Target::TypeDefaults(DOCK)));
        let battery = Object::module(BAR, "top", Zone::End, 0, "bat");
        assert_eq!(
            target(battery.clone(), Scope::Here),
            Some(Target::Occurrence {
                kind: BAR,
                name: "top".into(),
                zone: Zone::End,
                index: 0
            })
        );
        // A placed module takes the scope of its object: `All bars` writes the level of the Bars.
        assert_eq!(
            target(battery, Scope::All),
            Some(Target::KindModuleDefaults {
                kind: BAR,
                module_type: "bat".into()
            })
        );
        let in_a_dock = Object::module(DOCK, "main-dock", Zone::Center, 0, "applications");
        assert_eq!(
            target(in_a_dock, Scope::All),
            Some(Target::KindModuleDefaults {
                kind: DOCK,
                module_type: "applications".into()
            })
        );
        let every = Object::module_type("bat");
        assert_eq!(target(every.clone(), Scope::Here), None);
        assert_eq!(
            target(every, Scope::All),
            Some(Target::ModuleDefaults("bat".into()))
        );
    }

    #[test]
    fn the_face_and_the_part_do_not_change_the_target() {
        let mut look = Selection::new(Object::instance(DOCK, "main-dock"));
        assert!(look.descend_part("dock.items"));
        assert_eq!(
            target_for(&look, Scope::Here),
            target_for(&look.clone().with_face(crate::Face::Options), Scope::Here)
        );
    }

    fn kind_level(kind: ObjectKind) -> Target {
        Target::KindModuleDefaults {
            kind,
            module_type: "applications".into(),
        }
    }

    #[test]
    fn a_module_has_a_level_for_all_the_docks_and_one_for_all_the_bars() {
        let (registry, schema) = (registry(), schema());
        let mut baseline = config();
        baseline["surface"][0]["center"] = json!(["applications"]);
        let mut draft = baseline.clone();
        let all_docks = kind_level(DOCK);
        let in_dock = Target::Occurrence {
            kind: DOCK,
            name: "main-dock".into(),
            zone: Zone::Center,
            index: 0,
        };
        let in_bar = Target::Occurrence {
            kind: BAR,
            name: "top".into(),
            zone: Zone::Center,
            index: 0,
        };
        assert_eq!(all_docks.scope(), Scope::All);
        let row = |config: &Value, target: &Target| {
            field_in(&registry, &schema, config, target, "windows").expect("the row exists")
        };
        // Nothing written: the level inherits the Module defaults.
        let before = row(&draft, &all_docks);
        assert_eq!(before.explicit, None);
        assert_eq!(before.inherited, Some(json!("this_monitor")));

        assert!(write_value(
            &mut draft,
            &baseline,
            &all_docks,
            &before,
            json!("all")
        ));
        assert_eq!(
            draft["defaults"]["dock"]["modules"]["applications"]["windows"],
            json!("all")
        );
        assert_eq!(row(&draft, &all_docks).explicit, Some(json!("all")));
        // A Dock follows it, a Bar does not: the level belongs to the kind.
        assert_eq!(row(&draft, &in_dock).inherited, Some(json!("all")));
        assert_eq!(row(&draft, &in_bar).inherited, Some(json!("this_monitor")));
        assert_eq!(row(&draft, &kind_level(BAR)).explicit, None);

        // The value that already applies without an override removes the key, and the tables that
        // emptied go: the draft is clean again, `defaults.dock` stays for its own keys.
        let written = row(&draft, &all_docks);
        assert!(write_value(
            &mut draft,
            &baseline,
            &all_docks,
            &written,
            json!("this_monitor")
        ));
        assert_eq!(draft, baseline);

        // With nothing else in `defaults.bar`, the table goes too.
        let mut draft = baseline.clone();
        assert!(baseline["defaults"].get("bar").is_none());
        write_field(
            &mut draft,
            &baseline,
            &kind_level(BAR),
            "windows",
            Some(json!("all")),
        );
        assert_eq!(
            draft["defaults"]["bar"]["modules"]["applications"]["windows"],
            json!("all")
        );
        write_field(&mut draft, &baseline, &kind_level(BAR), "windows", None);
        assert_eq!(draft, baseline);
    }

    #[test]
    fn the_scope_tool_names_the_object_type_and_the_module() {
        let schema = schema();
        let labels = |object: Object| -> Vec<String> {
            scope_choices(&schema, &object)
                .into_iter()
                .map(|(_, label)| label)
                .collect()
        };
        assert_eq!(
            labels(Object::instance(DOCK, "main-dock")),
            ["All docks", "This dock only"]
        );
        assert_eq!(
            labels(Object::instance(BAR, "top")),
            ["All bars", "This bar only"]
        );
        assert_eq!(
            labels(Object::module(BAR, "top", Zone::End, 0, "bat")),
            ["All bars", "This bar only"]
        );
        assert_eq!(labels(Object::module_type("bat")), ["All Battery modules"]);
        assert_eq!(labels(Object::Type { kind: DOCK }), ["All docks"]);
        assert!(labels(Object::Root).is_empty());
        assert!(labels(Object::Launcher).is_empty());
        // A module placed in a Dock says the words of the Dock, whatever the module.
        assert_eq!(
            labels(Object::module(
                DOCK,
                "main-dock",
                Zone::Center,
                2,
                "systray"
            )),
            ["All docks", "This dock only"]
        );
        // Every choice has a target, and the first one is the default scope.
        for object in [
            Object::instance(DOCK, "main-dock"),
            Object::module(BAR, "top", Zone::End, 0, "bat"),
            Object::module_type("bat"),
            Object::Type { kind: BAR },
        ] {
            let selection = Selection::new(object.clone());
            let choices = scope_choices(&schema, &object);
            assert!(
                choices
                    .iter()
                    .all(|(scope, _)| target_for(&selection, *scope).is_some()),
                "{object:?}"
            );
            assert_eq!(choices[0].0, Scope::default_for(&object), "{object:?}");
        }
    }

    // -- Writing ---------------------------------------------------------------------------------

    #[test]
    fn a_row_is_read_and_written_in_the_four_places() {
        let registry = registry();
        let schema = schema();
        let baseline = config();
        let mut draft = config();
        let at = |config: &Value, target: &Target, key: &str| {
            field_in(&registry, &schema, config, target, key).expect("a row")
        };

        // Instance property: explicit on the instance, inherited from the type.
        let instance = Target::Instance(DOCK, "main-dock".into());
        let thickness = at(&draft, &instance, "thickness");
        assert_eq!(thickness.explicit, Some(json!(120.0)));
        assert_eq!(thickness.inherited, Some(json!(96)));
        assert!(write_field(
            &mut draft,
            &baseline,
            &instance,
            "thickness",
            Some(json!(80))
        ));
        assert_eq!(
            at(&draft, &instance, "thickness")
                .explicit
                .and_then(|value| value.as_f64()),
            Some(80.)
        );
        assert!(write_field(
            &mut draft,
            &baseline,
            &instance,
            "thickness",
            None
        ));
        assert_eq!(at(&draft, &instance, "thickness").explicit, None);
        assert!(
            !write_field(
                &mut draft,
                &baseline,
                &Target::Instance(DOCK, "gone".into()),
                "thickness",
                Some(json!(1))
            ),
            "an instance that does not exist takes nothing"
        );

        // Type defaults and Module defaults.
        let defaults = Target::TypeDefaults(DOCK);
        assert_eq!(at(&draft, &defaults, "thickness").explicit, Some(json!(96)));
        write_field(
            &mut draft,
            &baseline,
            &defaults,
            "thickness",
            Some(json!(70)),
        );
        assert_eq!(at(&draft, &defaults, "thickness").explicit, Some(json!(70)));
        // The instance inherits again (its override was removed above): it follows the default.
        assert_eq!(at(&draft, &instance, "thickness").explicit, None);
        assert_eq!(
            at(&draft, &instance, "thickness").inherited,
            Some(json!(70))
        );
        let module_defaults = Target::ModuleDefaults("applications".into());
        write_field(
            &mut draft,
            &baseline,
            &module_defaults,
            "windows",
            Some(json!("all")),
        );
        assert_eq!(
            at(&draft, &module_defaults, "windows").explicit,
            Some(json!("all"))
        );

        // An occurrence option takes the short form back when its last option is removed.
        let occurrence = Target::Occurrence {
            kind: DOCK,
            name: "main-dock".into(),
            zone: Zone::End,
            index: 0,
        };
        assert_eq!(
            at(&draft, &occurrence, "icons").explicit,
            Some(json!(false))
        );
        assert!(write_field(
            &mut draft,
            &baseline,
            &occurrence,
            "icons",
            None
        ));
        assert_eq!(draft["surface"][1]["end"][0], json!("system_menu"));
        assert!(!write_field(
            &mut draft,
            &baseline,
            &Target::Occurrence {
                kind: DOCK,
                name: "main-dock".into(),
                zone: Zone::End,
                index: 9
            },
            "icons",
            Some(json!(true))
        ));
    }

    #[test]
    fn going_back_to_the_baseline_leaves_the_draft_clean() {
        let baseline = config();
        let mut draft = config();
        let defaults = Target::TypeDefaults(DOCK);
        write_field(
            &mut draft,
            &baseline,
            &defaults,
            "thickness",
            Some(json!(70)),
        );
        assert_ne!(draft, baseline);
        write_field(
            &mut draft,
            &baseline,
            &defaults,
            "thickness",
            Some(json!(96)),
        );
        assert_eq!(draft, baseline);
        // A key the baseline had not: written then removed, no empty table is left behind.
        let none = json!({ "surface": [{ "type": "dock", "name": "main-dock" }] });
        let mut draft = none.clone();
        write_field(&mut draft, &none, &defaults, "auto_hide", Some(json!(true)));
        assert!(draft.get("defaults").is_some());
        write_field(&mut draft, &none, &defaults, "auto_hide", None);
        assert_eq!(draft, none);
    }

    #[test]
    fn choosing_the_inherited_value_removes_the_override() {
        let registry = registry();
        let schema = schema();
        let baseline = config();
        let mut draft = config();
        let instance = Target::Instance(DOCK, "main-dock".into());
        let thickness = field_in(&registry, &schema, &draft, &instance, "thickness").unwrap();
        // `96.0` is the inherited `96`: loosely equal, the key goes.
        assert_eq!(committed_value(&thickness, json!(96.0)), None);
        assert_eq!(committed_value(&thickness, json!(80)), Some(json!(80)));
        assert!(write_value(
            &mut draft,
            &baseline,
            &instance,
            &thickness,
            json!(96)
        ));
        assert!(draft["surface"][1].get("thickness").is_none());
        // A row without an inherited value always writes.
        let no_inherited = Field {
            inherited: None,
            ..thickness.clone()
        };
        assert_eq!(committed_value(&no_inherited, json!(96)), Some(json!(96)));
        // An occurrence option inherits from the Module defaults.
        let occurrence = Target::Occurrence {
            kind: DOCK,
            name: "main-dock".into(),
            zone: Zone::Center,
            index: 0,
        };
        let windows = field_in(&registry, &schema, &draft, &occurrence, "windows").unwrap();
        assert_eq!(windows.inherited, Some(json!("this_monitor")));
        write_value(&mut draft, &baseline, &occurrence, &windows, json!("all"));
        assert_eq!(draft["surface"][1]["center"][0]["windows"], "all");
        write_value(
            &mut draft,
            &baseline,
            &occurrence,
            &windows,
            json!("this_monitor"),
        );
        assert_eq!(draft["surface"][1]["center"][0], json!("applications"));
    }

    #[test]
    fn the_saved_override_is_what_undo_restores() {
        let mut model = model();
        let instance = Target::Instance(DOCK, "main-dock".into());
        model.write_option(&instance, "thickness", Some(json!(80)));
        assert_eq!(
            model.saved_option(&instance, "thickness"),
            Some(json!(120.0))
        );
        let saved = model.saved_option(&instance, "thickness");
        model.write_option(&instance, "thickness", saved);
        assert!(!model.config().is_dirty());
        // An occurrence that moved has nothing saved at its new place.
        let occurrence = Target::Occurrence {
            kind: DOCK,
            name: "main-dock".into(),
            zone: Zone::End,
            index: 0,
        };
        assert_eq!(model.saved_option(&occurrence, "icons"), Some(json!(false)));
        model.config_mut().edit(|config| {
            objects::move_module(config, DOCK, "main-dock", (Zone::End, 0), (Zone::Start, 0));
        });
        assert_eq!(model.saved_option(&occurrence, "icons"), None);
    }

    // -- The plan --------------------------------------------------------------------------------

    #[test]
    fn an_instance_lists_its_properties_with_their_cost() {
        let model = model();
        let plan = model.options_plan(&dock(), Scope::Here);
        assert_eq!(plan.scope, Scope::Here);
        assert_eq!(
            plan.target,
            Some(Target::Instance(DOCK, "main-dock".into()))
        );
        let keys: Vec<_> = plan.fields().map(|row| row.field.key.as_str()).collect();
        assert!(
            keys.contains(&"edge") && keys.contains(&"thickness"),
            "{keys:?}"
        );
        // The rows that apply are those of the Objects page; the plan keeps the others too, greyed.
        let page: Vec<_> = model
            .option_fields(plan.target.as_ref().unwrap())
            .into_iter()
            .map(|field| field.key)
            .collect();
        let sectioned: Vec<_> = plan
            .fields()
            .filter(|row| row.field.inactive.is_none())
            .map(|row| row.field.key.clone())
            .collect();
        let mut sorted_page = page.clone();
        sorted_page.sort();
        let mut sorted_plan = sectioned.clone();
        sorted_plan.sort();
        assert_eq!(sorted_page, sorted_plan);
        // Its geometry applies without a restart, and so does its screen, which the Save
        // applies by relaunching the host alone: none of its rows restarts the shell.
        assert_eq!(plan.field("thickness").unwrap().cost, Cost::Live);
        assert_eq!(plan.field("monitor").unwrap().cost, Cost::Live);
        assert!(!plan.restarts());
        assert_eq!(plan.placement, None);
        assert!(!plan.launcher);
        assert_eq!(plan.scopes.len(), 2);
    }

    #[test]
    fn the_scope_flips_the_rows_from_the_instance_to_the_defaults() {
        let model = model();
        let all = model.options_plan(&dock(), Scope::All);
        assert_eq!(all.scope, Scope::All);
        assert_eq!(all.target, Some(Target::TypeDefaults(DOCK)));
        assert_eq!(
            all.field("thickness").unwrap().field.explicit,
            Some(json!(96))
        );
        // A scope the object does not have falls back to the default one.
        let docks = Selection::new(Object::Type { kind: DOCK }).with_face(crate::Face::Options);
        let plan = model.options_plan(&docks, Scope::Here);
        assert_eq!(plan.scope, Scope::All);
        assert_eq!(plan.target, Some(Target::TypeDefaults(DOCK)));
        // The root and the Launcher have no rows of this kind.
        for object in [Object::Root, Object::Launcher] {
            let plan = model.options_plan(&Selection::new(object.clone()), Scope::Here);
            assert_eq!(plan.target, None);
            assert!(plan.sections.is_empty());
            assert!(plan.scopes.is_empty());
            assert_eq!(plan.launcher, object == Object::Launcher);
        }
    }

    #[test]
    fn a_placed_module_shows_its_options_in_sections_and_its_place() {
        let model = model();
        let selection = module(DOCK, "main-dock", Zone::Center, 0, "applications");
        let plan = model.options_plan(&selection, Scope::Here);
        assert_eq!(
            plan.target,
            Some(Target::Occurrence {
                kind: DOCK,
                name: "main-dock".into(),
                zone: Zone::Center,
                index: 0
            })
        );
        assert_eq!(
            plan.placement,
            Some(Placement {
                zone: Zone::Center,
                index: 0,
                count: 3
            })
        );
        assert!(!plan.placement.unwrap().can_move_earlier());
        assert!(plan.placement.unwrap().can_move_later());
        // The sections are the ones `option_sections` makes, ungrouped options first, of every row:
        // those that do not apply now stay, greyed.
        let fields = rows_in(
            model.registry(),
            model.config_schema(),
            model.config().draft(),
            plan.target.as_ref().unwrap(),
        );
        assert!(fields.len() >= model.option_fields(plan.target.as_ref().unwrap()).len());
        let expected: Vec<(String, Vec<String>)> = objects::option_sections(&fields)
            .into_iter()
            .map(|(title, rows)| {
                (
                    title.to_owned(),
                    rows.into_iter().map(|field| field.key.clone()).collect(),
                )
            })
            .collect();
        let actual: Vec<(String, Vec<String>)> = plan
            .sections
            .iter()
            .map(|section| {
                (
                    section.title.clone(),
                    section
                        .fields
                        .iter()
                        .map(|row| row.field.key.clone())
                        .collect(),
                )
            })
            .collect();
        assert_eq!(actual, expected);
        assert!(!actual.is_empty());
        // All the Docks: same rows, the other place, the other scope.
        let every = model.options_plan(&selection, Scope::All);
        assert_eq!(
            every.target,
            Some(Target::KindModuleDefaults {
                kind: DOCK,
                module_type: "applications".into()
            })
        );
        assert_eq!(every.placement, plan.placement);
        // A stale module (its place holds another type) has no placement and no rows.
        let stale = module(DOCK, "main-dock", Zone::Center, 0, "clock");
        let plan = model.options_plan(&stale, Scope::Here);
        assert_eq!(plan.placement, None);
        assert!(plan.sections.is_empty());
    }

    #[test]
    fn each_row_says_whether_it_applies_live() {
        let model = model();
        let live = model.config_schema().live_options();
        let (module_type, key) = live
            .modules
            .iter()
            .find(|(module, _)| module == "applications")
            .expect("applications has a live option")
            .clone();
        let selection = module(DOCK, "main-dock", Zone::Center, 0, &module_type);
        let plan = model.options_plan(&selection, Scope::Here);
        let costs: Vec<_> = plan.fields().map(|row| row.cost).collect();
        assert!(costs.contains(&Cost::Live), "{costs:?}");
        assert_eq!(plan.field("windows").map(|row| row.cost), Some(Cost::Live));
        // No Dock property restarts the shell any more.
        assert!(!model.options_plan(&dock(), Scope::Here).restarts());
        // A row costs `Live` exactly when the configuration says writing it applies live.
        let target = plan.target.clone().unwrap();
        for row in plan.fields() {
            let mut edited = model.config().draft().clone();
            let baseline = edited.clone();
            let flipped = match row.field.kind.as_str() {
                "bool" => Some(json!(
                    !row.field
                        .effective()
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                )),
                "enum" => row
                    .field
                    .choices
                    .iter()
                    .map(|(value, _)| json!(value))
                    .find(|value| Some(value) != row.field.effective()),
                _ => None,
            };
            let Some(flipped) = flipped else { continue };
            write_field(
                &mut edited,
                &baseline,
                &target,
                &row.field.key,
                Some(flipped),
            );
            let applies_live =
                loof_ipc::live_config::differs_only_by_live_options(&baseline, &edited, &live);
            assert_eq!(
                applies_live,
                row.cost == Cost::Live,
                "{} (live option: {key})",
                row.field.key
            );
        }
    }

    #[test]
    fn a_status_bar_thickness_below_the_theme_minimum_is_warned() {
        let model = model();
        let top = Selection::new(Object::instance(BAR, "top")).with_face(crate::Face::Options);
        let plan = options_plan(
            model.registry(),
            model.config_schema(),
            model.config().draft(),
            &top,
            Scope::Here,
            Some(10_000.),
        );
        assert!(plan.field("thickness").unwrap().field.warning.is_some());
        let plan = options_plan(
            model.registry(),
            model.config_schema(),
            model.config().draft(),
            &top,
            Scope::Here,
            None,
        );
        assert!(plan.field("thickness").unwrap().field.warning.is_none());
        // The model computes the minimum itself, only for a Status bar.
        assert!(
            model
                .options_plan(&top, Scope::Here)
                .field("thickness")
                .is_some()
        );
    }

    #[test]
    fn a_selection_holds_live_options_like_the_page_did() {
        let model = model();
        let holds = |selection: &Selection| model.selection_holds_live_options(selection);
        assert!(holds(&dock()));
        assert!(holds(&Selection::new(Object::instance(BAR, "top"))));
        assert!(!holds(&Selection::new(Object::instance(DOCK, "missing"))));
        assert!(!holds(&Selection::new(Object::Type { kind: DOCK })));
        assert!(!holds(&Selection::root()));
        assert!(holds(&Selection::new(Object::Launcher)));
        assert!(holds(&Selection::new(Object::module_type("applications"))));
        assert!(!holds(&Selection::new(Object::module_type("clock"))));
        assert!(holds(&module(
            DOCK,
            "main-dock",
            Zone::Center,
            0,
            "applications"
        )));
        assert!(holds(&module(BAR, "top", Zone::End, 1, "datetime")));
        assert!(!holds(&module(BAR, "top", Zone::End, 0, "bat")));
    }

    #[test]
    fn a_module_with_no_option_has_no_defaults_to_link_to() {
        let model = model();
        let has = |object: Object| model.options_have_defaults(&object);
        assert!(has(Object::instance(DOCK, "main-dock")));
        assert!(has(Object::module(
            DOCK,
            "main-dock",
            Zone::Center,
            0,
            "applications"
        )));
        assert!(!has(Object::module(
            DOCK,
            "main-dock",
            Zone::Center,
            3,
            "separator"
        )));
        // Nothing above a type or the root.
        assert!(!has(Object::Type { kind: DOCK }));
        assert!(!has(Object::Root));
    }

    // -- Add -------------------------------------------------------------------------------------

    fn modules_plan(model: &SettingsModel, selection: &Selection) -> AddModules {
        match model.add_plan(selection, &[]) {
            AddPlan::Modules(plan) => plan,
            other => panic!("expected modules, got {other:?}"),
        }
    }

    fn objects_plan(model: &SettingsModel, selection: &Selection) -> AddObjects {
        match model.add_plan(selection, &[]) {
            AddPlan::Objects(plan) => plan,
            other => panic!("expected objects, got {other:?}"),
        }
    }

    fn types(plan: &AddModules) -> Vec<&str> {
        plan.entries
            .iter()
            .map(|entry| entry.module_type.as_str())
            .collect()
    }

    #[test]
    fn add_on_an_object_offers_the_modules_it_hosts_once_only_rules_applied() {
        let model = model();
        let main = modules_plan(&model, &dock());
        assert_eq!(main.title, "Add to main-dock");
        assert_eq!(main.after, None);
        // A Dock hosts Dock modules only; Applications is once per Dock and main-dock has it.
        assert!(!types(&main).contains(&"cpu"));
        assert!(!types(&main).contains(&"applications"));
        assert!(types(&main).contains(&"separator"));
        let side = modules_plan(&model, &Selection::new(Object::instance(DOCK, "side-dock")));
        assert!(types(&side).contains(&"applications"));
        // Each entry carries the catalog's name and lands in the default zone.
        let entry = side.entry("applications").unwrap();
        assert_eq!(entry.label, "Applications");
        assert_eq!(entry.zone, default_zone(DOCK, "applications"));
        assert_eq!(entry.zone, Zone::Center);
        // A bar hosts the bar modules, and only one active window.
        let top = modules_plan(&model, &Selection::new(Object::instance(BAR, "top")));
        assert!(types(&top).contains(&"cpu") && types(&top).contains(&"active_window"));
    }

    #[test]
    fn add_leaves_out_installed_modules_and_modules_already_placed_once() {
        let schema = schema();
        let config = config();
        let installed =
            ModuleLibrary::from_value(&json!({ "modules": [{ "id": "cpu", "name": "CPU" }] }));
        let plan = add_modules_plan(&schema, &installed, &config, BAR, "top", None);
        assert!(!types(&plan).contains(&"cpu"));
        assert!(types(&plan).contains(&"active_window"));
        let mut placed = config.clone();
        objects::add_module(&mut placed, BAR, "top", Zone::Start, "active_window");
        let plan = add_modules_plan(
            &schema,
            &ModuleLibrary::default(),
            &placed,
            BAR,
            "top",
            None,
        );
        assert!(!types(&plan).contains(&"active_window"));
        assert!(types(&plan).contains(&"cpu"));
        // Same list as the Objects page's catalog.
        let page: Vec<_> =
            objects::addable_modules(&schema, &ModuleLibrary::default(), &placed, BAR, "top")
                .into_iter()
                .map(|module| module.type_name.as_str())
                .collect();
        assert_eq!(types(&plan), page);
    }

    #[test]
    fn a_module_added_from_an_instance_lands_at_the_end_of_the_default_zone() {
        let mut model = model();
        let plan = modules_plan(&model, &dock());
        let selected = model
            .config_mut()
            .edit(|config| plan.add(config, "separator", None))
            .expect("added");
        assert_eq!(
            selected,
            Object::module(DOCK, "main-dock", Zone::Center, 3, "separator")
        );
        assert_eq!(
            placement_of(model.config().draft(), &selected),
            Some(Placement {
                zone: Zone::Center,
                index: 3,
                count: 4
            })
        );
        // A chosen zone wins.
        let selected = model
            .config_mut()
            .edit(|config| plan.add(config, "separator", Some(Zone::Start)))
            .unwrap();
        assert_eq!(
            selected,
            Object::module(DOCK, "main-dock", Zone::Start, 1, "separator")
        );
        // A module that is not offered is refused.
        assert_eq!(
            model
                .config_mut()
                .edit(|config| plan.add(config, "applications", None)),
            None
        );
        assert_eq!(
            model
                .config_mut()
                .edit(|config| plan.add(config, "nonsense", None)),
            None
        );
    }

    #[test]
    fn a_module_added_from_a_module_goes_right_after_it() {
        let mut model = model();
        let selection = module(DOCK, "main-dock", Zone::Center, 0, "applications");
        let plan = modules_plan(&model, &selection);
        assert_eq!(plan.after, Some((Zone::Center, 0)));
        assert_eq!(plan.instance, "main-dock");
        // It lands in the zone of the selected module.
        assert_eq!(plan.entry("separator").unwrap().zone, Zone::Center);
        let selected = model
            .config_mut()
            .edit(|config| plan.add(config, "separator", None))
            .expect("added");
        assert_eq!(selected.module_type_key(), Some("separator"));
        let Object::Module { zone, index, .. } = selected else {
            panic!("a module")
        };
        assert_eq!(
            (zone, index),
            (Zone::Center, 1),
            "right after the selected one"
        );
        // In another zone, it goes to the end of that zone.
        let selected = model
            .config_mut()
            .edit(|config| plan.add(config, "separator", Some(Zone::End)))
            .unwrap();
        assert_eq!(
            selected,
            Object::module(DOCK, "main-dock", Zone::End, 1, "separator")
        );
    }

    #[test]
    fn a_new_module_and_a_new_object_keep_the_configuration_live() {
        let mut model = model();
        let plan = modules_plan(&model, &dock());
        model.config_mut().edit(|config| {
            plan.add(config, "separator", None);
        });
        assert!(model.config().is_dirty());
        assert!(model.config_applies_live());
        // A new object restarts nothing either: the Save relaunches the host alone.
        let objects = objects_plan(&model, &Selection::root());
        assert_eq!(objects.cost(), Cost::Live);
        let target = objects.choice(DOCK).unwrap().screens[0].target.clone();
        let added = model
            .config_mut()
            .edit(|config| objects.add(config, DOCK, &target, Edge::Left))
            .expect("added");
        assert_eq!(added, Object::instance(DOCK, "dock"));
        assert!(model.config_applies_live());
        // The edge chosen is written on the instance.
        let instance = objects::find_instance(model.config().draft(), DOCK, "dock").unwrap();
        assert_eq!(instance["edge"], "left");
        assert_eq!(instance["monitor"], "primary");
    }

    #[test]
    fn add_with_no_object_offers_objects_and_the_free_edges_of_each_screen() {
        let model = model();
        for selection in [
            Selection::root(),
            Selection::new(Object::Launcher),
            Selection::new(Object::module_type("bat")),
            // An instance that is not in the configuration any more.
            Selection::new(Object::instance(DOCK, "gone")),
        ] {
            let plan = objects_plan(&model, &selection);
            assert_eq!(
                plan.choices.iter().map(|c| c.kind).collect::<Vec<_>>(),
                [DOCK, BAR],
                "{selection:?}"
            );
        }
        let plan = objects_plan(&model, &Selection::root());
        let dock = plan.choice(DOCK).unwrap();
        assert_eq!(dock.label, "Dock");
        assert_eq!(plan.choice(BAR).unwrap().label, "Bar");
        // The fallback screen: one primary display, the edges the type accepts.
        assert_eq!(dock.screens.len(), 1);
        let screen = &dock.screens[0];
        assert!(screen.primary);
        assert_eq!(screen.target, "primary");
        assert_eq!(screen.number, 1);
        let edges: Vec<_> = screen.edges.iter().map(|e| e.edge).collect();
        assert_eq!(edges, placeable_edges(DOCK));
        let bar_edges: Vec<_> = plan.choice(BAR).unwrap().screens[0]
            .edges
            .iter()
            .map(|e| e.edge)
            .collect();
        assert_eq!(bar_edges, placeable_edges(BAR));
        assert!(!bar_edges.contains(&Edge::Left));
        // `top` bar and the two docks (bottom by default) are counted on their edges.
        let stacked = |kind, edge| {
            plan.choice(kind).unwrap().screens[0]
                .edges
                .iter()
                .find(|e| e.edge == edge)
                .unwrap()
                .clone()
        };
        let top = stacked(BAR, Edge::Top);
        assert_eq!(top.stacked, 1);
        assert!(!top.is_free());
        assert!(stacked(BAR, Edge::Bottom).stacked == 2 && !stacked(DOCK, Edge::Bottom).is_free());
        assert!(stacked(DOCK, Edge::Left).is_free());
        assert!(stacked(DOCK, Edge::Right).is_free());
    }

    #[test]
    fn add_on_a_type_offers_that_type_alone_and_several_screens_are_listed() {
        let mut model = model();
        let docks = Selection::new(Object::Type { kind: DOCK });
        let plan = objects_plan(&model, &docks);
        assert_eq!(plan.choices.len(), 1);
        assert_eq!(plan.choices[0].kind, DOCK);

        let monitors = vec![
            MonitorInfo {
                target: "edid-a".into(),
                label: "Left".into(),
                primary: true,
                bounds: Some(crate::overview::Bounds {
                    x: 0,
                    y: 0,
                    width: 1920,
                    height: 1080,
                }),
                device: None,
            },
            MonitorInfo {
                target: "edid-b".into(),
                label: "Right".into(),
                primary: false,
                bounds: Some(crate::overview::Bounds {
                    x: 1920,
                    y: 0,
                    width: 1920,
                    height: 1080,
                }),
                device: None,
            },
        ];
        let AddPlan::Objects(plan) = model.add_plan(&Selection::root(), &monitors) else {
            panic!("objects")
        };
        let screens = &plan.choice(DOCK).unwrap().screens;
        assert_eq!(screens.len(), 2);
        assert_eq!(screens[0].target, "primary");
        assert_eq!(screens[1].target, "edid-b");
        assert_eq!(screens[1].label, "Right");
        assert!(screens[1].edges.iter().all(EdgeChoice::is_free));
        // Adding on the second screen writes its target and edge; unknown ones are refused.
        let added = model
            .config_mut()
            .edit(|config| plan.add(config, BAR, "edid-b", Edge::Bottom))
            .unwrap();
        let Object::Instance { kind, name } = &added else {
            panic!("an instance")
        };
        let instance = objects::find_instance(model.config().draft(), *kind, name).unwrap();
        assert_eq!(instance["monitor"], "edid-b");
        assert_eq!(instance["edge"], "bottom");
        assert_eq!(
            model
                .config_mut()
                .edit(|config| plan.add(config, BAR, "edid-c", Edge::Bottom)),
            None
        );
        assert_eq!(
            model
                .config_mut()
                .edit(|config| plan.add(config, BAR, "edid-b", Edge::Left)),
            None,
            "a Status bar has no side edge"
        );
        // The new object is counted on the next plan: its edge is no longer free.
        let AddPlan::Objects(next) = model.add_plan(&Selection::root(), &monitors) else {
            panic!("objects")
        };
        let bottom = next.choice(BAR).unwrap().screens[1]
            .edges
            .iter()
            .find(|e| e.edge == Edge::Bottom)
            .unwrap();
        assert_eq!(bottom.stacked, 1);
    }

    fn screen(target: &str, primary: bool, x: i64) -> MonitorInfo {
        MonitorInfo {
            target: target.into(),
            label: String::new(),
            primary,
            bounds: Some(crate::overview::Bounds {
                x,
                y: 0,
                width: 1920,
                height: 1080,
            }),
            device: None,
        }
    }

    fn two_screens() -> Vec<MonitorInfo> {
        vec![screen("edid-a", true, 0), screen("edid-b", false, 1920)]
    }

    #[test]
    fn the_add_sheet_offers_the_free_edges_of_each_screen_and_says_who_takes_the_others() {
        let model = model_with(json!({
            "surface": [
                { "type": "bar", "name": "bar", "edge": "top" },
                { "type": "dock", "name": "dock", "edge": "bottom" },
                { "type": "dock", "name": "games", "edge": "left", "monitor": "edid-b" },
            ]
        }));
        let taken = |screen: &AddScreen| -> Vec<(Edge, Option<String>)> {
            screen
                .edges
                .iter()
                .map(|edge| (edge.edge, edge.taken_by.clone()))
                .collect()
        };
        // One screen: no screen choice, the reasons on the taken edges.
        let docks = model.add_object_sheet(DOCK, &[]);
        assert_eq!(docks.title(), "Add a new dock");
        assert!(!docks.many_screens());
        let main = &docks.screens[0];
        assert_eq!(main.label(), "Screen 1");
        // The Bar on the top shares its edge with a Dock, which stands above it.
        assert_eq!(
            taken(main),
            [
                (Edge::Top, None),
                (Edge::Bottom, Some("The bottom dock is there.".to_owned())),
                (Edge::Left, None),
                (Edge::Right, None),
            ]
        );
        assert_eq!(main.first_free(), Some(Edge::Top));
        // A Bar only goes on the top or the bottom, and the Docks do not take its edges.
        let bars = model.add_object_sheet(BAR, &[]);
        assert_eq!(bars.title(), "Add a new bar");
        assert_eq!(
            taken(&bars.screens[0]),
            [
                (Edge::Top, Some("The top bar is there.".to_owned())),
                (Edge::Bottom, None)
            ]
        );
        // Two screens: each its own edges, numbered as Home numbers them.
        let docks = model.add_object_sheet(DOCK, &two_screens());
        assert!(docks.many_screens());
        let numbers: Vec<usize> = docks.screens.iter().map(|screen| screen.number).collect();
        assert_eq!(numbers, [1, 2]);
        let second = docks.screen("edid-b").unwrap();
        assert_eq!(
            taken(second)
                .into_iter()
                .filter_map(|(edge, reason)| reason.map(|reason| (edge, reason)))
                .collect::<Vec<_>>(),
            [(Edge::Left, "Dock games is there.".to_owned())]
        );
        assert_eq!(second.first_free(), Some(Edge::Top));
        // A screen that is gone: the main one.
        assert_eq!(docks.screen("edid-z").unwrap().number, 1);
    }

    #[test]
    fn the_add_sheet_adds_on_a_free_edge_only() {
        let mut model = model_with(json!({
            "surface": [{ "type": "dock", "name": "dock", "edge": "bottom" }]
        }));
        let sheet = model.add_object_sheet(DOCK, &[]);
        let mut config = model.config().draft().clone();
        assert_eq!(sheet.add(&mut config, "primary", Edge::Bottom), None);
        assert_eq!(sheet.add(&mut config, "elsewhere", Edge::Left), None);
        let added = sheet.add(&mut config, "primary", Edge::Left).unwrap();
        let Object::Instance { kind, name } = &added else {
            panic!("an instance: {added:?}");
        };
        assert_eq!(*kind, DOCK);
        model.config_mut().edit(|draft| *draft = config.clone());
        // The new Dock is an unsaved change, on its edge, and takes it.
        assert!(model.is_new_instance(DOCK, name));
        assert!(
            model.add_object_sheet(DOCK, &[]).screens[0]
                .edges
                .iter()
                .any(|edge| edge.edge == Edge::Left && edge.taken_by.is_some())
        );
    }

    /// The free edges for a new object of `kind`: what is left once the occupied ones are taken out.
    fn free_places(
        model: &SettingsModel,
        kind: ObjectKind,
        monitors: &[MonitorInfo],
    ) -> Vec<EdgePlace> {
        model
            .edge_places(kind, monitors)
            .into_iter()
            .filter(EdgePlace::is_free)
            .collect()
    }

    /// The edges of `bands`, as `(monitor, edge)`.
    fn sides(bands: &[EdgePlace]) -> Vec<(&str, Edge)> {
        bands
            .iter()
            .map(|band| (band.monitor.as_str(), band.edge))
            .collect()
    }

    #[test]
    fn the_free_edges_are_the_ones_nothing_sits_on_at_the_thickness_of_the_defaults() {
        let model = model();
        // The top is the bar's, the bottom the two docks': a Dock keeps the sides and the top it
        // shares with the bar, a bar the bottom it shares with the docks.
        let docks = free_places(&model, DOCK, &[]);
        assert_eq!(
            sides(&docks),
            [
                ("primary", Edge::Top),
                ("primary", Edge::Left),
                ("primary", Edge::Right)
            ]
        );
        assert_eq!(
            sides(&free_places(&model, BAR, &[])),
            [("primary", Edge::Bottom)]
        );
        // The thickness is the one the new Dock would get (`defaults.dock.thickness` of the draft),
        // not the sketch of the map; the sides stop below the band the bar keeps at the top.
        assert!(docks.iter().all(|band| band.thickness == 96.));
        assert!(docks.iter().all(|band| band.kind == DOCK));
        assert_eq!(docks[0].insets, (0., 0.));
        assert!(docks[1..].iter().all(|band| band.insets == (44., 0.)));
        assert_eq!(
            docks.iter().map(|b| b.label.as_str()).collect::<Vec<_>>(),
            ["Top", "Left", "Right"]
        );
    }

    #[test]
    fn a_desktop_with_nothing_on_it_offers_every_edge_at_the_thickness_the_product_gives() {
        let model = model_with(json!({ "surface": [] }));
        let bars = free_places(&model, BAR, &[]);
        assert_eq!(
            sides(&bars),
            [("primary", Edge::Top), ("primary", Edge::Bottom)]
        );
        let docks = free_places(&model, DOCK, &[]);
        assert_eq!(docks.len(), 4);
        // The registry's own defaults: 44 for a Status bar's band, 110 for a Dock.
        assert!(bars.iter().all(|band| band.thickness == 44.));
        assert!(docks.iter().all(|band| band.thickness == 110.));
        // Nothing reserves the top or the bottom: the sides run the whole height, the top and the
        // bottom span the screen.
        assert!(docks.iter().all(|band| band.insets == (0., 0.)));
    }

    #[test]
    fn what_the_defaults_say_is_what_the_band_measures() {
        let mut model = model_with(json!({ "surface": [] }));
        model.config_mut().edit(|config| {
            config["defaults"] = json!({ "bar": { "thickness": 30 }, "dock": { "thickness": 72 } });
        });
        assert!(
            free_places(&model, BAR, &[])
                .iter()
                .all(|band| band.thickness == 30.)
        );
        assert!(
            free_places(&model, DOCK, &[])
                .iter()
                .all(|band| band.thickness == 72.)
        );
    }

    #[test]
    fn an_edge_is_free_as_soon_as_the_draft_frees_it() {
        let mut model = model_with(json!({
            "surface": [
                { "type": "bar", "name": "top", "edge": "top" },
                { "type": "dock", "name": "side", "edge": "left" },
            ]
        }));
        // Saved: the left is taken; the bottom and the right are free, and the top, which the bar
        // shares.
        assert_eq!(
            sides(&free_places(&model, DOCK, &[])),
            [
                ("primary", Edge::Top),
                ("primary", Edge::Bottom),
                ("primary", Edge::Right)
            ]
        );
        // The draft removes the bar and the dock: their edges are free at once, before Save.
        model.config_mut().edit(|config| {
            config["surface"] = json!([]);
        });
        assert_eq!(sides(&free_places(&model, DOCK, &[])).len(), 4);
        // The draft adds a Dock on the right: it is not on the desktop yet, but the edge is not
        // free any more for a band that would sit on it after Save.
        model.config_mut().edit(|config| {
            config["surface"] = json!([
                { "type": "bar", "name": "top", "edge": "top" },
                { "type": "dock", "name": "side", "edge": "left" },
                { "type": "dock", "name": "new", "edge": "right" },
            ]);
        });
        assert_eq!(
            sides(&free_places(&model, DOCK, &[])),
            [("primary", Edge::Top), ("primary", Edge::Bottom)]
        );
    }

    #[test]
    fn an_object_removed_then_replaced_on_its_edge_in_one_edit_takes_it_back() {
        let mut model = model_with(json!({
            "surface": [
                { "type": "bar", "name": "top", "edge": "top" },
                { "type": "dock", "name": "main", "edge": "bottom" },
            ]
        }));
        let bottom = |model: &SettingsModel| {
            model
                .edge_places(DOCK, &[])
                .into_iter()
                .find(|place| place.edge == Edge::Bottom)
                .expect("a Dock takes the bottom")
        };
        assert_eq!(bottom(&model).taken_by, ["main"]);
        // Removed: the bottom is offered to a new Dock in the same session of editing.
        model.config_mut().edit(|config| {
            config["surface"] = json!([{ "type": "bar", "name": "top", "edge": "top" }]);
        });
        assert!(bottom(&model).is_free());
        // A new Dock takes it, and only it stands there: the removed one does not.
        model.config_mut().edit(|config| {
            config["surface"] = json!([
                { "type": "bar", "name": "top", "edge": "top" },
                { "type": "dock", "name": "fresh", "edge": "bottom" },
            ]);
        });
        assert_eq!(bottom(&model).taken_by, ["fresh"]);
    }

    #[test]
    fn a_removed_band_leaves_no_inset_along_the_sides() {
        let mut model = model_with(json!({
            "surface": [
                { "type": "bar", "name": "top", "edge": "top" },
            ]
        }));
        let left_insets = |model: &SettingsModel| {
            model
                .edge_places(DOCK, &[])
                .into_iter()
                .find(|place| place.edge == Edge::Left)
                .expect("a Dock takes the left")
                .insets
        };
        assert!(left_insets(&model).0 > 0., "the saved bar reserves the top");
        model.config_mut().edit(|config| {
            config["surface"] = json!([]);
        });
        assert_eq!(
            left_insets(&model),
            (0., 0.),
            "removed in the draft: nothing reserved"
        );
    }

    #[test]
    fn each_screen_has_its_own_free_edges_and_a_name_with_its_number() {
        let model = model_with(json!({
            "surface": [
                { "type": "bar", "name": "top-a", "edge": "top" },
                { "type": "dock", "name": "on-b", "edge": "bottom", "monitor": "edid-b" },
            ]
        }));
        let bands = free_places(&model, DOCK, &two_screens());
        assert_eq!(
            sides(&bands),
            [
                ("primary", Edge::Top),
                ("primary", Edge::Bottom),
                ("primary", Edge::Left),
                ("primary", Edge::Right),
                ("edid-b", Edge::Top),
                ("edid-b", Edge::Left),
                ("edid-b", Edge::Right),
            ]
        );
        let labels: Vec<_> = bands.iter().map(|band| band.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Screen 1 \u{b7} Top",
                "Screen 1 \u{b7} Bottom",
                "Screen 1 \u{b7} Left",
                "Screen 1 \u{b7} Right",
                "Screen 2 \u{b7} Top",
                "Screen 2 \u{b7} Left",
                "Screen 2 \u{b7} Right",
            ]
        );
        // The bar keeps the top of the first screen: its sides start below it. The second screen
        // has nothing reserved at the top, and its Dock does not reserve its bottom.
        assert!(
            bands[2..4].iter().all(|band| band.insets == (44., 0.)),
            "{bands:?}"
        );
        assert!(bands[5..].iter().all(|band| band.insets == (0., 0.)));
        // A single screen needs no number. The Dock of the missing screen has no window: it holds no
        // edge of the screen it would fall back to.
        let alone = free_places(&model, DOCK, &[screen("edid-a", true, 0)]);
        assert!(alone.iter().all(|band| !band.label.contains("Screen")));
        assert_eq!(alone[0].label, "Top");
    }

    #[test]
    fn every_edge_is_offered_and_an_occupied_one_names_its_occupants() {
        let model = model();
        let places = model.edge_places(DOCK, &[]);
        let at = |edge: Edge| places.iter().find(|place| place.edge == edge).unwrap();
        // The two docks keep the bottom; the sides are free, and so is the top, which a Dock shares
        // with the bar that stands there.
        assert!(at(Edge::Top).is_free());
        assert_eq!(at(Edge::Bottom).taken_by, ["main-dock", "side-dock"]);
        assert!(at(Edge::Left).is_free() && at(Edge::Right).is_free());
        assert_eq!(places.len(), 4);
        // A Status bar takes the top and the bottom only.
        let bars = model.edge_places(BAR, &[]);
        assert_eq!(
            bars.iter().map(|place| place.edge).collect::<Vec<_>>(),
            [Edge::Top, Edge::Bottom]
        );
        // The bar of the top takes it from another bar; the docks leave the bottom to a bar.
        assert_eq!(bars[0].taken_by, ["top"]);
        assert!(bars[1].is_free());
        // An object the draft removed frees its edge at once, though it stands on the desktop until
        // Save.
        let mut model = model;
        model.config_mut().edit(|config| {
            config["surface"] = json!([]);
        });
        let places = model.edge_places(DOCK, &[]);
        assert!(places.iter().all(EdgePlace::is_free), "{places:?}");
    }

    #[test]
    fn the_new_objects_of_the_draft_are_footprints_until_save_makes_them_real() {
        let mut model = model_with(json!({
            "surface": [{ "type": "bar", "name": "top", "edge": "top" }]
        }));
        assert!(model.draft_places(&[]).is_empty());
        model.config_mut().edit(|config| {
            config["surface"] = json!([
                { "type": "bar", "name": "top", "edge": "top" },
                { "type": "dock", "name": "new", "edge": "left", "thickness": 90 },
                { "type": "bar", "name": "low", "edge": "bottom" },
            ]);
        });
        let drafts = model.draft_places(&[]);
        assert_eq!(
            drafts
                .iter()
                .map(|place| (
                    place.kind,
                    place.edge,
                    place.thickness,
                    place.taken_by.clone()
                ))
                .collect::<Vec<_>>(),
            [
                (BAR, Edge::Bottom, 44., vec!["low".to_owned()]),
                (DOCK, Edge::Left, 90., vec!["new".to_owned()]),
            ]
        );
        // The side stops below the band the bar keeps at the top, and above the one of the new bar.
        assert_eq!(drafts[1].insets, (44., 44.));
        assert_eq!(drafts[1].monitor, "primary");
    }

    #[test]
    fn a_dock_that_reserves_its_edge_shortens_the_sides_like_a_bar() {
        let model = model_with(json!({
            "surface": [
                { "type": "dock", "name": "low", "edge": "bottom", "reserves_space": true,
                  "thickness": 80 },
            ]
        }));
        let sides_of = free_places(&model, DOCK, &[]);
        let left = sides_of
            .iter()
            .find(|band| band.edge == Edge::Left)
            .expect("a free left edge");
        assert_eq!(left.insets, (0., 80.));
    }

    // --- Rows that write more than one key -------------------------------------------

    fn visibility_at(config: &Value, target: &Target) -> Field {
        field_in(&registry(), &schema(), config, target, objects::VISIBILITY).expect("Visibility")
    }

    #[test]
    fn visibility_writes_both_switches_in_each_position() {
        let (registry, schema) = (registry(), schema());
        let base = config();
        let side = Target::Instance(DOCK, "side-dock".to_owned());
        let switches = |config: &Value| {
            let dock = &config["surface"][2];
            (dock.get("on_top").cloned(), dock.get("auto_hide").cloned())
        };
        let mut draft = base.clone();
        let choose = |draft: &mut Value, position: Option<&str>| {
            assert!(write_row(
                &registry,
                &schema,
                draft,
                &base,
                &side,
                objects::VISIBILITY,
                position.map(Value::from),
            ));
        };
        // The type hides its Docks: Always on top turns hiding off, and on top is the default.
        choose(&mut draft, Some(objects::VISIBILITY_ALWAYS));
        assert_eq!(switches(&draft), (None, Some(json!(false))));
        assert_eq!(
            visibility_at(&draft, &side).effective_text(),
            objects::VISIBILITY_ALWAYS
        );
        // Windows can cover: under the windows, hiding off.
        choose(&mut draft, Some(objects::VISIBILITY_COVER));
        assert_eq!(switches(&draft), (Some(json!(false)), Some(json!(false))));
        assert_eq!(
            visibility_at(&draft, &side).effective_text(),
            objects::VISIBILITY_COVER
        );
        // Auto-hide is what the type says: hiding inherits again; `on_top` stays, the position the
        // Dock goes back to.
        choose(&mut draft, Some(objects::VISIBILITY_AUTO_HIDE));
        assert_eq!(switches(&draft), (Some(json!(false)), None));
        assert_eq!(
            visibility_at(&draft, &side).effective_text(),
            objects::VISIBILITY_AUTO_HIDE
        );
        // The reservation is no business of Visibility's.
        assert_eq!(draft["surface"][2].get("reserves_space"), None);
        // Reset clears both switches.
        choose(&mut draft, None);
        assert_eq!(switches(&draft), (None, None));
        assert_eq!(visibility_at(&draft, &side).explicit, None);
        assert_eq!(draft, base, "back to the saved draft");
    }

    #[test]
    fn visibility_of_all_docks_writes_the_type_defaults() {
        let (registry, schema) = (registry(), schema());
        let base = config();
        let all = Target::TypeDefaults(DOCK);
        let mut draft = base.clone();
        write_row(
            &registry,
            &schema,
            &mut draft,
            &base,
            &all,
            objects::VISIBILITY,
            Some(json!(objects::VISIBILITY_COVER)),
        );
        assert_eq!(draft["defaults"]["dock"]["on_top"], json!(false));
        // `auto_hide = false` is the product constant: the key goes.
        assert_eq!(draft["defaults"]["dock"].get("auto_hide"), None);
        // An instance that sets neither switch follows its type.
        let side = Target::Instance(DOCK, "side-dock".to_owned());
        let inherited = visibility_at(&draft, &side);
        assert_eq!(inherited.explicit, None);
        assert_eq!(inherited.effective_text(), objects::VISIBILITY_COVER);
    }

    #[test]
    fn visibility_brought_back_to_the_saved_position_restores_the_saved_keys() {
        let (registry, schema) = (registry(), schema());
        let mut base = config();
        // Saved: both switches written on the instance, one of them redundant.
        base["surface"][2]["on_top"] = json!(true);
        base["surface"][2]["auto_hide"] = json!(false);
        let side = Target::Instance(DOCK, "side-dock".to_owned());
        let mut draft = base.clone();
        for position in [
            objects::VISIBILITY_COVER,
            objects::VISIBILITY_AUTO_HIDE,
            objects::VISIBILITY_ALWAYS,
        ] {
            write_row(
                &registry,
                &schema,
                &mut draft,
                &base,
                &side,
                objects::VISIBILITY,
                Some(json!(position)),
            );
        }
        assert_eq!(draft, base, "Undo leaves no unsaved change");
    }

    #[test]
    fn the_rows_of_a_dock_place_it_the_way_visibility_says() {
        let mut config = config();
        config["surface"][2]["auto_hide"] = json!(false);
        config["surface"][2]["on_top"] = json!(false);
        config["surface"][2]["reserves_space"] = json!(true);
        let model = model_with(config);
        let fields = model.option_fields(&Target::Instance(DOCK, "side-dock".to_owned()));
        let effective = |key: &str| {
            fields
                .iter()
                .find(|field| field.key == key)
                .map(Field::effective_text)
                .unwrap_or_else(|| panic!("{key} is a field"))
        };
        // Under the windows, and reserving its strip all the same.
        assert_eq!(effective(objects::VISIBILITY), objects::VISIBILITY_COVER);
        assert_eq!(effective(objects::RESERVES_SPACE), "true");
    }

    #[test]
    fn a_bar_s_reserve_follows_its_thickness_until_set_apart() {
        let (registry, schema) = (registry(), schema());
        let base = config();
        let top = Target::Instance(BAR, "top".to_owned());
        let value = |config: &Value, key: &str| {
            field_in(&registry, &schema, config, &top, key)
                .and_then(|field| field.effective().and_then(Value::as_f64))
        };
        let mut draft = base.clone();
        let thickness = |draft: &mut Value, to: Option<Value>| {
            assert!(write_row(
                &registry,
                &schema,
                draft,
                &base,
                &top,
                "thickness",
                to
            ));
        };
        // The reserve follows: one gesture moves both.
        thickness(&mut draft, Some(json!(60)));
        assert_eq!(value(&draft, "thickness"), Some(60.));
        assert_eq!(value(&draft, "reserved"), Some(60.));
        // Back to the saved thickness: the reserve comes back too, nothing is left unsaved.
        thickness(&mut draft, None);
        assert_eq!(draft, base);
        // Set apart, the reserve leaves the bar as thick as it was (with no thickness written the
        // bar fills its band: the thickness it showed is written)…
        let reserve = |draft: &mut Value, to: Option<Value>| {
            write_row(&registry, &schema, draft, &base, &top, "reserved", to)
        };
        assert!(reserve(&mut draft, Some(json!(30))));
        assert_eq!(value(&draft, "thickness"), Some(44.));
        assert_eq!(value(&draft, "reserved"), Some(30.));
        // …and stays where the user put it.
        thickness(&mut draft, Some(json!(50)));
        assert_eq!(value(&draft, "thickness"), Some(50.));
        assert_eq!(value(&draft, "reserved"), Some(30.));
        // Undone in turn, the two come back to the saved state.
        thickness(&mut draft, Some(json!(44)));
        assert!(reserve(&mut draft, None));
        assert_eq!(draft, base, "no unsaved change is left");
        // The same for all bars: the type's reserve follows the type's thickness.
        let mut all = base.clone();
        write_row(
            &registry,
            &schema,
            &mut all,
            &base,
            &Target::TypeDefaults(BAR),
            "thickness",
            Some(json!(36)),
        );
        assert_eq!(all["defaults"]["bar"]["thickness"].as_f64(), Some(36.));
        assert_eq!(all["defaults"]["bar"]["reserved"].as_f64(), Some(36.));
        assert_eq!(
            value(&all, "reserved"),
            Some(36.),
            "the instance inherits both"
        );
    }

    #[test]
    fn turning_the_launcher_on_offers_a_shortcut_only_when_none_is_set() {
        assert_eq!(launcher_shortcut_to_offer(""), Some("Ctrl+Alt+Space"));
        assert_eq!(launcher_shortcut_to_offer("  "), Some(LAUNCHER_SHORTCUT));
        // A shortcut of the user's is never replaced: off then on keeps it.
        assert_eq!(launcher_shortcut_to_offer("Ctrl+Shift+K"), None);
        assert_eq!(
            launcher_press_sentence("Ctrl+Alt+Space"),
            "Press Ctrl+Alt+Space to open it"
        );
        assert!(launcher_is_off(&json!({})));
        assert!(launcher_is_off(
            &json!({ "launcher": { "enabled": false } })
        ));
        assert!(!launcher_is_off(
            &json!({ "launcher": { "enabled": true } })
        ));
    }
}
