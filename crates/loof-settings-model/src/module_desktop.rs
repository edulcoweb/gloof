//! `On desktop`, the second section of the page of a module type: where
//! the module is placed and what each place keeps of its own.
//!
//! ```text
//! v On desktop
//!     All docks        ● Window counter: Dots
//!     main_dock        Same as all docks
//!     dock-right      ● Open window: Off     ● Window counter: Number
//!     All bars         Same as defaults
//!     Top bar          Same as all bars
//! ```
//!
//! Each line is a place: `All docks` or `All bars` (the level `defaults.<kind>.modules.<type>`, for the
//! kinds that can hold the module), then each object where the module is placed. A place that follows
//! says so in plain words (`Same as defaults`), which is a state and never a link. A place that does not
//! lists its **deviations**: one per option whose value is set there, with the full dot of the mark of
//! inheritance and its bubble ([`crate::inherit_mark`]). The name of the place leads to the
//! page of the module there, with or without a deviation ([`DesktopPlace::open`]).
//!
//! A module placed several times in one object is one place per placed module; the object's
//! name then carries the module's place in it (`main_dock · Center · 2 of 3`).
//!
//! # Theme deviations
//!
//! A [`Deviation`] is the label of the setting, its value as the page says it, the note of its mark and
//! where it is written. After the options of the configuration come the deviations of the Theme:
//! the variations of the module in its object (`dock.modules.datetime.icon`) that the Theme sets
//! for all the Docks or all the Bars (falling back to the module's default), and those the own
//! appearance of an object sets (falling back to the value of all the Docks). They carry
//! [`Deviation::theme`], which says where a removal goes.
//!
//! # Cost
//!
//! [`SettingsModel::module_desktop`] reads the options of every place where the module stands (a handful
//! of objects, a few dozen options each): the same work as the page of one placed module, once per place.

use crate::carve::{Object, Selection, registry_module_segment};
use crate::inherit_mark::{Holder, InheritMark, MarkAct, MarkAction, own_note};
use crate::nav::ObjectKind;
use crate::object_page::{module_place_line, page_label};
use crate::objects::{self, Zone};
use crate::options::Target;
use crate::state::SettingsModel;

/// Which place of the desktop a line is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlaceOf {
    /// All the Docks or all the Bars: `defaults.<kind>.modules.<type>`.
    All(ObjectKind),
    /// A module placed in an object.
    Placed {
        kind: ObjectKind,
        name: String,
        zone: Zone,
        index: usize,
    },
}

/// One option whose value is set at a place.
#[derive(Clone, Debug, PartialEq)]
pub struct Deviation {
    /// The key of the option (`window_counter`): what its row is on the page, and what a removal writes.
    pub key: String,
    /// The label of the setting, as its row reads it on the page.
    pub label: String,
    /// Its value there, as the row says it (`Dots`, `Off`, `96 px`).
    pub value: String,
    /// Where the value is written: removing the deviation writes `None` there
    /// ([`SettingsModel::write_option`]).
    pub target: Target,
    /// The dot and its bubble: why the value is there, the value it would take otherwise, and the
    /// actions `Reset to …` ([`MarkAct::UseParent`]) and `Open in …`.
    pub mark: InheritMark,
    /// `Some` for a deviation of the Theme: `key` is then the variation of the module
    /// in its object (`dock.modules.datetime.icon`), and a removal goes through
    /// [`SettingsModel::remove_theme_deviation`] instead of writing `target`.
    pub theme: Option<ThemeAt>,
}

/// Where a Theme deviation is written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThemeAt {
    /// The Theme itself: the look of the module in all the Docks or all the Bars.
    All,
    /// The own appearance of an object: the look of the module in that one.
    Layer(Holder),
}

