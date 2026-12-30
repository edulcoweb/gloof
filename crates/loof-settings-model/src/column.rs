//! The column of the full window (decided on 19 Nov 2026): one entry
//! per thing on the desktop, top to bottom.
//!
//! ```text
//! Home
//! Theme
//!    Layers                       the composition: every layer of the desktop
//! Effects                         each Effect by its name, with its switch
//! Bars                     +      a section heading: opens `All bars`; `+` adds a bar
//!    Top bar                      each Bar by its name, `Off` when it is turned off
//! Docks                    +
//!    Bottom dock · Screen 1
//!    Bottom dock · Screen 2
//! Modules
//! Popups                          `All popups`
//!    Flyout                       each kind of popup, like the objects of a section, with no `+`
//!    Overlay
//!    Panel
//! Launcher               Off      while it is off
//! ─────────
//! Library                         at the foot of the column: managing, not customizing
//! System
//! Updates
//! ```
//!
//! `Bars` and `Docks` are always plural and always there, their instances always listed, even one;
//! with none the section shows its title and its `+` alone. The page of all the objects of a kind
//! (`All docks`) opens from the heading of its section as well as from the scope of an
//! object's page; an object opens on `This dock only`. What an entry
//! opens is a page of Settings (Home, Library, System, Updates) or a page of the editor (the others,
//! [`Target`]); the window lights the entry of what it shows ([`lit`]).
//!
//! The column is built from the configuration draft and the screens ([`SettingsModel::column`]);
//! the view keeps it until the draft or the screens change, it does not rebuild it per frame.

use crate::carve::Object;
use crate::nav::ObjectKind;
use crate::overview::MonitorInfo;
use crate::route::{Element, LibraryTab, Root, Route};
use crate::state::SettingsModel;

/// A page the column opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Page {
    Home,
    Theme,
    Layers,
    Effects,
    Modules,
    Popups,
    Launcher,
    Library,
    System,
    Updates,
}

impl Page {
    /// The words of the entry.
    pub fn label(self) -> &'static str {
        match self {
            Self::Home => "Home",
            Self::Theme => "Theme",
            Self::Layers => "Layers",
            Self::Effects => "Effects",
            Self::Modules => "Modules",
            Self::Popups => "Popups",
            Self::Launcher => "Launcher",
            Self::Library => "Library",
            Self::System => "System",
            Self::Updates => "Updates",
        }
    }

    /// Stable identifier, the one the icons and the recipes know (`overview` and `advanced` are the
    /// old ids of Home and System).
    pub fn id(self) -> &'static str {
        match self {
            Self::Home => "overview",
            Self::Theme => "theme",
            Self::Layers => "layers",
            Self::Effects => "effects",
            Self::Modules => "modules",
            Self::Popups => "popups",
            Self::Launcher => "launcher",
            Self::Library => "library",
            Self::System => "advanced",
            Self::Updates => "updates",
        }
    }

    /// What a click on the entry opens.
    pub fn target(self) -> Target {
        match self {
            Self::Home => Target::Page(Root::Home.landing()),
            Self::Library => Target::Page(Route::new(Element::Library {
                tab: LibraryTab::Themes,
                item: None,
            })),
            Self::System => Target::Page(Root::System.landing()),
            Self::Updates => Target::Page(Root::Updates.landing()),
            // The Theme page is the root of the editor.
            Self::Theme => Target::Editor(Object::Root),
            // The composition, a page of its own.
            Self::Layers => Target::Editor(Object::Composition),
            Self::Effects => Target::Editor(Object::Effects),
            Self::Modules => Target::Editor(Object::Modules),
            Self::Popups => Target::Editor(Object::Popups),
            Self::Launcher => Target::Editor(Object::Launcher),
        }
    }

    /// The pages of gloof itself, at the foot of the column: the Library, which manages the
    /// packages, System and Updates.
    pub fn at_the_foot(self) -> bool {
        matches!(self, Self::Library | Self::System | Self::Updates)
    }

    /// The entry sits under another one, as the objects sit under their section: `Layers` under
    /// `Theme`.
    pub fn nested(self) -> bool {
        self == Self::Layers
    }
}

