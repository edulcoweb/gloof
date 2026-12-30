//! `Add a module` (the sheet in the editor chosen on 20 Nov 2026): what the list offers and
//! what the detail of a module says, as plain data the view paints.
//!
//! ```text
//! Add a module                                 ×
//! [Search modules                          ]
//! Windows
//!   ▣ Start          Opens the Start menu…    ›
//!   ▣ Active window  Icon and title…   Only on a bar
//! Time and info
//!   ▣ Date & time    Local date and time…   On Top bar   ›
//! ```
//!
//! - Every module of the catalog is a row, grouped by its [`Family`] (the registry has no grouping
//!   of its own: the families are the mockup's, in a small table here). An installed module is not
//!   offered: the GPUI host cannot run it.
//! - A module already on the object the page is about says so (`On Top bar`) and stays addable. A
//!   module that object refuses is greyed with its reason ([`refusal`]): `Only on a bar`, `Only on a
//!   dock`, `Already on Dock` for a module placed once only (the applications of a Dock, the active
//!   window).
//! - The detail places the module at the end of a zone of one object ([`Destination`]): the object
//!   of the page first, then the other Bars and Docks; on a Bar the zone is chosen (`End` first), on a
//!   Dock it is the one of its applications.

use serde_json::Value;

use crate::catalog::ModuleLibrary;
use crate::config_schema::ConfigSchema;
use crate::nav::{ObjectKind, object_instances};
use crate::objects::{self, Zone};

/// A family of modules: the titles of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Family {
    Windows,
    TimeAndInfo,
    SystemAndSound,
    /// What arranges a Bar or a Dock rather than tells something: separator, spacer, text, Gloofy.
    Layout,
}

impl Family {
    /// In the order of the list.
    pub const ALL: [Family; 4] = [
        Family::Windows,
        Family::TimeAndInfo,
        Family::SystemAndSound,
        Family::Layout,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Windows => "Windows",
            Self::TimeAndInfo => "Time and info",
            Self::SystemAndSound => "System and sound",
            Self::Layout => "Layout",
        }
    }
}

/// The family of a module type. A type this table does not know is `Layout`'s neighbour at the end of
/// the list rather than lost: it goes with `Layout`.
pub fn family_of(module_type: &str) -> Family {
    match module_type {
        "start" | "applications" | "active_window" | "systray" | "notifications"
        | "system_menu" | "windows_update" => Family::Windows,
        "datetime" | "weather" | "media" | "language" | "scratchpad" => Family::TimeAndInfo,
        "cpu" | "ram" | "gpu" | "disk" | "net" | "bat" | "vol" | "mic" | "bluetooth"
        | "brightness" | "privacy" => Family::SystemAndSound,
        _ => Family::Layout,
    }
}

/// Whether a click on the module opens a popup of gloof: `Some(true)` for the modules with a Flyout
/// (the `system.module_detail` ones), the System menu and the notifications
/// (their panel); `Some(false)` for what only arranges; `None` where the table does not say (the
/// Start button opens Windows' own menu, the applications their own lists).
pub fn has_popup(module_type: &str) -> Option<bool> {
    match module_type {
        "cpu" | "ram" | "net" | "disk" | "vol" | "media" | "windows_update" | "privacy"
        | "language" | "mic" | "gpu" | "bluetooth" | "brightness" | "weather" | "datetime"
        | "system_menu" | "notifications" => Some(true),
        "separator" | "spacer" | "label" | "active_window" => Some(false),
        _ => None,
    }
}

/// The words of the `Popup` fact of the detail.
pub fn popup_text(module_type: &str) -> Option<&'static str> {
    has_popup(module_type).map(|popup| if popup { "Opens on a click" } else { "None" })
}

/// A module placed once only on an object of `kind`.
fn once_only(kind: ObjectKind, module_type: &str) -> bool {
    module_type == "active_window" || (module_type == "applications" && kind == ObjectKind::Dock)
}

/// Whether the object holds a module of the type, in any zone, standby included.
fn holds(config: &Value, kind: ObjectKind, name: &str, module_type: &str) -> bool {
    Zone::ALL.into_iter().any(|zone| {
        objects::occurrences(config, kind, name, zone)
            .iter()
            .any(|occurrence| occurrence.module_type == module_type)
    })
}

