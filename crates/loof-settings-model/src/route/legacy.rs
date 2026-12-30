//! The old routes, resolved to where the same thing lives now.
//!
//! Carve took over the Objects and Appearance pages of Settings: what they edited is a
//! [`Selection`] of the editor now, and what they listed (the composition, the Theme documents, the
//! Effects) is in the Library. The old paths are still written by things that cannot be updated
//! together with Settings: the Launcher commands of the core, the menus of the Dock
//! (`objects/docks/<name>/modules`), the tray, links saved in notes and recipes. **They are aliases,
//! and aliases are permanent**: [`resolve_path`] never fails, and the tests below hold one line per
//! old path form.
//!
//! | Old route                                             | Lands on                                   |
//! | ----------------------------------------------------- | ------------------------------------------ |
//! | `overview`, `advanced`, `updates`, `library/…`        | the same page (`home`, `system`…)          |
//! | `objects/status-bars`, `objects/docks` (the lists)    | the page of all of the kind         |
//! | `objects/module-defaults`                             | the `Modules` page                  |
//! | `objects/…` (`*`, an instance, its modules)           | Carve, the page of the object              |
//! | `carve`, `appearance/theme`                           | the `Theme` page, root of the editor|
//! | `objects/launcher`                                    | Carve, the Launcher (it has `Options` only)|
//! | `objects/module-defaults/<type>`                      | Carve, the module type, `Options`          |
//! | `objects/docks/<name>/appearance`, `…#<node>`         | Carve, the instance on `Look`, the part    |
//! | `appearance/theme#<node>`                             | Carve, `Look`, the object and part         |
//! | `appearance/theme#<node>` (no object reads it)        | Carve, the root, `Every value` ([`every_node`]) |
//! | `appearance/theme/<doc>` (the active Theme)           | Carve, `Look`                              |
//! | `appearance/theme/<doc>` (any other)                  | Library › Themes sheet                     |
//! | `appearance`, `appearance#theme`, `library/themes#composition` | Carve, the `Composition` page |
//! | `appearance#effects`, `appearance/effects`            | Library › Effects                          |
//! | `appearance/effects/<id>`                             | Carve, the page of the Effect                    |
//! | `library/layouts`, `library/layouts/<id>`             | Library › Setups, `library/setups` |
//! | `library/layers`, `library/layers/<layer>`            | Carve, the `Layers` page      |
//! | `library/themes/<layer>`                              | `library/layers/<layer>`, see below |
//!
//! `library/layouts` is the one alias that is read where routes are parsed
//! ([`Route::from_path`](super::Route::from_path)) and not here: the Settings launch arguments
//! parse a route without resolving it, so the old name has to read everywhere.
//!
//! `library/themes/<layer>` needs the Theme library to be told from a base Theme, which the resolver
//! does not have: [`SettingsModel::resolve_route`](crate::state::SettingsModel::resolve_route) and
//! [`catalog::canonical_route`](crate::catalog::canonical_route) move it to `library/layers/<layer>`.
//!
//! A Theme node that is no object, no part and no module type (`appearance/theme#foundations`,
//! `#palette.primary`, `#shell.background`, `#details`) lands on the root of Carve too: nothing
//! leads to a Theme page any more (4G2). [`every_node`] tells the caller to open `Every value` there,
//! which lists every key of the Theme, and to look for the node in it.

use super::{Element, InstanceTab, LibraryTab, ObjectTarget, Route, RouteParseError};
use crate::carve::{Face, Selection};

/// Where an old route lands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Landing {
    /// A Settings page: a root, a Library tab or sheet, or (see the module documentation) an old
    /// page that has no new home yet.
    Page(Route),
    /// Carve, with this selection.
    Carve(Selection),
}

impl Landing {
    /// The page, if it lands on one.
    pub fn page(&self) -> Option<&Route> {
        match self {
            Self::Page(route) => Some(route),
            Self::Carve(_) => None,
        }
    }

