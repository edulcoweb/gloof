//! Settings navigation: the pages Go to… lists, arranged in groups,
//! their landing route, and the draft they carry (cost badge).
//!
//! ```text
//! General       Home · Library
//! Objects       Status bars · Docks · Launcher · Switcher · Island · Module defaults
//! System        Updates · System
//! ```
//!
//! Settings has four pages that are not the editor's, its [`NavRoot`]s, Home · Library · Updates ·
//! System ([`roots`]); the column of the window lists them among the Theme and the objects
//! ([`crate::column`]). The groups above are what `Search settings` shows; the Objects are
//! the editor's pages, and their entries land there.
//!
//! Switcher and Island have their entry in Objects, with the "Soon" marker and a "Coming soon"
//! page with no inner text, until they arrive.

use std::mem::discriminant;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::cost::{Entry, PendingChange};
use crate::route::{Element, LibraryTab, Root, Route};

/// A page of the pages menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NavItem {
    /// Stable identifier (serves as the view's element identifier): `docks`, `module-defaults`…
    pub id: &'static str,
    pub label: &'static str,
    /// Where a click leads: the entry's landing page.
    pub landing: Element,
    /// Announcement page without content (Switcher, Island).
    pub coming_soon: bool,
}

impl NavItem {
    pub fn route(&self) -> Route {
        Route::new(self.landing.clone())
    }

    /// The entry is that of the current page, whatever item is open in it (an instance,
    /// a document, a Library tab).
    pub fn is_current(&self, route: &Route) -> bool {
        discriminant(&self.landing) == discriminant(route.element())
    }
}

/// The groups of the pages menu. They never change order or content.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NavGroup {
    General,
    Objects,
    System,
}

impl NavGroup {
    pub const ALL: [NavGroup; 3] = [NavGroup::General, NavGroup::Objects, NavGroup::System];

    pub fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Objects => "Objects",
            Self::System => "System",
        }
    }
}

/// A group of pages, in display order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NavSection {
    pub group: NavGroup,
    pub items: Vec<NavItem>,
}

fn item(id: &'static str, label: &'static str, landing: Element) -> NavItem {
    NavItem {
        id,
        label,
        landing,
        coming_soon: false,
    }
}

fn section(group: NavGroup) -> NavSection {
    let items = match group {
        NavGroup::General => vec![
            item("overview", "Home", Element::Overview),
            item(
                "library",
                "Library",
                Element::Library {
                    tab: LibraryTab::Themes,
                    item: None,
                },
            ),
        ],
        NavGroup::Objects => vec![
            item("status-bars", "Bars", Element::StatusBars(None)),
            item("docks", "Docks", Element::Docks(None)),
            item("launcher", "Launcher", Element::Launcher),
            NavItem {
                coming_soon: true,
                ..item("switcher", "Switcher", Element::Switcher)
            },
            NavItem {
                coming_soon: true,
                ..item("island", "Island", Element::Island)
            },
            item(
                "module-defaults",
                "Module defaults",
                Element::ModuleDefaults(None),
            ),
        ],
        NavGroup::System => vec![
            item("updates", "Updates", Element::Updates),
            item("advanced", "System", Element::Advanced),
        ],
    };
    NavSection { group, items }
}

/// A root of Settings, as the sidebar lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NavRoot {
    pub root: Root,
    /// Stable identifier (`overview`, `library`, `updates`, `advanced`: the page ids the icons and
    /// the recipes know).
    pub id: &'static str,
    pub label: &'static str,
    /// The draft the root carries (System: the rest of the configuration); `None` for Home,
    /// Library and Updates.
    pub entry: Option<Entry>,
}

impl NavRoot {
    /// Where a click leads.
    pub fn route(&self) -> Route {
        self.root.landing()
    }

    /// The root is that of the current page, whatever item is open in it.
    pub fn is_current(&self, route: &Route) -> bool {
        Root::of(route) == Some(self.root)
    }

    /// The pending changes that the root signals with its badge.
    pub fn pending<'a>(&self, changes: &'a [PendingChange]) -> Option<&'a PendingChange> {
        let entry = self.entry?;
        changes.iter().find(|change| change.entry == entry)
    }
}

/// The pages of Settings that are not the editor's, in the order of the column: Home, Library,
/// Updates, System. The column of the window ([`crate::column`]) lists them among the Theme
/// and the objects; [`sections`] is the menu of `Search settings`.
pub fn roots() -> Vec<NavRoot> {
    Root::ALL
        .into_iter()
        .map(|root| NavRoot {
            root,
            id: root.id(),
            label: root.label(),
            entry: match root {
                Root::System => Some(Entry::Advanced),
                Root::Home | Root::Library | Root::Updates | Root::Carve | Root::Composition => {
                    None
                }
            },
        })
        .collect()
}

/// The root of the current route, `None` on a page Carve took over (Objects, Appearance).
pub fn current_root(route: &Route) -> Option<NavRoot> {
    roots().into_iter().find(|root| root.is_current(route))
}

/// The pages Go to… lists, in display order.
pub fn sections() -> Vec<NavSection> {
    NavGroup::ALL.into_iter().map(section).collect()
}

/// All the pages, flat.
pub fn items() -> Vec<NavItem> {
    sections()
        .into_iter()
        .flat_map(|section| section.items)
        .collect()
}

/// The page of the current route.
pub fn current_item(route: &Route) -> Option<NavItem> {
    items().into_iter().find(|item| item.is_current(route))
}

/// The type of an object in the Objects list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObjectKind {
    StatusBar,
    Dock,
}

