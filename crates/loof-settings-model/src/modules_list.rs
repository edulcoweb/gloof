//! The list of the modules, `Objects › Modules`: every module type of the
//! catalog, sorted by where it stands on the desktop. The calculation is plain data, so the page
//! only paints it.
//!
//! ```text
//! On desktop                          +     a type with a module on at least one object
//!   Applications   dock-right, main · 2 values changed
//! In standby                                     a type declared but never shown
//!   Weather        main
//! Not placed                                     the rest of the catalog
//!   Battery        Charge level and power state.
//! ```
//!
//! A type has one row, in one section: the objects it stands on say where, and a type that stands on
//! the desktop in one object and in standby in another is `On desktop`. A type without options
//! is listed like the others; only the filter hides one. The order is alphabetical in each section,
//! and the objects come Status bars first, then Docks, each in configuration order.
//!
//! Also here: the other modules of an instance, for the `▾` of a placed module ([`siblings_of`]).

use serde_json::Value;

use crate::carve::Object;
use crate::config_schema::ConfigSchema;
use crate::nav::{ObjectKind, object_instances};
use crate::objects::{self, Zone};
use crate::registry::Registry;

/// A module type of the catalog, as the list takes it in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogModule {
    /// The type in the configuration (`systray`).
    pub module_type: String,
    pub label: String,
    pub description: Option<String>,
    /// How many of the defaults of the type differ from the product's.
    pub changed: usize,
}

/// A module type in one of the sections.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedModule {
    pub module_type: String,
    pub label: String,
    pub description: Option<String>,
    pub changed: usize,
    /// The names of the objects it stands in: shown ones in `On desktop`, in standby ones in
    /// `In standby`, none in `Not placed`.
    pub objects: Vec<String>,
}

impl ListedModule {
    /// The objects, comma-separated: `dock-right, main`.
    pub fn objects_text(&self) -> String {
        self.objects.join(", ")
    }

    /// `1 value changed`, `3 values changed`; `None` when the defaults are the product's.
    pub fn changed_text(&self) -> Option<String> {
        match self.changed {
            0 => None,
            1 => Some("1 value changed".to_owned()),
            many => Some(format!("{many} values changed")),
        }
    }
}

/// The three sections of the page.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModulesList {
    /// `On desktop`: a module of the type is shown on at least one object.
    pub on_desktop: Vec<ListedModule>,
    /// `In standby`: the type is declared, and only in standby.
    pub in_standby: Vec<ListedModule>,
    /// `Not placed`: no object declares it.
    pub not_placed: Vec<ListedModule>,
}

impl ModulesList {
    /// Nothing in any section: the filter keeps no type.
    pub fn is_empty(&self) -> bool {
        self.on_desktop.is_empty() && self.in_standby.is_empty() && self.not_placed.is_empty()
    }
}

/// The module types of the catalog with the count of their changed defaults, by name: a list one
/// looks a module up in is alphabetical.
pub fn catalog(registry: &Registry, schema: &ConfigSchema, config: &Value) -> Vec<CatalogModule> {
    let mut catalog: Vec<CatalogModule> = objects::module_types(schema, None)
        .into_iter()
        .map(|module| {
            let fields =
                objects::module_fields(registry, schema, config, &module.type_name, None, None);
            CatalogModule {
                module_type: module.type_name.clone(),
                label: module.label.clone(),
                description: module.description.clone(),
                changed: objects::changed_count(&fields),
            }
        })
        .collect();
    catalog.sort_by_key(|module| module.label.to_lowercase());
    catalog
}

/// The sections of the page for `catalog`, as `config` places its modules, narrowed by `query`.
///
/// The filter is on the name: every word of `query` is in the label or in the type (`system_menu`
/// is read as `system menu`), whatever the case. A blank query keeps everything.
pub fn modules_list(config: &Value, catalog: &[CatalogModule], query: &str) -> ModulesList {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut list = ModulesList::default();
    for module in catalog {
        let name =
            format!("{} {}", module.label, module.module_type.replace('_', " ")).to_lowercase();
        if !words.iter().all(|word| name.contains(word.as_str())) {
            continue;
        }
        let (shown, held) = standing_of(config, &module.module_type);
        let (section, objects) = if !shown.is_empty() {
            (&mut list.on_desktop, shown)
        } else if !held.is_empty() {
            (&mut list.in_standby, held)
        } else {
            (&mut list.not_placed, Vec::new())
        };
        section.push(ListedModule {
            module_type: module.module_type.clone(),
            label: module.label.clone(),
            description: module.description.clone(),
            changed: module.changed,
            objects,
        });
    }
    list
}