    /// The selection, if it lands in Carve.
    pub fn carve(&self) -> Option<&Selection> {
        match self {
            Self::Page(_) => None,
            Self::Carve(selection) => Some(selection),
        }
    }
}

/// The page every unreadable path lands on: Home.
/// The `Composition` page of Carve: the base Theme and the layers on top of it.
fn composition_page() -> Selection {
    Selection::new(crate::carve::Object::Composition)
}

fn home() -> Landing {
    Landing::Page(Route::new(Element::Overview))
}

/// Resolves the text of a route, old or new. `active_theme` is the id of the Theme document Carve's
/// `Look` edits (the base of the composition, see `SettingsModel::active_theme_id`): a route naming
/// that document opens `Look`, any other opens its Library sheet.
///
/// A text that is not a route lands on Home, like an unknown page does: the caller never has to
/// handle a failure. [`try_resolve_path`] tells the cases apart.
pub fn resolve_path(path: &str, active_theme: Option<&str>) -> Landing {
    try_resolve_path(path, active_theme).unwrap_or_else(|_| home())
}

/// [`resolve_path`], reporting a text that is not a route.
pub fn try_resolve_path(
    path: &str,
    active_theme: Option<&str>,
) -> Result<Landing, RouteParseError> {
    Route::from_path(path).map(|route| resolve(&route, active_theme))
}

/// Resolves a route, old or new. See [`resolve_path`] for `active_theme`.
pub fn resolve(route: &Route, active_theme: Option<&str>) -> Landing {
    let page = |element: Element| Landing::Page(Route::new(element));
    let themes = |item: Option<String>| Element::Library {
        tab: LibraryTab::Themes,
        item,
    };
    let effects = |effect: Option<String>| Element::Library {
        tab: LibraryTab::Effects,
        item: effect,
    };
    match route.element() {
        // The old landing of the composition, on the Themes tab, is the `Composition` page of Carve.
        Element::Library {
            tab: LibraryTab::Themes,
            item: None,
        } if route.node() == Some("composition") => Landing::Carve(composition_page()),
        // The layers left the Library for their own page: `library/layers` is an alias.
        Element::Library {
            tab: LibraryTab::Layers,
            ..
        } => Landing::Carve(composition_page()),
        // The roots, and the Library: unchanged.
        Element::Overview
        | Element::Updates
        | Element::Advanced
        | Element::Licenses
        | Element::Library { .. } => Landing::Page(route.clone()),
        // The page of the editor: Carve, on the selection it has (`Selection::root` for a
        // caller that has none to keep, the shell reads its own).
        Element::Carve => Landing::Carve(Selection::root()),
        // The composition is a page of Carve; its Effects section is the Effects tab.
        Element::Composition => match route.node() {
            Some("effects") => page(effects(None)),
            _ => Landing::Carve(composition_page()),
        },
        Element::Effects { effect: Some(id) } => {
            Landing::Carve(Selection::new(crate::carve::Object::effect(id.clone())))
        }
        // The list of the Effects is a page of the column.
        Element::Effects { effect: None } => {
            Landing::Carve(Selection::new(crate::carve::Object::Effects))
        }
        Element::Theme { document } => {
            if let Some(document) = document
                && active_theme != Some(document.as_str())
            {
                return page(themes(Some(document.clone())));
            }
            // The active Theme: Carve's `Look`. The node names the object and the part; one that
            // names neither opens the root, where `Every value` finds it ([`every_node`]).
            Landing::Carve(Selection::try_from_route(route).unwrap_or_else(Selection::root))
        }
        // The lists of the Objects pages (`Customize: Bars` of the Launcher): the page of all the
        // objects of the kind, the one the column has no entry for; the module defaults, the
        // `Modules` page.
        Element::StatusBars(None) => Landing::Carve(Selection::new(crate::carve::Object::Type {
            kind: crate::nav::ObjectKind::StatusBar,
        })),
        Element::Docks(None) => Landing::Carve(Selection::new(crate::carve::Object::Type {
            kind: crate::nav::ObjectKind::Dock,
        })),
        Element::ModuleDefaults(None) => {
            Landing::Carve(Selection::new(crate::carve::Object::Modules))
        }
        // The Objects pages: the page of the object, or Carve's `Options` of the Launcher; a
        // node on the Appearance tab of an instance is the part, and a node on another tab is none.
        Element::StatusBars(_)
        | Element::Docks(_)
        | Element::Switcher
        | Element::Island
        | Element::Launcher
        | Element::ModuleDefaults(_) => {
            let mut selection = Selection::from_route(route);
            let appearance = matches!(
                route.element(),
                Element::StatusBars(Some(ObjectTarget::Instance {
                    tab: InstanceTab::Appearance,
                    ..
                })) | Element::Docks(Some(ObjectTarget::Instance {
                    tab: InstanceTab::Appearance,
                    ..
                }))
            );
            if selection.face() == Face::Look
                && (appearance || !selection.object().has_object_page())
                && let Some(node) = route.node()
            {
                selection.descend_part(node);
            }
            Landing::Carve(selection)
        }
    }
}