impl ObjectKind {
    /// The `type` value of an instance in `surface[]`.
    fn config_type(self) -> &'static str {
        match self {
            Self::StatusBar => "bar",
            Self::Dock => "dock",
        }
    }

    /// The label of the type's default values (words of the redesign): `All docks`,
    /// `All bars`, the scope that writes them. It replaced `Defaults`.
    pub fn defaults_label(self) -> &'static str {
        match self {
            Self::StatusBar => "All bars",
            Self::Dock => "All docks",
        }
    }
}

/// The instances of an object type in the configuration draft, in configuration
/// order. The identity of an instance is its `name`; an instance without a name is not
/// addressable and is not listed.
pub fn object_instances(config: &Value, kind: ObjectKind) -> Vec<String> {
    config
        .get("surface")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|surface| surface.get("type").and_then(Value::as_str) == Some(kind.config_type()))
        .filter_map(|surface| surface.get("name").and_then(Value::as_str))
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Go to…
// ---------------------------------------------------------------------------------------------

/// What Go to… needs to know besides the pages: the names the model does not hold itself. Without
/// an answer, an object has no entry of its own.
pub trait NavSource {
    /// The named instances of an object type, in configuration order.
    fn instances(&self, _kind: ObjectKind) -> Vec<String> {
        Vec::new()
    }
    /// What the instance `name` is called (`Bottom dock`); its name's title without more.
    fn instance_title(&self, kind: ObjectKind, name: &str) -> String {
        kind.title(name)
    }
    /// The Module types: `(type, label)`.
    fn module_types(&self) -> Vec<(String, String)> {
        Vec::new()
    }
}

/// No names: the pages alone.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoSource;

impl NavSource for NoSource {}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::route::{InstanceTab, ObjectTarget};

    #[test]
    fn the_page_menu_has_three_stable_groups() {
        let layout: Vec<(&str, Vec<&str>)> = sections()
            .iter()
            .map(|section| {
                (
                    section.group.label(),
                    section.items.iter().map(|item| item.label).collect(),
                )
            })
            .collect();
        assert_eq!(
            layout,
            [
                ("General", vec!["Home", "Library"]),
                (
                    "Objects",
                    vec![
                        "Bars",
                        "Docks",
                        "Launcher",
                        "Switcher",
                        "Island",
                        "Module defaults"
                    ]
                ),
                ("System", vec!["Updates", "System"]),
            ]
        );
    }

    #[test]
    fn the_old_routes_of_the_editor_parse_but_are_no_root_of_the_column() {
        // `Carve` and `Composition` left the column; their routes still read, and say `Theme`,
        // the page they land on.
        let carve = Route::new(Element::Carve);
        assert_eq!(Root::of(&carve), Some(Root::Carve));
        assert_eq!(Root::Carve.landing(), carve);
        assert_eq!((Root::Carve.id(), Root::Carve.label()), ("carve", "Theme"));
        let composition = Route::new(Element::Composition);
        assert_eq!(Root::of(&composition), Some(Root::Composition));
        assert_eq!(Root::Composition.landing(), composition);
        let listed: Vec<&str> = roots().iter().map(|root| root.label).collect();
        assert_eq!(listed, ["Home", "Library", "Updates", "System"]);
        assert!(items().iter().all(|item| !item.is_current(&carve)));
        assert!(items().iter().all(|item| !item.is_current(&composition)));
    }

    #[test]
    fn no_page_is_named_after_what_carve_and_the_library_took_over() {
        for item in items() {
            assert!(
                !["composition", "theme", "effects"].contains(&item.id),
                "{}",
                item.id
            );
            assert!(
                !matches!(
                    item.landing,
                    Element::Composition | Element::Theme { .. } | Element::Effects { .. }
                ),
                "{}",
                item.id
            );
        }
    }

    #[test]
    fn only_switcher_and_island_are_announcements() {
        let soon: Vec<&str> = items()
            .iter()
            .filter(|item| item.coming_soon)
            .map(|item| item.id)
            .collect();
        assert_eq!(soon, ["switcher", "island"]);
    }

    #[test]
    fn every_entry_lands_on_a_page_it_owns_and_ids_are_unique() {
        let items = items();
        for item in &items {
            assert!(item.is_current(&item.route()), "{}", item.id);
            let others = items
                .iter()
                .filter(|other| other.id != item.id && other.is_current(&item.route()))
                .count();
            assert_eq!(others, 0, "{} is claimed by another entry", item.id);
        }
        let mut ids: Vec<&str> = items.iter().map(|item| item.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), items.len());
    }

    #[test]
    fn an_entry_stays_current_inside_its_pages() {
        let docks = items().into_iter().find(|item| item.id == "docks").unwrap();
        let instance = Route::new(Element::Docks(Some(ObjectTarget::Instance {
            name: "main-dock".into(),
            tab: InstanceTab::Modules,
        })));
        assert!(docks.is_current(&instance));
        assert!(!docks.is_current(&Route::new(Element::StatusBars(None))));
        let library = items()
            .into_iter()
            .find(|item| item.id == "library")
            .unwrap();
        assert!(library.is_current(&Route::new(Element::Library {
            tab: LibraryTab::Setups,
            item: None
        })));
    }

    #[test]
    fn instances_are_listed_by_type_in_configuration_order() {
        let config = json!({ "surface": [
            { "type": "bar", "name": "top" },
            { "type": "dock", "name": "main-dock" },
            { "type": "dock", "name": "side" },
            { "type": "dock" },
            { "type": "tray", "name": "other" },
        ]});
        assert_eq!(
            object_instances(&config, ObjectKind::Dock),
            ["main-dock", "side"]
        );
        assert_eq!(object_instances(&config, ObjectKind::StatusBar), ["top"]);
        assert!(object_instances(&json!({}), ObjectKind::Dock).is_empty());
    }
}