/// A line of `On desktop`.
#[derive(Clone, Debug, PartialEq)]
pub struct DesktopPlace {
    pub of: PlaceOf,
    /// What the line is called: `All docks`, `main_dock`, or `main_dock · Center · 2 of 3`.
    pub title: String,
    /// What the line says when nothing is set there (a state, not a link): `Same as defaults` for all of
    /// a kind, `Same as all docks` for an object.
    pub same_as: String,
    pub deviations: Vec<Deviation>,
    /// Where the name leads: the page of the module at this place (this module only for a placed one;
    /// for `All docks` / `All bars`, a placed module of that kind, on the scope `All`). `None` for a
    /// kind where the module is not placed anywhere.
    pub open: Option<Selection>,
}

/// A line of `Modules` on the page of the Docks or of the Bars: a module type placed in at
/// least one object of the kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KindModule {
    pub module_type: String,
    /// The name of the module (`Applications`).
    pub label: String,
    /// The objects where it is placed, as their page names them, in the order of the column.
    pub places: Vec<String>,
    /// The page of the module in all the objects of the kind: a placed module of the kind, which the
    /// selection edits for all of them ([`Selection::in_all_of`]).
    pub open: Selection,
}

impl SettingsModel {
    /// The module types placed in at least one object of `kind`, by name: what `Docks › Modules`
    /// lists. A type placed nowhere in the kind is not listed.
    pub fn kind_modules(&self, kind: ObjectKind) -> Vec<KindModule> {
        let config = self.config().draft();
        let mut found: Vec<KindModule> = Vec::new();
        for name in self.instance_names_of(kind) {
            let title = self.object_title(kind, &name);
            for zone in Zone::ALL {
                for occurrence in objects::occurrences(config, kind, &name, zone) {
                    match found
                        .iter_mut()
                        .find(|module| module.module_type == occurrence.module_type)
                    {
                        Some(module) => {
                            if !module.places.contains(&title) {
                                module.places.push(title.clone());
                            }
                        }
                        None => found.push(KindModule {
                            label: self.module_label_of(&occurrence.module_type),
                            places: vec![title.clone()],
                            open: Selection::new(Object::module(
                                kind,
                                name.clone(),
                                zone,
                                occurrence.index,
                                occurrence.module_type.clone(),
                            ))
                            .with_scope(crate::options::Scope::All),
                            module_type: occurrence.module_type,
                        }),
                    }
                }
            }
        }
        found.sort_by_key(|module| module.label.to_lowercase());
        found
    }