/// What an entry opens: a page of Settings, or the editor on an object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Page(Route),
    Editor(Object),
    /// The page of one kind of popup (`flyout`): the Popups at that level.
    Popup(String),
}

/// The kinds of popup, each a line under `Popups`: its key (the
/// level of the Popups page) and its words. They are fixed: none is added or removed.
pub const POPUP_KINDS: [(&str, &str); 3] = [
    ("flyout", "Flyout"),
    ("overlay", "Overlay"),
    ("panel", "Panel"),
];

/// What the editor opens for an entry: a Bar or a Dock on its own scope (`This dock only`), the
/// page of all of a kind (the heading `Docks`) on `All docks`, every other page on all of its kind;
/// the Launcher on its options (its switch, its shortcut, `Try it`), the page its old route opened.
/// With a single Bar or Dock of its kind the page still writes for all of them
/// ([`crate::object_page::page_scope`]).
pub fn opening(object: Object) -> crate::carve::Selection {
    let launcher = object == Object::Launcher;
    let instance = matches!(object, Object::Instance { .. });
    let selection = crate::carve::Selection::new(object);
    if launcher {
        selection.with_face(crate::carve::Face::Options)
    } else if instance {
        selection.designated()
    } else {
        selection
    }
}

/// A Bar or a Dock, as the column lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnObject {
    pub kind: ObjectKind,
    /// Its identity in the configuration.
    pub name: String,
    /// What it is called (`Top bar`, `Bottom dock · Screen 2`, `Dock games`).
    pub title: String,
    /// Turned off: it is not on the desktop.
    pub off: bool,
}

/// A line of the column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Line {
    /// An entry that opens a page; `off` for the Launcher while it is off.
    Page { page: Page, off: bool },
    /// `Bars` or `Docks`: the heading of a section, which opens the page of all of its kind, with its
    /// `+`.
    Section { kind: ObjectKind },
    /// A Bar or a Dock, under its section.
    Object(ColumnObject),
    /// A kind of popup, under `Popups`: its key (`flyout`) and its words (`Flyout`).
    Popup { key: String, label: String },
}

impl Line {
    /// Stable identifier of the line (an element id of the view).
    pub fn id(&self) -> String {
        match self {
            Self::Page { page, .. } => page.id().to_owned(),
            Self::Section { kind } => format!("section-{}", kind.type_key()),
            Self::Object(object) => format!("{}-{}", object.kind.type_key(), object.name),
            Self::Popup { key, .. } => format!("popup-{key}"),
        }
    }

    /// The words of the line.
    pub fn label(&self) -> String {
        match self {
            Self::Page { page, .. } => page.label().to_owned(),
            Self::Section { kind } => kind.plural().to_owned(),
            Self::Object(object) => object.title.clone(),
            Self::Popup { label, .. } => label.clone(),
        }
    }

    /// What a click opens: the page of all of a kind for a section heading (`Docks` opens `All
    /// docks`).
    pub fn target(&self) -> Option<Target> {
        match self {
            Self::Page { page, .. } => Some(page.target()),
            Self::Section { kind } => Some(Target::Editor(Object::Type { kind: *kind })),
            Self::Object(object) => Some(Target::Editor(Object::instance(
                object.kind,
                object.name.clone(),
            ))),
            Self::Popup { key, .. } => Some(Target::Popup(key.clone())),
        }
    }

    /// `Off` at the end of the line: an object turned off, the Launcher while it is off.
    pub fn off(&self) -> bool {
        match self {
            Self::Page { off, .. } => *off,
            Self::Section { .. } | Self::Popup { .. } => false,
            Self::Object(object) => object.off,
        }
    }