/// Where a module type stands: the objects with a module of it shown, and the ones that hold it in
/// standby only. Status bars first, then Docks.
fn standing_of(config: &Value, module_type: &str) -> (Vec<String>, Vec<String>) {
    let (mut shown, mut held) = (Vec::new(), Vec::new());
    for kind in [ObjectKind::StatusBar, ObjectKind::Dock] {
        for name in object_instances(config, kind) {
            // One flag per module of the type in the instance: is it in standby?
            let standby: Vec<bool> = Zone::ALL
                .into_iter()
                .flat_map(|zone| objects::occurrences(config, kind, &name, zone))
                .filter(|occurrence| occurrence.module_type == module_type)
                .map(|occurrence| occurrence.standby())
                .collect();
            if standby.is_empty() {
                continue;
            }
            let into = if standby.contains(&false) {
                &mut shown
            } else {
                &mut held
            };
            if !into.contains(&name) {
                into.push(name);
            }
        }
    }
    (shown, held)
}

/// The other modules of the instance a placed module is in, in the order of the zones (Start, Center,
/// End), standby included: what the `▾` of the module lists. Empty for anything but a module.
pub fn siblings_of(config: &Value, module: &Object) -> Vec<Object> {
    let Object::Module { kind, instance, .. } = module else {
        return Vec::new();
    };
    Zone::ALL
        .into_iter()
        .flat_map(|zone| {
            objects::occurrences(config, *kind, instance, zone)
                .into_iter()
                .map(move |occurrence| {
                    Object::module(
                        *kind,
                        instance.clone(),
                        zone,
                        occurrence.index,
                        occurrence.module_type,
                    )
                })
        })
        .filter(|other| other != module)
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn entry(module_type: &str, label: &str, changed: usize) -> CatalogModule {
        CatalogModule {
            module_type: module_type.to_owned(),
            label: label.to_owned(),
            description: Some(format!("{label} help. More.")),
            changed,
        }
    }

    fn catalog_of_five() -> Vec<CatalogModule> {
        vec![
            entry("applications", "Applications", 2),
            entry("cpu", "CPU", 0),
            entry("system_menu", "System menu", 0),
            entry("weather", "Weather", 1),
            entry("battery", "Battery", 0),
        ]
    }

    /// A Status bar with a CPU shown and a weather in standby, two Docks: one with the applications,
    /// the other with the applications and the weather shown too.
    fn desktop() -> Value {
        json!({ "surface": [
            { "type": "dock", "name": "main", "start": [], "center": ["applications"], "end": [] },
            { "type": "bar", "name": "top", "start": [{ "type": "weather", "enabled": false }],
              "center": [], "end": ["cpu"] },
            { "type": "dock", "name": "dock-right", "start": ["applications"],
              "center": [{ "type": "weather" }], "end": [] },
        ]})
    }

    fn names(modules: &[ListedModule]) -> Vec<&str> {
        modules
            .iter()
            .map(|module| module.module_type.as_str())
            .collect()
    }

    #[test]
    fn a_type_is_in_one_section_by_where_it_stands() {
        let list = modules_list(&desktop(), &catalog_of_five(), "");
        assert_eq!(names(&list.on_desktop), ["applications", "cpu", "weather"]);
        assert!(list.in_standby.is_empty());
        assert_eq!(names(&list.not_placed), ["system_menu", "battery"]);
    }

    #[test]
    fn a_type_only_in_standby_is_listed_in_standby_with_its_objects() {
        let config = json!({ "surface": [
            { "type": "bar", "name": "top", "start": [{ "type": "weather", "enabled": false }],
              "center": [], "end": [] },
            { "type": "dock", "name": "main", "start": [], "center": [], "end": [{ "type": "weather", "enabled": false }] },
        ]});
        let list = modules_list(&config, &catalog_of_five(), "");
        assert!(list.on_desktop.is_empty());
        assert_eq!(names(&list.in_standby), ["weather"]);
        assert_eq!(list.in_standby[0].objects_text(), "top, main");
        // The type is shown nowhere, so its other rows are in `Not placed`.
        assert_eq!(list.not_placed.len(), 4);
    }

    #[test]
    fn shown_on_one_object_and_in_standby_on_another_is_on_the_desktop() {
        // `weather` is in standby on the bar `top` and shown on `dock-right`.
        let list = modules_list(&desktop(), &catalog_of_five(), "weather");
        assert_eq!(names(&list.on_desktop), ["weather"]);
        assert!(list.in_standby.is_empty());
        // Only where it is shown: the object that holds it in standby is not named.
        assert_eq!(list.on_desktop[0].objects, ["dock-right"]);
    }

    #[test]
    fn the_objects_come_status_bars_first_then_docks_in_configuration_order_without_duplicates() {
        let config = json!({ "surface": [
            { "type": "dock", "name": "main", "start": ["cpu", "cpu"], "center": ["cpu"], "end": [] },
            { "type": "bar", "name": "top", "start": [], "center": [], "end": ["cpu"] },
            { "type": "dock", "name": "dock-right", "start": [], "center": ["cpu"], "end": [] },
        ]});
        let list = modules_list(&config, &catalog_of_five(), "cpu");
        assert_eq!(list.on_desktop[0].objects_text(), "top, main, dock-right");
    }

    #[test]
    fn the_applications_say_both_docks() {
        let list = modules_list(&desktop(), &catalog_of_five(), "");
        assert_eq!(list.on_desktop[0].objects_text(), "main, dock-right");
    }

    #[test]
    fn the_count_of_changed_defaults_is_said_in_words_or_not_at_all() {
        let list = modules_list(&desktop(), &catalog_of_five(), "");
        let said: Vec<Option<String>> = list
            .on_desktop
            .iter()
            .map(ListedModule::changed_text)
            .collect();
        assert_eq!(
            said,
            [
                Some("2 values changed".to_owned()),
                None,
                Some("1 value changed".to_owned())
            ]
        );
    }

    #[test]
    fn the_filter_is_on_the_name_whatever_the_case() {
        let catalog = catalog_of_five();
        let config = desktop();
        let kept = |query: &str| -> Vec<String> {
            let list = modules_list(&config, &catalog, query);
            list.on_desktop
                .iter()
                .chain(&list.in_standby)
                .chain(&list.not_placed)
                .map(|module| module.module_type.clone())
                .collect()
        };
        assert_eq!(kept("").len(), 5);
        assert_eq!(kept("   ").len(), 5);
        assert_eq!(kept("CPU"), ["cpu"]);
        assert_eq!(kept("cpu"), ["cpu"]);
        assert_eq!(kept("APPLI"), ["applications"]);
        // The type counts, with its underscore read as a space; every word must be found.
        assert_eq!(kept("system menu"), ["system_menu"]);
        assert_eq!(kept("menu sys"), ["system_menu"]);
        // The help is not read: `More.` is in every description.
        assert!(kept("more").is_empty());
        assert!(kept("nothing of the kind").is_empty());
        assert!(modules_list(&config, &catalog, "zzz").is_empty());
    }

    #[test]
    fn a_type_with_no_option_is_listed_all_the_same() {
        let list = modules_list(&json!({ "surface": [] }), &catalog_of_five(), "");
        assert!(list.on_desktop.is_empty() && list.in_standby.is_empty());
        assert_eq!(list.not_placed.len(), 5);
        assert!(
            list.not_placed
                .iter()
                .all(|module| module.objects.is_empty())
        );
        assert_eq!(
            list.not_placed[1].description.as_deref(),
            Some("CPU help. More.")
        );
    }

    #[test]
    fn the_real_catalog_lists_every_type_once_and_a_fresh_config_changes_nothing() {
        let registry = Registry::from_value(&loof_registry::Registry.to_json())
            .expect("the compiled registry");
        let schema = ConfigSchema::from_registry(&registry);
        let config = json!({ "surface": [] });
        let all = catalog(&registry, &schema, &config);
        assert_eq!(all.len(), objects::module_types(&schema, None).len());
        let list = modules_list(&config, &all, "");
        assert_eq!(list.not_placed.len(), all.len(), "nothing is placed");
        let mut types: Vec<&str> = names(&list.not_placed);
        types.sort_unstable();
        types.dedup();
        assert_eq!(types.len(), all.len(), "each type once");
        assert!(
            all.iter().all(|module| !module.label.is_empty()),
            "every type has a name"
        );
        assert!(all.iter().all(|module| module.changed == 0));
    }

    #[test]
    fn the_siblings_of_a_module_are_the_others_of_its_instance_in_zone_order_standby_included() {
        let config = json!({ "surface": [
            { "type": "bar", "name": "top",
              "start": [{ "type": "weather", "enabled": false }, "cpu"],
              "center": ["active_window"], "end": ["cpu"] },
            { "type": "bar", "name": "other", "start": ["battery"], "center": [], "end": [] },
        ]});
        let cpu = Object::module(ObjectKind::StatusBar, "top", Zone::Start, 1, "cpu");
        let siblings = siblings_of(&config, &cpu);
        assert_eq!(
            siblings,
            [
                Object::module(ObjectKind::StatusBar, "top", Zone::Start, 0, "weather"),
                Object::module(
                    ObjectKind::StatusBar,
                    "top",
                    Zone::Center,
                    0,
                    "active_window"
                ),
                Object::module(ObjectKind::StatusBar, "top", Zone::End, 0, "cpu"),
            ]
        );
        // The module itself is not one, and another instance's modules are not listed.
        assert!(!siblings.contains(&cpu));
        // A module alone in its instance has none; anything else is not a module.
        let alone = Object::module(ObjectKind::StatusBar, "other", Zone::Start, 0, "battery");
        assert!(siblings_of(&config, &alone).is_empty());
        assert!(siblings_of(&config, &Object::Modules).is_empty());
        assert!(siblings_of(&config, &Object::instance(ObjectKind::StatusBar, "top")).is_empty());
    }
}