/// The Theme node of an old route that lands in Carve without an object to show: a node no object,
/// part or module type reads as (`foundations`, `palette.primary`, `shell.background`, `details`),
/// and the shared modules (`modules.common…`), which a route cannot select. The route lands on the
/// root ([`resolve`]); the caller opens `Every value` there and looks for the node in it. `None` for
/// any other route, and for a Theme document that is not the active one.
pub fn every_node<'a>(route: &'a Route, active_theme: Option<&str>) -> Option<&'a str> {
    let node = route.node()?;
    let shared_modules = node == "modules" || node.starts_with("modules.common");
    (matches!(route.element(), Element::Theme { .. })
        && matches!(resolve(route, active_theme), Landing::Carve(_))
        && (shared_modules || Selection::try_from_route(route).is_none()))
    .then_some(node)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::carve::Object;
    use crate::nav::ObjectKind;

    const DOCK: ObjectKind = ObjectKind::Dock;
    const BAR: ObjectKind = ObjectKind::StatusBar;

    /// The Theme document Carve's `Look` edits in these tests.
    const ACTIVE: Option<&str> = Some("gloof");

    fn land(path: &str) -> Landing {
        resolve_path(path, ACTIVE)
    }

    fn page(path: &str) -> Landing {
        Landing::Page(Route::from_path(path).unwrap())
    }

    fn carve(object: Object, face: Face) -> Landing {
        Landing::Carve(Selection::new(object).with_face(face))
    }

    fn carve_part(object: Object, part: &str) -> Landing {
        let mut selection = Selection::new(object);
        assert!(selection.descend_part(part), "{part}");
        Landing::Carve(selection)
    }

    fn library(tab: LibraryTab, item: Option<&str>) -> Landing {
        Landing::Page(Route::new(Element::Library {
            tab,
            item: item.map(str::to_owned),
        }))
    }

    // -- The Launcher commands of the core, the Dock menu -----------------------------------------

    /// The routes of `COMMANDS` in `loof-core/src/launcher.rs` (read, not edited): the Launcher
    /// writes them, and only the core can be updated with the Launcher.
    const LAUNCHER_COMMANDS: [&str; 9] = [
        "overview",
        "objects/status-bars",
        "objects/docks",
        "appearance/theme",
        "library/themes",
        "library/modules",
        "library/effects",
        "updates",
        "advanced",
    ];

    #[test]
    fn every_launcher_command_still_resolves() {
        // `Customize: Bars` and `Customize: Docks` open the page of all of the kind,
        // `Customize: Theme` the Theme page (the root of the editor).
        let all = |kind| Landing::Carve(Selection::new(Object::Type { kind }));
        let expected = [
            page("overview"),
            all(BAR),
            all(DOCK),
            Landing::Carve(Selection::root()),
            library(LibraryTab::Themes, None),
            library(LibraryTab::Modules, None),
            library(LibraryTab::Effects, None),
            page("updates"),
            page("advanced"),
        ];
        for (path, expected) in LAUNCHER_COMMANDS.into_iter().zip(expected) {
            assert_eq!(land(path), expected, "{path}");
        }
    }

    #[test]
    fn the_launcher_command_list_is_the_one_of_the_core() {
        // The routes written in `launcher.rs`: the third string literal of each `page(key, label,
        // route)` entry of the command table.
        let source = include_str!("../../../loof-core/src/launcher.rs");
        let commands = source
            .split("pub(crate) static COMMANDS")
            .nth(1)
            .expect("the command table")
            .split("session(")
            .next()
            .unwrap();
        let routes: Vec<&str> = commands
            .split("page(")
            .skip(1)
            .filter_map(|entry| entry.split('"').nth(5))
            .collect();
        assert_eq!(routes, LAUNCHER_COMMANDS);
    }

    #[test]
    fn the_dock_menu_manage_applications_route_opens_the_dock_in_carve() {
        // `manage_route` of `loof-gpui-host/src/dock.rs`: `objects/docks/<surface>/modules`.
        for name in ["main", "main-dock", "dock_2"] {
            assert_eq!(
                land(&format!("objects/docks/{name}/modules")),
                carve(Object::instance(DOCK, name), Face::Options),
                "{name}"
            );
        }
    }

    #[test]
    fn the_other_routes_written_outside_settings_keep_their_page() {
        // `bar_update.rs`, `system.rs` and the tray: `updates`, `advanced`, `overview`.
        assert_eq!(land("updates"), page("updates"));
        assert_eq!(land("advanced"), page("advanced"));
        assert_eq!(land("overview"), page("overview"));
        // The new paths are the same pages.
        assert_eq!(land("home"), land("overview"));
        assert_eq!(land("system"), land("advanced"));
        assert_eq!(land("home"), Landing::Page(Route::new(Element::Overview)));
        assert_eq!(land("system"), Landing::Page(Route::new(Element::Advanced)));
    }

    #[test]
    fn the_page_of_the_editor_is_a_real_page_that_lands_on_carve() {
        // `carve` is the page of the editor, not an old route; as an alias it opens Carve on its
        // root, and it is no page of Settings.
        assert_eq!(
            Route::from_path("carve").unwrap(),
            Route::new(Element::Carve)
        );
        assert_eq!(Route::new(Element::Carve).to_path(), "carve");
        assert_eq!(land("carve"), Landing::Carve(Selection::root()));
        assert_eq!(land("carve").page(), None);
        // The page names no target: Carve's selection stays the editor's own.
        assert_eq!(Selection::try_from_route(&Route::new(Element::Carve)), None);
        assert_eq!(
            Selection::from_route(&Route::new(Element::Carve)),
            Selection::default()
        );
    }

    // -- Objects ------------------------------------------------------------------------------------

    #[test]
    fn the_object_lists_open_a_page_of_the_column() {
        // A list is the page of all of its kind, the module defaults the `Modules` page; the
        // objects that never arrived open the root of the editor, the Theme page.
        assert_eq!(
            land("objects/status-bars"),
            Landing::Carve(Selection::new(Object::Type { kind: BAR }))
        );
        assert_eq!(
            land("objects/docks"),
            Landing::Carve(Selection::new(Object::Type { kind: DOCK }))
        );
        assert_eq!(
            land("objects/module-defaults"),
            Landing::Carve(Selection::new(Object::Modules))
        );
        for path in ["objects/switcher", "objects/island"] {
            assert_eq!(land(path), carve(Object::Root, Face::Options), "{path}");
        }
    }

    #[test]
    fn the_defaults_of_a_type_open_the_type() {
        assert_eq!(
            land("objects/docks/*"),
            carve(Object::Type { kind: DOCK }, Face::Options)
        );
        assert_eq!(
            land("objects/status-bars/*"),
            carve(Object::Type { kind: BAR }, Face::Options)
        );
    }

    #[test]
    fn an_instance_and_its_tabs_open_the_instance_on_options() {
        for path in [
            "objects/docks/main",
            "objects/docks/main/properties",
            "objects/docks/main/modules",
        ] {
            assert_eq!(
                land(path),
                carve(Object::instance(DOCK, "main"), Face::Options),
                "{path}"
            );
        }
        for path in ["objects/status-bars/top", "objects/status-bars/top/modules"] {
            assert_eq!(
                land(path),
                carve(Object::instance(BAR, "top"), Face::Options),
                "{path}"
            );
        }
    }

    #[test]
    fn the_launcher_opens_carve_on_the_launcher() {
        let launcher = Landing::Carve(Selection::new(Object::Launcher).with_face(Face::Options));
        assert_eq!(land("objects/launcher"), launcher);
        assert_eq!(
            launcher.carve().map(Selection::face),
            Some(Face::Options),
            "the old page of the Launcher was its options"
        );
    }

    #[test]
    fn the_module_defaults_of_a_type_open_the_module_type() {
        assert_eq!(
            land("objects/module-defaults/battery"),
            carve(Object::module_type("battery"), Face::Options)
        );
    }

    #[test]
    fn the_appearance_tab_of_an_instance_opens_it_on_look() {
        assert_eq!(
            land("objects/docks/main/appearance"),
            carve(Object::instance(DOCK, "main"), Face::Look)
        );
        assert_eq!(
            land("objects/status-bars/top/appearance"),
            carve(Object::instance(BAR, "top"), Face::Look)
        );
    }

    #[test]
    fn a_node_on_the_appearance_tab_is_the_part() {
        let landed = land("objects/docks/main/appearance#dock.items");
        assert_eq!(
            landed,
            carve_part(Object::instance(DOCK, "main"), "dock.items")
        );
        assert_eq!(landed.carve().unwrap().part(), Some("dock.items"));
        // A deeper node is read as its part, and a node of another object is not one.
        assert_eq!(
            land("objects/docks/main/appearance#dock.items.shadow.color"),
            landed
        );
        assert_eq!(
            land("objects/docks/main/appearance#bar.modules"),
            carve(Object::instance(DOCK, "main"), Face::Look)
        );
        // A node on an Options page does not make a part (Options has none).
        assert_eq!(
            land("objects/docks/main#dock.items"),
            carve(Object::instance(DOCK, "main"), Face::Options)
        );
    }

    // -- Appearance ---------------------------------------------------------------------------------

    #[test]
    fn the_theme_page_is_carve_on_look() {
        assert_eq!(land("appearance/theme"), Landing::Carve(Selection::root()));
        assert_eq!(
            land("appearance/theme#dock"),
            carve(Object::Type { kind: DOCK }, Face::Look)
        );
        assert_eq!(
            land("appearance/theme#dock.items"),
            carve_part(Object::Type { kind: DOCK }, "dock.items")
        );
        // The modules of a Status bar are the module's.
        assert_eq!(
            land("appearance/theme#bar.modules.cpu"),
            carve(Object::module_type("cpu"), Face::Look)
        );
        assert_eq!(
            land("appearance/theme#dock.modules.applications.indicators"),
            carve_part(
                Object::module_type("applications"),
                "dock.modules.applications.indicators"
            )
        );
        assert_eq!(
            land("appearance/theme#dock.modules.tray.gap"),
            carve_part(Object::module_type("systray"), "dock.modules.tray")
        );
        assert_eq!(
            land("appearance/theme#modules.cpu"),
            carve(Object::module_type("cpu"), Face::Look)
        );
        assert_eq!(
            land("appearance/theme#modules.cpu.chip.border.color"),
            carve_part(Object::module_type("cpu"), "modules.cpu.chip")
        );
    }

    #[test]
    fn the_active_theme_document_is_carve_on_look() {
        assert_eq!(land("appearance/theme/gloof"), land("appearance/theme"));
        assert_eq!(
            land("appearance/theme/gloof#dock.items"),
            land("appearance/theme#dock.items")
        );
    }

    #[test]
    fn another_theme_document_is_a_library_sheet() {
        assert_eq!(
            land("appearance/theme/violet"),
            library(LibraryTab::Themes, Some("violet"))
        );
        // The node of a document that is not edited goes nowhere.
        assert_eq!(
            land("appearance/theme/violet#dock.items"),
            library(LibraryTab::Themes, Some("violet"))
        );
        // Without an active Theme (the library is not loaded) no document is the active one.
        assert_eq!(
            resolve_path("appearance/theme/gloof", None),
            library(LibraryTab::Themes, Some("gloof"))
        );
        // The same path, the other fact.
        assert_eq!(
            resolve_path("appearance/theme/violet", Some("violet")),
            Landing::Carve(Selection::root())
        );
    }

    #[test]
    fn a_theme_node_that_is_no_object_opens_the_root_of_carve() {
        // Foundations, the palette, the shared background, the details of the Theme, and a node that
        // does not exist: nothing leads to a Theme page any more.
        for path in [
            "appearance/theme#foundations",
            "appearance/theme#palette",
            "appearance/theme#palette.primary",
            "appearance/theme#shell.background",
            "appearance/theme#details",
            "appearance/theme#modules.common.chip",
            "appearance/theme#nothing.at.all",
            "appearance/theme/gloof#shell.background",
        ] {
            let landed = land(path);
            assert_eq!(landed, Landing::Carve(Selection::root()), "{path}");
            assert!(landed.page().is_none(), "{path}");
            let route = Route::from_path(path).unwrap();
            assert_eq!(
                every_node(&route, ACTIVE),
                route.node(),
                "Every value looks for the node: {path}"
            );
        }
    }

    #[test]
    fn every_value_is_for_the_nodes_no_object_reads() {
        let node =
            |path: &str| every_node(&Route::from_path(path).unwrap(), ACTIVE).map(str::to_owned);
        // An object or a part is shown by Carve itself.
        for path in [
            "appearance/theme",
            "appearance/theme#dock",
            "appearance/theme#dock.items",
            "appearance/theme#modules.cpu.chip",
            "appearance/theme#surfaces.flyout",
            "objects/docks/main/appearance#dock.items",
            "library/themes",
            "overview",
        ] {
            assert_eq!(node(path), None, "{path}");
        }
        // Another Theme document is a Library sheet: nothing to look for in the table.
        assert_eq!(node("appearance/theme/violet#shell.background"), None);
        assert_eq!(
            land("appearance/theme/violet#shell.background"),
            library(LibraryTab::Themes, Some("violet"))
        );
    }

    #[test]
    fn the_composition_is_a_page_of_carve() {
        let composition = Landing::Carve(Selection::new(crate::carve::Object::Composition));
        assert_eq!(land("appearance"), composition);
        assert_eq!(land("appearance#theme"), composition);
        // The old landing in the Library, still written by saved links, leads there too.
        assert_eq!(land("library/themes#composition"), composition);
        assert_eq!(
            land("library/themes"),
            library(LibraryTab::Themes, None),
            "the Themes tab itself is the Library's"
        );
        assert_eq!(
            land("appearance#effects"),
            library(LibraryTab::Effects, None)
        );
    }

    #[test]
    fn the_effects_are_on_the_effects_page() {
        // The list of the Effects is a page of the column.
        assert_eq!(
            land("appearance/effects"),
            Landing::Carve(Selection::new(crate::carve::Object::Effects))
        );
        // The settings of an Effect are in Carve, one face.
        let app_response = Landing::Carve(Selection::new(crate::carve::Object::effect(
            "gloof-dock-app-response",
        )));
        assert_eq!(
            land("appearance/effects/gloof-dock-app-response"),
            app_response
        );
        // An Effect that was merged into another lands on the one that holds it.
        assert_eq!(land("appearance/effects/gloof-dock-unpin"), app_response);
        assert_eq!(
            land("appearance/effects/gloof-dock-app-response#parameters"),
            app_response
        );
    }

    #[test]
    fn the_library_keeps_its_pages() {
        for path in [
            "library/themes",
            "library/themes/violet",
            "library/effects/gloof-dock-app-response",
            "library/modules/battery",
            "library/setups",
            "library/setups/night-harbor",
        ] {
            assert_eq!(land(path), page(path), "{path}");
        }
    }

    #[test]
    fn the_layouts_tab_is_the_setups_tab_for_good() {
        // Layouts became Setups (344): the old links, recipes and Launcher texts keep
        // working, with an item and with the node of a Library page.
        assert_eq!(land("library/layouts"), library(LibraryTab::Setups, None));
        assert_eq!(
            land("library/layouts/night-harbor"),
            library(LibraryTab::Setups, Some("night-harbor"))
        );
        assert_eq!(
            land("library/layouts"),
            land("library/setups"),
            "one destination, whatever the spelling"
        );
        // The route that comes out is written with the new name.
        assert_eq!(
            Route::from_path("library/layouts").unwrap().to_path(),
            "library/setups"
        );
        assert_eq!(LibraryTab::Setups.label(), "Shared desktops");
    }

    #[test]
    fn the_layers_route_is_an_alias_of_the_layers_page() {
        // The route came later; the layers left the Library for the `Layers` page of the
        // column, the composition. The resolver alone cannot tell a layer from a base
        // Theme, so `library/themes/<layer>` stays a Themes page here; the model moves it to
        // `library/layers` (`SettingsModel::resolve_route`), which the shell opens as the page.
        assert_eq!(land("library/layers"), Landing::Carve(composition_page()));
        assert_eq!(
            land("library/layers/frame"),
            Landing::Carve(composition_page())
        );
        assert_eq!(LibraryTab::Layers.label(), "Layers");
        assert_eq!(
            Route::new(Element::Library {
                tab: LibraryTab::Layers,
                item: None,
            })
            .to_path(),
            "library/layers"
        );
    }

    // -- Everything else ----------------------------------------------------------------------------

    #[test]
    fn a_text_that_is_not_a_route_lands_on_home() {
        for path in ["", "nonsense", "objects/docks/a/b/c/d", "//", "overview//x"] {
            assert_eq!(land(path), page("home"), "{path:?}");
            assert!(try_resolve_path(path, ACTIVE).is_err(), "{path:?}");
        }
    }

    #[test]
    fn a_page_answer_is_a_fixed_point() {
        // Resolving where a route landed changes nothing, so a redirect can never loop.
        let mut routes: Vec<Route> = vec![
            Route::new(Element::Overview),
            Route::new(Element::Updates),
            Route::new(Element::Advanced),
            Route::new(Element::Switcher),
            Route::new(Element::Island),
            Route::new(Element::Launcher),
            Route::new(Element::Composition),
            Route::new(Element::Composition).with_node("effects"),
            Route::new(Element::Theme { document: None }),
            Route::new(Element::Theme {
                document: Some("violet".into()),
            }),
            Route::new(Element::Theme { document: None }).with_node("foundations"),
            Route::new(Element::Effects { effect: None }),
            Route::new(Element::Effects {
                effect: Some("e".into()),
            }),
            Route::new(Element::ModuleDefaults(None)),
            Route::new(Element::ModuleDefaults(Some("battery".into()))),
            Route::new(Element::Docks(None)),
            Route::new(Element::Docks(Some(ObjectTarget::All))),
        ];
        for tab in LibraryTab::ALL {
            routes.push(Route::new(Element::Library { tab, item: None }));
        }
        for name in ["main", "top"] {
            for tab in InstanceTab::ALL {
                let target = Some(ObjectTarget::Instance {
                    name: name.into(),
                    tab,
                });
                routes.push(Route::new(Element::Docks(target.clone())));
                routes.push(Route::new(Element::StatusBars(target)));
            }
        }
        for route in routes {
            if let Landing::Page(landed) = resolve(&route, ACTIVE) {
                assert_eq!(
                    resolve(&landed, ACTIVE),
                    Landing::Page(landed.clone()),
                    "{}",
                    route.to_path()
                );
            }
        }
    }
}