/// Why the object `name` of `kind` (`title`, as the editor names it) does not take a new module of
/// `module_type`: `None` when it does ([`objects::addable_modules`]).
pub fn refusal(
    schema: &ConfigSchema,
    config: &Value,
    kind: ObjectKind,
    name: &str,
    title: &str,
    module_type: &str,
) -> Option<String> {
    let applies = schema
        .module_definition(module_type)
        .map(|module| {
            module
                .applies_to
                .split(',')
                .any(|part| part == kind.type_key())
        })
        .unwrap_or(false);
    if !applies {
        return Some(
            match kind {
                ObjectKind::Dock => "Only on a bar",
                ObjectKind::StatusBar => "Only on a dock",
            }
            .to_owned(),
        );
    }
    (once_only(kind, module_type) && holds(config, kind, name, module_type))
        .then(|| format!("Already on {title}"))
}

/// A Bar or a Dock a module can be placed on, by its displayed name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickerObject {
    pub kind: ObjectKind,
    pub name: String,
    /// `Top bar`, as the editor names it.
    pub title: String,
}

/// A row of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickerRow {
    pub module_type: String,
    pub label: String,
    pub description: Option<String>,
    pub family: Family,
    /// The objects it is on: only the page's own when the sheet is an object's, every one else.
    pub on: Vec<String>,
    /// Why it cannot be placed: the page's object refuses it, or, on the sheet of no object, every
    /// object does. A refused row is greyed and does not open.
    pub refusal: Option<String>,
}

impl PickerRow {
    /// `On Top bar`, `On Top bar and Dock`: `None` when it is on none.
    pub fn on_text(&self) -> Option<String> {
        match self.on.as_slice() {
            [] => None,
            [one] => Some(format!("On {one}")),
            [rest @ .., last] => Some(format!("On {} and {last}", rest.join(", "))),
        }
    }
}

/// What `Add a module` offers.
#[derive(Clone, Debug, PartialEq)]
pub struct Picker {
    /// The object of the page, when the sheet is one object's.
    pub page: Option<(ObjectKind, String)>,
    /// Every Bar and Dock, Status bars first, then Docks, each in configuration order.
    pub objects: Vec<PickerObject>,
    /// Every module of the catalog the host can run, family by family, in catalog order within one.
    pub rows: Vec<PickerRow>,
}

/// The list of `Add a module`. `page`: the object the sheet is opened on; `title` names an object
/// as the editor does (`Top bar`).
pub fn picker(
    schema: &ConfigSchema,
    installed: &ModuleLibrary,
    config: &Value,
    page: Option<(ObjectKind, &str)>,
    title: &dyn Fn(ObjectKind, &str) -> String,
) -> Picker {
    let objects: Vec<PickerObject> = [ObjectKind::StatusBar, ObjectKind::Dock]
        .into_iter()
        .flat_map(|kind| {
            object_instances(config, kind)
                .into_iter()
                .map(move |name| (kind, name))
        })
        .map(|(kind, name)| PickerObject {
            title: title(kind, &name),
            kind,
            name,
        })
        .collect();
    let page = page.filter(|(kind, name)| {
        objects
            .iter()
            .any(|object| object.kind == *kind && object.name == *name)
    });
    let mut rows: Vec<PickerRow> = objects::module_types(schema, None)
        .into_iter()
        .filter(|module| installed.installed(&module.type_name).is_none())
        .map(|module| {
            let module_type = module.type_name.as_str();
            let (on, refusal) = match page {
                Some((kind, name)) => {
                    let own = title(kind, name);
                    (
                        holds(config, kind, name, module_type)
                            .then(|| own.clone())
                            .into_iter()
                            .collect(),
                        refusal(schema, config, kind, name, &own, module_type),
                    )
                }
                None => {
                    let on = objects
                        .iter()
                        .filter(|object| holds(config, object.kind, &object.name, module_type))
                        .map(|object| object.title.clone())
                        .collect();
                    let refusals: Vec<Option<String>> = objects
                        .iter()
                        .map(|object| {
                            refusal(
                                schema,
                                config,
                                object.kind,
                                &object.name,
                                &object.title,
                                module_type,
                            )
                        })
                        .collect();
                    let refused = match refusals.iter().position(Option::is_none) {
                        Some(_) => None,
                        None => Some(
                            refusals
                                .into_iter()
                                .flatten()
                                .next()
                                .unwrap_or_else(|| "No bar or dock to put it on".to_owned()),
                        ),
                    };
                    (on, refused)
                }
            };
            PickerRow {
                module_type: module.type_name.clone(),
                label: module.label.clone(),
                description: module.description.clone(),
                family: family_of(module_type),
                on,
                refusal,
            }
        })
        .collect();
    // Family by family; `sort_by_key` is stable, so the catalog order stays within one.
    rows.sort_by_key(|row| row.family);
    Picker {
        page: page.map(|(kind, name)| (kind, name.to_owned())),
        objects,
        rows,
    }
}