    /// The line sits at the foot of the column (`System`, `Updates`).
    pub fn at_the_foot(&self) -> bool {
        matches!(self, Self::Page { page, .. } if page.at_the_foot())
    }
}

/// The words of the action that adds an object, wherever it stands: the `+` of a section,
/// the title line of the page of the Docks, the `⋯` of a Dock.
pub fn add_label(kind: ObjectKind) -> &'static str {
    match kind {
        ObjectKind::StatusBar => "Add a new bar",
        ObjectKind::Dock => "Add a new dock",
    }
}

/// The column, from the Bars and the Docks (in the order of the configuration) and the state of the
/// Launcher.
pub fn column(objects: Vec<ColumnObject>, launcher_off: bool) -> Vec<Line> {
    let page = |page: Page| Line::Page { page, off: false };
    let mut lines = vec![
        page(Page::Home),
        page(Page::Theme),
        page(Page::Layers),
        page(Page::Effects),
    ];
    for kind in [ObjectKind::StatusBar, ObjectKind::Dock] {
        lines.push(Line::Section { kind });
        lines.extend(
            objects
                .iter()
                .filter(|object| object.kind == kind)
                .cloned()
                .map(Line::Object),
        );
    }
    lines.push(page(Page::Modules));
    lines.push(page(Page::Popups));
    lines.extend(POPUP_KINDS.map(|(key, label)| Line::Popup {
        key: key.to_owned(),
        label: label.to_owned(),
    }));
    lines.push(Line::Page {
        page: Page::Launcher,
        off: launcher_off,
    });
    lines.extend([Page::Library, Page::System, Page::Updates].map(page));
    lines
}