    /// The places of the module type `module_type` on the desktop, in order: for each kind that can
    /// hold it (the Docks, then the Bars), the line of all of that kind, then each object where the
    /// module is placed, one line per placed module. A place with no deviation is listed all the same.
    pub fn module_desktop(&self, module_type: &str) -> Vec<DesktopPlace> {
        let config = self.config().draft();
        let label = self.module_label_of(module_type);
        let applies_to = self
            .config_schema()
            .module_definition(module_type)
            .map(|module| module.applies_to.clone());
        let mut places = Vec::new();
        for kind in [ObjectKind::Dock, ObjectKind::StatusBar] {
            // The objects of the kind where the module stands, with each placed module.
            let mut placed: Vec<(String, Vec<(Zone, objects::Occurrence)>)> = Vec::new();
            for name in self.instance_names_of(kind) {
                let held: Vec<(Zone, objects::Occurrence)> = Zone::ALL
                    .iter()
                    .flat_map(|zone| {
                        objects::occurrences(config, kind, &name, *zone)
                            .into_iter()
                            .filter(|occurrence| occurrence.module_type == module_type)
                            .map(move |occurrence| (*zone, occurrence))
                    })
                    .collect();
                if !held.is_empty() {
                    placed.push((name, held));
                }
            }
            let can_hold = applies_to
                .as_deref()
                .is_none_or(|kinds| kinds.split(',').any(|part| part == kind.type_key()));
            if !can_hold && placed.is_empty() {
                continue;
            }
            let all = kind.all_words().to_lowercase();
            let first = placed.first().and_then(|(name, held)| {
                held.first().map(|(zone, occurrence)| {
                    Selection::new(Object::module(
                        kind,
                        name.clone(),
                        *zone,
                        occurrence.index,
                        module_type,
                    ))
                    .with_scope(crate::options::Scope::All)
                })
            });
            let mut kind_deviations: Vec<Deviation> = objects::kind_module_fields(
                self.registry(),
                self.config_schema(),
                config,
                module_type,
                kind,
            )
            .into_iter()
            .filter(|field| field.differs_from_inherited())
            .map(|field| {
                let own = own_note(
                    &format!("{label} in {all}"),
                    crate::inherit_mark::GLOOF_DEFAULT,
                    field
                        .inherited
                        .as_ref()
                        .map(|value| field.display(value))
                        .as_deref(),
                );
                Deviation {
                    value: field
                        .explicit
                        .as_ref()
                        .map(|value| field.display(value))
                        .unwrap_or_default(),
                    label: page_label(&field.label),
                    target: Target::KindModuleDefaults {
                        kind,
                        module_type: module_type.to_owned(),
                    },
                    // `Open in all docks` leads to a placed module of the kind: with none, no action.
                    mark: with_open(
                        own,
                        first
                            .is_some()
                            .then(|| (format!("Open in {all}"), MarkAct::OpenInAll(kind))),
                    ),
                    key: field.key,
                    theme: None,
                }
            })
            .collect();
            let target = Target::KindModuleDefaults {
                kind,
                module_type: module_type.to_owned(),
            };
            kind_deviations.extend(
                self.theme_deviations(
                    module_type,
                    kind,
                    &ThemeAt::All,
                    &target,
                    &format!("{label} in {all}"),
                    crate::inherit_mark::GLOOF_DEFAULT,
                    first
                        .is_some()
                        .then(|| (format!("Open in {all}"), MarkAct::OpenInAll(kind))),
                ),
            );
            places.push(DesktopPlace {
                of: PlaceOf::All(kind),
                title: kind.all_words(),
                same_as: "Same as defaults".to_owned(),
                deviations: kind_deviations,
                open: first,
            });
            for (name, held) in &placed {
                let title = self.object_title(kind, name);
                let several = held.len() > 1;
                for (zone, occurrence) in held {
                    let line = if several {
                        module_place_line(config, kind, name, &title, *zone, occurrence.index)
                    } else {
                        title.clone()
                    };
                    let target = Target::Occurrence {
                        kind,
                        name: name.clone(),
                        zone: *zone,
                        index: occurrence.index,
                    };
                    let holder = Holder {
                        kind,
                        name: name.clone(),
                    };
                    let mut deviations: Vec<Deviation> = objects::module_fields(
                        self.registry(),
                        self.config_schema(),
                        config,
                        module_type,
                        Some(&occurrence.options),
                        Some(kind),
                    )
                    .into_iter()
                    .filter(|field| field.differs_from_inherited())
                    .map(|field| {
                        let own = own_note(
                            &format!("{label} in {line}"),
                            &all,
                            field
                                .inherited
                                .as_ref()
                                .map(|value| field.display(value))
                                .as_deref(),
                        );
                        Deviation {
                            value: field
                                .explicit
                                .as_ref()
                                .map(|value| field.display(value))
                                .unwrap_or_default(),
                            label: page_label(&field.label),
                            target: target.clone(),
                            mark: with_open(
                                own,
                                Some((format!("Open in {line}"), MarkAct::OpenIn(holder.clone()))),
                            ),
                            key: field.key,
                            theme: None,
                        }
                    })
                    .collect();
                    deviations.extend(self.theme_deviations(
                        module_type,
                        kind,
                        &ThemeAt::Layer(holder.clone()),
                        &target,
                        &format!("{label} in {line}"),
                        &all,
                        Some((format!("Open in {line}"), MarkAct::OpenIn(holder.clone()))),
                    ));
                    places.push(DesktopPlace {
                        of: PlaceOf::Placed {
                            kind,
                            name: name.clone(),
                            zone: *zone,
                            index: occurrence.index,
                        },
                        title: line,
                        same_as: format!("Same as {all}"),
                        deviations,
                        open: Some(
                            Selection::new(Object::module(
                                kind,
                                name.clone(),
                                *zone,
                                occurrence.index,
                                module_type,
                            ))
                            .designated(),
                        ),
                    });
                }
            }
        }
        places
    }