impl Picker {
    /// The rows whose name, type, help or family hold every word of `query`, in the order of the list.
    pub fn kept(&self, query: &str) -> Vec<&PickerRow> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        self.rows
            .iter()
            .filter(|row| {
                let haystack = format!(
                    "{} {} {} {}",
                    row.label,
                    row.module_type.replace('_', " "),
                    row.description.as_deref().unwrap_or_default(),
                    row.family.label(),
                )
                .to_lowercase();
                words.iter().all(|word| haystack.contains(word.as_str()))
            })
            .collect()
    }

    /// The row of a module type.
    pub fn row(&self, module_type: &str) -> Option<&PickerRow> {
        self.rows.iter().find(|row| row.module_type == module_type)
    }

    /// The objects a module can go to, each with why it refuses it (`None`: it takes it): the
    /// object of the page first, then the others in their order.
    pub fn destinations(
        &self,
        schema: &ConfigSchema,
        config: &Value,
        module_type: &str,
    ) -> Vec<(PickerObject, Option<String>)> {
        let mut objects = self.objects.clone();
        if let Some((kind, name)) = &self.page
            && let Some(at) = objects
                .iter()
                .position(|object| object.kind == *kind && object.name == *name)
        {
            let own = objects.remove(at);
            objects.insert(0, own);
        }
        objects
            .into_iter()
            .map(|object| {
                let refused = refusal(
                    schema,
                    config,
                    object.kind,
                    &object.name,
                    &object.title,
                    module_type,
                );
                (object, refused)
            })
            .collect()
    }
}

/// The zones a module can be placed in on `kind` from the detail, in the order of the segmented
/// control: the three of a Bar; none on a Dock, where it goes after the applications.
pub fn zones_for(kind: ObjectKind) -> &'static [Zone] {
    match kind {
        ObjectKind::StatusBar => &Zone::ALL,
        ObjectKind::Dock => &[],
    }
}

/// The zone the detail proposes on a Bar: the end (the mockup validated on 20 Nov 2026).
pub const BAR_ZONE: Zone = Zone::End;

/// The zone a module placed on the Dock `name` goes to: the one of its applications, else the
/// center ([`crate::options::default_zone`]).
pub fn dock_zone(config: &Value, name: &str) -> Zone {
    Zone::ALL
        .into_iter()
        .find(|zone| {
            objects::occurrences(config, ObjectKind::Dock, name, *zone)
                .iter()
                .any(|occurrence| occurrence.module_type == "applications")
        })
        .unwrap_or_else(|| crate::options::default_zone(ObjectKind::Dock, ""))
}

/// Where `Place on …` puts a module: the end of a zone of an object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Destination {
    pub kind: ObjectKind,
    pub name: String,
    pub zone: Zone,
    /// The rank it takes: the length of the zone.
    pub index: usize,
    /// The label of the module it comes after, `None` when the zone is empty.
    pub after: Option<String>,
    /// That module is the applications.
    pub after_applications: bool,
}

impl Destination {
    /// The end of `zone` of the object (on a Dock, the zone of its applications whatever is asked).
    /// `label_of` names a module type.
    pub fn at_end(
        config: &Value,
        kind: ObjectKind,
        name: &str,
        zone: Zone,
        label_of: &dyn Fn(&str) -> String,
    ) -> Self {
        let zone = match kind {
            ObjectKind::StatusBar => zone,
            ObjectKind::Dock => dock_zone(config, name),
        };
        let held = objects::occurrences(config, kind, name, zone);
        let last = held.last();
        Self {
            kind,
            name: name.to_owned(),
            zone,
            index: held.len(),
            after: last.map(|occurrence| label_of(&occurrence.module_type)),
            after_applications: last
                .is_some_and(|occurrence| occurrence.module_type == "applications"),
        }
    }