/// What the window shows: a page of Settings, or the editor on an object.
#[derive(Clone, Copy, Debug)]
pub enum Showing<'a> {
    Page(&'a Route),
    Editor(&'a Object),
}

/// The line the window lights for what it shows: the page's entry, the Bar or the Dock edited (or the
/// one a module of it stands in), the first of its kind for the page of all of them, the Theme for the
/// root of the editor and the advanced management of the Theme, `Modules` for a module type. `None`
/// where no line stands for it: an Effect, the page of all the Docks when there is none.
pub fn lit(lines: &[Line], showing: Showing<'_>) -> Option<usize> {
    let page_line = |wanted: Page| {
        lines
            .iter()
            .position(|line| matches!(line, Line::Page { page, .. } if *page == wanted))
    };
    match showing {
        Showing::Page(route) => match Root::of(route)? {
            Root::Home => page_line(Page::Home),
            Root::Library => page_line(Page::Library),
            Root::System => page_line(Page::System),
            Root::Updates => page_line(Page::Updates),
            Root::Carve => page_line(Page::Theme),
            Root::Composition => page_line(Page::Layers),
        },
        Showing::Editor(object) => match object {
            Object::Root => page_line(Page::Theme),
            Object::Composition => page_line(Page::Layers),
            Object::Modules | Object::ModuleType { .. } | Object::AllModules => {
                page_line(Page::Modules)
            }
            Object::Popups => page_line(Page::Popups),
            Object::Launcher => page_line(Page::Launcher),
            Object::Effects => page_line(Page::Effects),
            Object::Instance { kind, name }
            | Object::Module {
                kind,
                instance: name,
                ..
            } => lines.iter().position(|line| {
                matches!(line, Line::Object(object) if object.kind == *kind && object.name == *name)
            }),
            // The page of all the Docks belongs to the heading `Docks`, which opens it.
            Object::Type { kind } => lines
                .iter()
                .position(|line| matches!(line, Line::Section { kind: own } if own == kind)),
            // The page of an Effect is one of the list.
            Object::Effect { .. } => page_line(Page::Effects),
        },
    }
}

/// The line of the kind of popup `key` (`flyout`), which the page of that level lights.
pub fn lit_popup(lines: &[Line], key: &str) -> Option<usize> {
    lines
        .iter()
        .position(|line| matches!(line, Line::Popup { key: own, .. } if own == key))
}

impl SettingsModel {
    /// The column of the draft: the Bars and the Docks by their names (with their screen where the
    /// edge is taken on several, `monitors` from the core's snapshot; none offline), `Off` on what is
    /// turned off. Nothing marks an unsaved change there: `Save` lists them (owner's review of 26 Nov).
    pub fn column(&self, monitors: &[MonitorInfo]) -> Vec<Line> {
        let config = self.config().draft();
        let mut objects = Vec::new();
        for kind in [ObjectKind::StatusBar, ObjectKind::Dock] {
            for name in crate::nav::object_instances(config, kind) {
                objects.push(ColumnObject {
                    kind,
                    title: crate::objects::instance_title_on(
                        self.registry(),
                        config,
                        kind,
                        &name,
                        monitors,
                    ),
                    off: crate::objects::instance_in_standby(config, kind, &name),
                    name,
                });
            }
        }
        column(objects, crate::options::launcher_is_off(config))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BAR: ObjectKind = ObjectKind::StatusBar;
    const DOCK: ObjectKind = ObjectKind::Dock;

    fn object(kind: ObjectKind, name: &str, title: &str) -> ColumnObject {
        ColumnObject {
            kind,
            name: name.to_owned(),
            title: title.to_owned(),
            off: false,
        }
    }

    fn labels(lines: &[Line]) -> Vec<String> {
        lines.iter().map(Line::label).collect()
    }

    #[test]
    fn with_no_object_the_sections_keep_their_title_and_their_plus() {
        let lines = column(Vec::new(), false);
        assert_eq!(
            labels(&lines),
            [
                "Home", "Theme", "Layers", "Effects", "Bars", "Docks", "Modules", "Popups",
                "Flyout", "Overlay", "Panel", "Launcher", "Library", "System", "Updates"
            ]
        );
        // Each kind of popup is a line of its own under `Popups`, which lights it.
        assert_eq!(lines[8].target(), Some(Target::Popup("flyout".to_owned())));
        assert_eq!(lit_popup(&lines, "panel"), Some(10));
        assert_eq!(lines[4], Line::Section { kind: BAR });
        assert_eq!(lines[5], Line::Section { kind: DOCK });
        // A heading opens the page of all of its kind; its `+` adds.
        assert_eq!(
            lines[4].target(),
            Some(Target::Editor(Object::Type { kind: BAR }))
        );
        assert_eq!(
            lines[5].target(),
            Some(Target::Editor(Object::Type { kind: DOCK }))
        );
        assert_eq!(add_label(BAR), "Add a new bar");
        assert_eq!(add_label(DOCK), "Add a new dock");
    }

    #[test]
    fn one_object_is_listed_under_its_plural_section() {
        let lines = column(vec![object(DOCK, "dock", "Bottom dock")], false);
        assert_eq!(
            labels(&lines)[4..7],
            ["Bars", "Docks", "Bottom dock"].map(str::to_owned)
        );
        assert_eq!(
            lines[6].target(),
            Some(Target::Editor(Object::instance(DOCK, "dock")))
        );
    }

    #[test]
    fn several_objects_keep_the_order_of_the_file_under_their_kind() {
        let mut off = object(DOCK, "dock-2", "Left dock");
        off.off = true;
        let lines = column(
            vec![
                object(DOCK, "dock", "Bottom dock"),
                object(BAR, "bar", "Top bar"),
                off,
                object(BAR, "bar-2", "Bottom bar"),
            ],
            false,
        );
        assert_eq!(
            labels(&lines)[4..10],
            [
                "Bars",
                "Top bar",
                "Bottom bar",
                "Docks",
                "Bottom dock",
                "Left dock"
            ]
            .map(str::to_owned)
        );
        // An object turned off says `Off`; the others say nothing.
        let offs: Vec<bool> = lines.iter().map(Line::off).collect();
        assert_eq!(offs.iter().filter(|off| **off).count(), 1);
        assert!(lines[9].off());
    }

    #[test]
    fn the_launcher_says_off_while_it_is_off() {
        let launcher = |lines: &[Line]| {
            lines
                .iter()
                .find(|line| line.label() == "Launcher")
                .unwrap()
                .off()
        };
        assert!(launcher(&column(Vec::new(), true)));
        assert!(!launcher(&column(Vec::new(), false)));
    }

    #[test]
    fn every_page_opens_what_it_says_and_library_system_and_updates_sit_at_the_foot() {
        let lines = column(Vec::new(), false);
        let target = |page: Page| page.target();
        assert_eq!(target(Page::Theme), Target::Editor(Object::Root));
        assert_eq!(target(Page::Layers), Target::Editor(Object::Composition));
        assert!(Page::Layers.nested() && !Page::Theme.nested());
        assert_eq!(target(Page::Modules), Target::Editor(Object::Modules));
        assert_eq!(target(Page::Popups), Target::Editor(Object::Popups));
        assert_eq!(target(Page::Launcher), Target::Editor(Object::Launcher));
        assert_eq!(
            target(Page::Home),
            Target::Page(Route::new(Element::Overview))
        );
        assert_eq!(
            target(Page::System),
            Target::Page(Route::new(Element::Advanced))
        );
        assert_eq!(
            target(Page::Updates),
            Target::Page(Route::new(Element::Updates))
        );
        let foot: Vec<String> = lines
            .iter()
            .filter(|line| line.at_the_foot())
            .map(Line::label)
            .collect();
        assert_eq!(foot, ["Library", "System", "Updates"]);
        // No line says what the column no longer has.
        for gone in ["Carve", "Composition", "All", "All docks", "All bars"] {
            assert!(!labels(&lines).iter().any(|label| label == gone), "{gone}");
        }
        let mut ids: Vec<String> = lines.iter().map(Line::id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), lines.len(), "unique ids");
    }

    #[test]
    fn the_window_lights_the_line_of_what_it_shows() {
        let lines = column(
            vec![
                object(BAR, "bar", "Top bar"),
                object(DOCK, "dock", "Bottom dock"),
            ],
            false,
        );
        let at = |showing: Showing<'_>| lit(&lines, showing).map(|index| lines[index].label());
        let editor = |object: Object| at(Showing::Editor(&object));
        assert_eq!(editor(Object::Root).as_deref(), Some("Theme"));
        assert_eq!(editor(Object::Composition).as_deref(), Some("Layers"));
        assert_eq!(
            editor(Object::instance(DOCK, "dock")).as_deref(),
            Some("Bottom dock")
        );
        assert_eq!(
            editor(Object::module(
                BAR,
                "bar",
                crate::objects::Zone::Center,
                0,
                "clock"
            ))
            .as_deref(),
            Some("Top bar")
        );
        assert_eq!(
            editor(Object::module_type("clock")).as_deref(),
            Some("Modules")
        );
        assert_eq!(editor(Object::AllModules).as_deref(), Some("Modules"));
        assert_eq!(editor(Object::Launcher).as_deref(), Some("Launcher"));
        assert_eq!(editor(Object::Popups).as_deref(), Some("Popups"));
        assert_eq!(
            editor(Object::Type { kind: DOCK }).as_deref(),
            Some("Docks")
        );
        assert_eq!(editor(Object::Type { kind: BAR }).as_deref(), Some("Bars"));
        // The heading stands for the page of all of its kind even with no object.
        assert_eq!(
            lit(
                &column(Vec::new(), false),
                Showing::Editor(&Object::Type { kind: DOCK })
            ),
            Some(5)
        );
        assert_eq!(editor(Object::effect("glow")).as_deref(), Some("Effects"));
        assert_eq!(editor(Object::Effects).as_deref(), Some("Effects"));
        let page = |element: Element| at(Showing::Page(&Route::new(element)));
        assert_eq!(page(Element::Overview).as_deref(), Some("Home"));
        assert_eq!(page(Element::Licenses).as_deref(), Some("System"));
        assert_eq!(
            page(Element::Library {
                tab: LibraryTab::Setups,
                item: None
            })
            .as_deref(),
            Some("Library")
        );
        assert_eq!(page(Element::Updates).as_deref(), Some("Updates"));
    }

    #[test]
    fn an_object_opens_on_its_own_scope_and_a_heading_on_all_of_its_kind() {
        use crate::carve::{Face, Selection};
        use crate::options::Scope;
        // A Dock or a Bar of the column is `This dock only`...
        let dock = opening(Object::instance(DOCK, "dock"));
        assert_eq!(
            dock,
            Selection::new(Object::instance(DOCK, "dock")).designated()
        );
        assert_eq!(dock.scope(), Scope::Here);
        assert_eq!(opening(Object::instance(BAR, "top")).scope(), Scope::Here);
        // ...and a heading is `All docks` / `All bars`.
        for kind in [BAR, DOCK] {
            let heading = opening(Object::Type { kind });
            assert_eq!(heading, Selection::new(Object::Type { kind }));
            assert_eq!(heading.scope(), Scope::All);
        }
        assert_eq!(opening(Object::Modules).scope(), Scope::All);
        assert_eq!(opening(Object::Root), Selection::root());
        let launcher = opening(Object::Launcher);
        assert_eq!(launcher.face(), Face::Options);
        // The same page as the old route of the Launcher.
        assert_eq!(
            crate::route::legacy::resolve_path("objects/launcher", None),
            crate::route::legacy::Landing::Carve(launcher)
        );
    }

    #[test]
    fn every_old_route_lands_on_an_entry_of_the_column() {
        use crate::route::legacy::{Landing, resolve_path};
        let lines = column(
            vec![
                object(BAR, "top", "Top bar"),
                object(DOCK, "main", "Bottom dock"),
            ],
            false,
        );
        let entry = |path: &str| {
            let landing = resolve_path(path, Some("gloof"));
            let index = match &landing {
                Landing::Page(route) => lit(&lines, Showing::Page(route)),
                Landing::Carve(selection) => lit(&lines, Showing::Editor(selection.object())),
            };
            index.map(|index| lines[index].label())
        };
        for (path, expected) in [
            // The Launcher commands of the core (`Customize: …`), the tray, the Dock menu.
            ("overview", "Home"),
            ("home", "Home"),
            ("objects/status-bars", "Bars"),
            ("objects/docks", "Docks"),
            ("appearance/theme", "Theme"),
            ("library/themes", "Library"),
            ("library/modules", "Library"),
            ("library/effects", "Library"),
            ("updates", "Updates"),
            ("advanced", "System"),
            ("system/licenses", "System"),
            ("objects/docks/main/modules", "Bottom dock"),
            ("objects/status-bars/top/appearance", "Top bar"),
            ("objects/docks/*", "Docks"),
            ("objects/launcher", "Launcher"),
            ("objects/module-defaults", "Modules"),
            ("objects/module-defaults/battery", "Modules"),
            // The editor's old pages: the Theme page, and the composition, now `Layers`.
            ("carve", "Theme"),
            ("appearance", "Layers"),
            ("library/themes#composition", "Layers"),
            ("library/layers", "Layers"),
            ("appearance/theme#foundations", "Theme"),
            ("appearance/theme#palette.primary", "Theme"),
            ("appearance/theme#surfaces.flyout", "Popups"),
            ("appearance/theme#dock.items", "Docks"),
            ("appearance/theme#modules.cpu", "Modules"),
            ("library/setups", "Library"),
            ("library/layouts", "Library"),
        ] {
            assert_eq!(entry(path).as_deref(), Some(expected), "{path}");
        }
    }
}