    /// The variations of the module `module_type` in the objects of `kind` that `at` sets: the keys
    /// of the Theme (`All`) or of the own appearance of an object (`Layer`) among
    /// `<kind>.modules.<type>.*`, in the order of the registry. `own_words` names the place in the
    /// note, `parent` what the key would follow, `open` the way to the row.
    #[allow(clippy::too_many_arguments)]
    fn theme_deviations(
        &self,
        module_type: &str,
        kind: ObjectKind,
        at: &ThemeAt,
        target: &Target,
        own_words: &str,
        parent: &str,
        open: Option<(String, MarkAct)>,
    ) -> Vec<Deviation> {
        let registry = self.registry();
        let held = match at {
            ThemeAt::All => self.theme().values(),
            ThemeAt::Layer(holder) => {
                let Some(layer) = self.own_layer(&crate::layer_mode::Host::new(
                    holder.kind,
                    holder.name.clone(),
                )) else {
                    return Vec::new();
                };
                self.layer_values(&layer)
            }
        };
        if held.is_empty() {
            return Vec::new();
        }
        let root = format!("modules.{}.", registry_module_segment(module_type));
        let stacked = self.look_input().stacked().clone();
        let text = |key: &str, raw: Option<&String>| {
            crate::updates::readable(registry, &stacked, key, raw).text
        };
        registry
            .params()
            .iter()
            .filter(|param| {
                param.object.as_deref() == Some(kind.theme_node())
                    && param
                        .generated_from
                        .as_deref()
                        .is_some_and(|from| from.starts_with(&root))
            })
            .filter_map(|param| {
                let raw = held.get(&param.id)?;
                let from = param.generated_from.as_deref()?;
                // What the key follows without it: the Theme's value of the variation in an object,
                // the module's default for all of the kind.
                let fallback = match at {
                    ThemeAt::All => text(from, self.theme().values().get(from)),
                    ThemeAt::Layer(_) => {
                        let theme = self.theme().values();
                        text(&param.id, theme.get(&param.id).or_else(|| theme.get(from)))
                    }
                };
                let mut own = own_note(own_words, parent, Some(&fallback));
                own.actions
                    .extend(open.clone().map(|(label, act)| MarkAction { label, act }));
                Some(Deviation {
                    key: param.id.clone(),
                    label: crate::theme_editor::look::row_label(registry, &param.id),
                    value: text(&param.id, Some(raw)),
                    target: target.clone(),
                    mark: InheritMark {
                        kind: crate::inherit_mark::MarkKind::Own,
                        notes: vec![own],
                    },
                    theme: Some(at.clone()),
                })
            })
            .collect()
    }

    /// `Reset to …` on a Theme deviation: the key leaves the Theme (`All`) or the own
    /// appearance of the object, as an unsaved change. In the Theme it is taken out whatever the Theme
    /// ships: a reset to what it ships would write the same value back where the shipped Theme is the
    /// one that sets the variation, and the line would never follow. `false` when
    /// nothing was removed.
    pub fn remove_theme_deviation(&mut self, at: &ThemeAt, key: &str) -> bool {
        match at {
            ThemeAt::All => {
                if self.open_base().is_err() || !self.theme().values().contains_key(key) {
                    return false;
                }
                let mut values = self.theme().values().clone();
                values.remove(key);
                self.theme_mut().set_values(values);
                true
            }
            ThemeAt::Layer(holder) => self.theme_make_use(holder, &[key.to_owned()]),
        }
    }
}

/// The note of a deviation, with `Open in …` after its first action when there is a place to open.
fn with_open(note: crate::inherit_mark::MarkNote, open: Option<(String, MarkAct)>) -> InheritMark {
    let mut note = note;
    note.actions
        .extend(open.map(|(label, act)| MarkAction { label, act }));
    InheritMark {
        kind: crate::inherit_mark::MarkKind::Own,
        notes: vec![note],
    }
}