    /// The line under the choices: where the module will stand.
    pub fn line(&self) -> String {
        match (self.kind, &self.after) {
            (ObjectKind::Dock, _) if self.after_applications => {
                "After the applications.".to_owned()
            }
            (ObjectKind::Dock, Some(after)) => format!("At the end, after {after}."),
            (ObjectKind::Dock, None) => "Alone for now.".to_owned(),
            (ObjectKind::StatusBar, Some(after)) => {
                format!("At the end of the zone, after {after}.")
            }
            (ObjectKind::StatusBar, None) => "Alone in the zone for now.".to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::state::SettingsModel;

    fn model_with(config: Value) -> SettingsModel {
        let mut model = SettingsModel::new();
        model
            .adopt_snapshot(&crate::Snapshot {
                revision: "r".into(),
                config,
                registry: loof_registry::Registry.to_json(),
                appearance: json!({ "available": false }),
                effects: json!({ "available": false }),
            })
            .expect("the snapshot");
        model
    }

    fn desktop() -> Value {
        json!({ "surface": [
            { "type": "bar", "name": "top", "monitor": "1",
              "start": [], "center": ["active_window"], "end": ["datetime"] },
            { "type": "dock", "name": "main", "monitor": "1",
              "start": [], "center": ["applications"], "end": [] }
        ]})
    }

    fn title(kind: ObjectKind, name: &str) -> String {
        match (kind, name) {
            (ObjectKind::StatusBar, "top") => "Top bar".to_owned(),
            (ObjectKind::Dock, "main") => "Dock".to_owned(),
            _ => kind.title(name),
        }
    }

    fn picker_of(model: &SettingsModel, page: Option<(ObjectKind, &str)>) -> Picker {
        picker(
            model.config_schema(),
            model.modules(),
            model.config().draft(),
            page,
            &title,
        )
    }

    #[test]
    fn the_rows_go_family_by_family_and_keep_the_catalog_order_within_one() {
        let model = model_with(desktop());
        let picker = picker_of(&model, Some((ObjectKind::StatusBar, "top")));
        let families: Vec<Family> = picker.rows.iter().map(|row| row.family).collect();
        let mut sorted = families.clone();
        sorted.sort();
        assert_eq!(families, sorted);
        assert_eq!(family_of("cpu"), Family::SystemAndSound);
        assert_eq!(family_of("datetime"), Family::TimeAndInfo);
        assert_eq!(family_of("start"), Family::Windows);
        assert_eq!(family_of("separator"), Family::Layout);
        assert_eq!(family_of("a_future_module"), Family::Layout);
        // The catalog's order inside a family: CPU comes before Memory as the registry lists them.
        let system: Vec<&str> = picker
            .rows
            .iter()
            .filter(|row| row.family == Family::SystemAndSound)
            .map(|row| row.module_type.as_str())
            .collect();
        let catalog: Vec<String> = objects::module_types(model.config_schema(), None)
            .into_iter()
            .filter(|module| family_of(&module.type_name) == Family::SystemAndSound)
            .map(|module| module.type_name.clone())
            .collect();
        assert_eq!(system, catalog);
    }

    #[test]
    fn a_module_on_the_object_says_so_and_stays_addable() {
        let model = model_with(desktop());
        let picker = picker_of(&model, Some((ObjectKind::StatusBar, "top")));
        let clock = picker.row("datetime").expect("the clock");
        assert_eq!(clock.on_text().as_deref(), Some("On Top bar"));
        assert_eq!(clock.refusal, None);
        let cpu = picker.row("cpu").expect("the CPU");
        assert_eq!(cpu.on_text(), None);
        assert_eq!(cpu.refusal, None);
    }

    #[test]
    fn what_the_object_refuses_is_greyed_with_its_reason() {
        let model = model_with(desktop());
        let dock = picker_of(&model, Some((ObjectKind::Dock, "main")));
        assert_eq!(
            dock.row("cpu")
                .and_then(|row| row.refusal.clone())
                .as_deref(),
            Some("Only on a bar")
        );
        // The Dock has its applications: once only.
        let applications = dock.row("applications").expect("the applications");
        assert_eq!(applications.refusal.as_deref(), Some("Already on Dock"));
        assert_eq!(applications.on_text().as_deref(), Some("On Dock"));
        // A Bar takes the applications more than once; it holds its active window once only.
        let bar = picker_of(&model, Some((ObjectKind::StatusBar, "top")));
        assert_eq!(
            bar.row("applications").and_then(|row| row.refusal.clone()),
            None
        );
        assert_eq!(
            bar.row("active_window")
                .and_then(|row| row.refusal.clone())
                .as_deref(),
            Some("Already on Top bar")
        );
    }

    #[test]
    fn on_no_object_a_row_is_refused_only_when_every_object_refuses_it() {
        let model = model_with(desktop());
        let picker = picker_of(&model, None);
        assert_eq!(picker.page, None);
        // The CPU: the Dock refuses it, the Bar takes it.
        assert_eq!(picker.row("cpu").and_then(|row| row.refusal.clone()), None);
        // The active window: the Bar has it, the Dock refuses it.
        assert_eq!(
            picker
                .row("active_window")
                .and_then(|row| row.refusal.clone())
                .as_deref(),
            Some("Already on Top bar")
        );
        assert_eq!(
            picker
                .row("applications")
                .and_then(PickerRow::on_text)
                .as_deref(),
            Some("On Dock")
        );
        let none = model_with(json!({ "surface": [] }));
        let empty = picker_of(&none, None);
        assert_eq!(
            empty
                .row("cpu")
                .and_then(|row| row.refusal.clone())
                .as_deref(),
            Some("No bar or dock to put it on")
        );
    }

    #[test]
    fn the_search_holds_every_word_in_the_name_the_type_the_help_or_the_family() {
        let model = model_with(desktop());
        let picker = picker_of(&model, Some((ObjectKind::StatusBar, "top")));
        let types = |query: &str| -> Vec<String> {
            picker
                .kept(query)
                .into_iter()
                .map(|row| row.module_type.clone())
                .collect()
        };
        assert_eq!(types("").len(), picker.rows.len());
        assert!(types("cpu").contains(&"cpu".to_owned()));
        assert!(types("system and sound").contains(&"vol".to_owned()));
        assert!(types("active window").contains(&"active_window".to_owned()));
        assert!(types("zzzz nothing").is_empty());
    }

    #[test]
    fn the_destinations_start_with_the_object_of_the_page() {
        let model = model_with(desktop());
        let picker = picker_of(&model, Some((ObjectKind::Dock, "main")));
        let config = model.config().draft();
        let to: Vec<(String, Option<String>)> = picker
            .destinations(model.config_schema(), config, "cpu")
            .into_iter()
            .map(|(object, refused)| (object.title, refused))
            .collect();
        assert_eq!(
            to,
            [
                ("Dock".to_owned(), Some("Only on a bar".to_owned())),
                ("Top bar".to_owned(), None)
            ]
        );
    }

    #[test]
    fn a_module_goes_to_the_end_of_its_zone_and_after_the_applications_on_a_dock() {
        let model = model_with(desktop());
        let config = model.config().draft();
        let label = |module_type: &str| match module_type {
            "datetime" => "Date & time".to_owned(),
            other => other.to_owned(),
        };
        let end = Destination::at_end(config, ObjectKind::StatusBar, "top", Zone::End, &label);
        assert_eq!((end.zone, end.index), (Zone::End, 1));
        assert_eq!(end.line(), "At the end of the zone, after Date & time.");
        let start = Destination::at_end(config, ObjectKind::StatusBar, "top", Zone::Start, &label);
        assert_eq!(
            (start.index, start.line().as_str()),
            (0, "Alone in the zone for now.")
        );
        // On a Dock the zone is the one of the applications, whatever is asked.
        let dock = Destination::at_end(config, ObjectKind::Dock, "main", Zone::End, &label);
        assert_eq!((dock.zone, dock.index), (Zone::Center, 1));
        assert_eq!(dock.line(), "After the applications.");
        assert!(zones_for(ObjectKind::Dock).is_empty());
        assert_eq!(zones_for(ObjectKind::StatusBar), Zone::ALL);
    }

    #[test]
    fn the_popup_fact_is_said_only_where_it_is_known() {
        assert_eq!(popup_text("cpu"), Some("Opens on a click"));
        assert_eq!(popup_text("separator"), Some("None"));
        assert_eq!(popup_text("start"), None);
    }
}
