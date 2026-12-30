//! The Settings route model: root, item, node.
//!
//! Every page is addressable. A route serves the bridges (the Library's sheets, a deep link), the
//! current page (the history is [`crate::history`]) and the Settings launch arguments.
//!
//! - The **root** is the top-level entry: Home, Library, Updates, System. Settings shows these four
//!   as its [`Root`]s. Objects and Appearance moved to Carve and survive here as
//!   aliases only: their old paths resolve through [`legacy`].
//! - The **item** is what the root opens: a Library tab and possibly a sheet.
//! - The **node** is optional: a registry tree id (R4 of the compatibility guide, for example `dock`
//!   or `bar.modules`), which the old Theme paths named and Carve reads as an object and a part.
//!
//! A route cannot be inconsistent: the root is deduced from the item.

use std::fmt;

use crate::catalog::UsageFilter;

pub mod legacy;

/// The roots of the window: the pages of Settings that are not the editor's. The
/// column of the full window lists them among the objects ([`crate::column`]).
///
/// `Carve` and `Composition` are the old routes of the editor's page and of its composition:
/// they still parse, and the window shows the `Theme` page for both, the root of the editor. They are
/// no entry of the column any more, and neither is in the router: the shell holds the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Root {
    Home,
    Library,
    Updates,
    System,
    Carve,
    Composition,
}

impl Root {
    /// The pages of Settings, in the order of the column: Home, then Library, Updates and System
    /// (the editor's pages are entries of [`crate::column`]).
    pub const ALL: [Root; 4] = [Root::Home, Root::Library, Root::Updates, Root::System];

    pub fn label(self) -> &'static str {
        match self {
            Self::Home => "Home",
            Self::Library => "Library",
            Self::Updates => "Updates",
            Self::System => "System",
            // Both land on the Theme page.
            Self::Carve | Self::Composition => "Theme",
        }
    }

    /// Stable identifier (serves as the view's element identifier). The old ids stay: `overview`
    /// and `advanced` are the page ids the icons and the recipes know.
    pub fn id(self) -> &'static str {
        match self {
            Self::Home => "overview",
            Self::Library => "library",
            Self::Updates => "updates",
            Self::System => "advanced",
            Self::Carve => "carve",
            Self::Composition => "composition",
        }
    }

    /// The page a click on the root leads to.
    pub fn landing(self) -> Route {
        Route::new(match self {
            Self::Home => Element::Overview,
            Self::Library => Element::Library {
                tab: LibraryTab::Themes,
                item: None,
            },
            Self::Updates => Element::Updates,
            Self::System => Element::Advanced,
            Self::Carve => Element::Carve,
            Self::Composition => Element::Composition,
        })
    }

    /// The root a route belongs to; `None` for the pages Carve took over (Objects, Appearance).
    pub fn of(route: &Route) -> Option<Self> {
        route.element().root()
    }
}

/// The three views of an object instance: Properties, Modules, and Appearance, a
/// bridge with no editable value to the type's global Theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InstanceTab {
    Properties,
    Modules,
    Appearance,
}

impl InstanceTab {
    pub const ALL: [InstanceTab; 3] = [Self::Properties, Self::Modules, Self::Appearance];

    fn slug(self) -> &'static str {
        match self {
            Self::Properties => "properties",
            Self::Modules => "modules",
            Self::Appearance => "appearance",
        }
    }

    fn from_slug(slug: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tab| tab.slug() == slug)
    }
}

/// What the Status bars or Docks list opens: "Defaults" (the type's default
/// values), or an instance.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ObjectTarget {
    /// "Defaults": the type's default values.
    All,
    Instance {
        name: String,
        tab: InstanceTab,
    },
}

/// The Library tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LibraryTab {
    /// The base Themes: one is chosen at a time.
    Themes,
    /// The layers: a few settings stacked on the base Theme, in order.
    Layers,
    Effects,
    Modules,
    /// A whole desktop that can be tried on, shared and remixed. It replaces the
    /// `Layouts` tab: `library/layouts` is a permanent alias of `library/setups`.
    Setups,
}

impl LibraryTab {
    pub const ALL: [LibraryTab; 5] = [
        Self::Themes,
        Self::Layers,
        Self::Effects,
        Self::Modules,
        Self::Setups,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Themes => "Themes",
            Self::Layers => "Layers",
            Self::Effects => "Effects",
            Self::Modules => "Modules",
            Self::Setups => "Shared desktops",
        }
    }

    fn slug(self) -> &'static str {
        match self {
            Self::Themes => "themes",
            Self::Layers => "layers",
            Self::Effects => "effects",
            Self::Modules => "modules",
            Self::Setups => "setups",
        }
    }

    /// The tab of a path segment. `layouts`, the former name of Setups, still reads: old
    /// links, the Launcher and recipes write it, and aliases are permanent (see
    /// [`legacy`](crate::route::legacy)).
    fn from_slug(slug: &str) -> Option<Self> {
        match slug {
            "layouts" => Some(Self::Setups),
            _ => Self::ALL.into_iter().find(|tab| tab.slug() == slug),
        }
    }
}

/// The item of a route: what the section opens.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Element {
    Overview,
    // The six items below were the Objects pages of Settings. The pages are gone (gate 4G1):
    // Carve's `Options` face edits what they edited. The items stay **parse-only**: the old
    // `objects/…` paths still read (the Launcher commands of the core, the Dock menus, the tray and
    // saved links write them, and aliases are permanent), and
    // [`legacy::resolve`](crate::route::legacy::resolve) lands each of them in Carve. Nothing
    // navigates to one; the shell asserts it.
    /// Parse-only: Objects › Status bars. `None`: the list.
    StatusBars(Option<ObjectTarget>),
    /// Parse-only: Objects › Docks. `None`: the list.
    Docks(Option<ObjectTarget>),
    /// Parse-only: Objects › Switcher, which never arrived.
    Switcher,
    /// Parse-only: Objects › Island, which never arrived.
    Island,
    /// Parse-only: Objects › Launcher, the keyboard launcher; Carve's Launcher object.
    Launcher,
    /// Parse-only: Objects › Module defaults, possibly for a Module type.
    ModuleDefaults(Option<String>),
    /// Parse-only: Appearance › Composition, which is the `Composition` page of Carve now.
    Composition,
    /// Parse-only: Appearance › Theme, possibly a specific document. The Launcher commands of the
    /// core write it; Carve's `Look` (or the Library sheet of a Theme) answers.
    Theme {
        document: Option<String>,
    },
    /// Parse-only: Appearance › Effects, possibly an Effect. The Launcher commands of the core write
    /// it; the Library or the page of the Effect in Carve answers.
    Effects {
        effect: Option<String>,
    },
    /// Library, a tab and possibly a sheet.
    Library {
        tab: LibraryTab,
        item: Option<String>,
    },
    /// System › Updates: the version, the offered update and the last transaction.
    Updates,
    Advanced,
    /// System › About › Third-party licenses: the components gloof ships and their
    /// licenses. A child page of System: its root is [`Root::System`], its header a breadcrumb.
    Licenses,
    /// Carve, the editor, as a page of the window. Unlike the parse-only items above it is a
    /// page: its root is [`Root::Carve`]. The route does not say what Carve edits, the selection of
    /// the editor does; as an alias, [`legacy::resolve`](crate::route::legacy::resolve) lands
    /// `carve` on the root of the editor. Nothing navigates to it yet (the window shows Carve by its
    /// mode): the shell asserts it, like the parse-only items.
    Carve,
}

impl Element {
    /// The root this item is on; `None` for the items Carve took over.
    pub fn root(&self) -> Option<Root> {
        match self {
            Self::Overview => Some(Root::Home),
            Self::Carve => Some(Root::Carve),
            Self::Library { .. } => Some(Root::Library),
            Self::Updates => Some(Root::Updates),
            Self::Advanced | Self::Licenses => Some(Root::System),
            Self::Composition => Some(Root::Composition),
            Self::StatusBars(_)
            | Self::Docks(_)
            | Self::Switcher
            | Self::Island
            | Self::Launcher
            | Self::ModuleDefaults(_)
            | Self::Theme { .. }
            | Self::Effects { .. } => None,
        }
    }
}

/// An addressable page: an item and, optionally, a registry tree node.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Route {
    element: Element,
    node: Option<String>,
    /// The usage filter a Library page opens on (`?usage=in-use`); `None` keeps the one in place.
    usage: Option<UsageFilter>,
}

/// The Effect an old link names, as it is called now: Dock unpin (`gloof-dock-unpin`) was merged
/// into Dock app response, whose page now holds its Unpin and Ungroup, and Dock attention glow
/// (`gloof-dock-attention`) into it too, whose page now holds its Attention. A route saved
/// before, or typed by hand, lands there instead of on an Effect that is not installed.
fn current_effect_id(id: &str) -> &str {
    match id {
        "gloof-dock-unpin" | "gloof-dock-poof" | "gloof-dock-attention" => {
            "gloof-dock-app-response"
        }
        other => other,
    }
}

impl Route {
    pub fn new(element: Element) -> Self {
        Self {
            element,
            node: None,
            usage: None,
        }
    }

    /// The same page opened on the usage filter `usage` (a Library tab).
    pub fn with_usage(mut self, usage: UsageFilter) -> Self {
        self.usage = Some(usage);
        self
    }

    pub fn usage(&self) -> Option<UsageFilter> {
        self.usage
    }

    pub fn with_node(mut self, node: impl Into<String>) -> Self {
        self.node = Some(node.into());
        self
    }

    pub fn element(&self) -> &Element {
        &self.element
    }

    pub fn node(&self) -> Option<&str> {
        self.node.as_deref()
    }

    /// The stable textual form, which makes the page addressable: `appearance/theme/violet#dock`.
    pub fn to_path(&self) -> String {
        let mut path = match &self.element {
            Element::Overview => "home".to_owned(),
            Element::StatusBars(target) => objects_path("status-bars", target.as_ref()),
            Element::Docks(target) => objects_path("docks", target.as_ref()),
            Element::Switcher => "objects/switcher".to_owned(),
            Element::Island => "objects/island".to_owned(),
            Element::Launcher => "objects/launcher".to_owned(),
            Element::ModuleDefaults(None) => "objects/module-defaults".to_owned(),
            Element::ModuleDefaults(Some(module)) => format!("objects/module-defaults/{module}"),
            Element::Composition => "appearance".to_owned(),
            Element::Theme { document: None } => "appearance/theme".to_owned(),
            Element::Theme {
                document: Some(document),
            } => format!("appearance/theme/{document}"),
            Element::Effects { effect: None } => "appearance/effects".to_owned(),
            Element::Effects {
                effect: Some(effect),
            } => format!("appearance/effects/{effect}"),
            Element::Library { tab, item: None } => format!("library/{}", tab.slug()),
            Element::Library {
                tab,
                item: Some(item),
            } => format!("library/{}/{item}", tab.slug()),
            Element::Updates => "updates".to_owned(),
            Element::Advanced => "system".to_owned(),
            Element::Licenses => "system/licenses".to_owned(),
            Element::Carve => "carve".to_owned(),
        };
        if let Some(usage) = self.usage {
            path.push_str("?usage=");
            path.push_str(usage.id());
        }
        if let Some(node) = &self.node {
            path.push('#');
            path.push_str(node);
        }
        path
    }

    /// Reads the textual form produced by [`Route::to_path`], and the old paths too: `overview` and
    /// `advanced` stay accepted forever (Home and System), since the core, the tray and the
    /// Dock menus still write them.
    pub fn from_path(path: &str) -> Result<Self, RouteParseError> {
        let (page, node) = match path.split_once('#') {
            Some((page, node)) if !node.is_empty() => (page, Some(node)),
            Some((page, _)) => (page, None),
            None => (path, None),
        };
        let (page, usage) = match page.split_once('?') {
            Some((page, query)) => {
                let id = query
                    .strip_prefix("usage=")
                    .ok_or_else(|| RouteParseError {
                        path: path.to_owned(),
                    })?;
                let usage = UsageFilter::from_id(id).ok_or_else(|| RouteParseError {
                    path: path.to_owned(),
                })?;
                (page, Some(usage))
            }
            None => (page, None),
        };
        let segments: Vec<&str> = page.split('/').collect();
        let invalid = || RouteParseError {
            path: path.to_owned(),
        };
        if segments.iter().any(|segment| segment.is_empty()) {
            return Err(invalid());
        }
        let element = match segments.as_slice() {
            ["home" | "overview"] => Element::Overview,
            ["updates"] => Element::Updates,
            ["system" | "advanced"] => Element::Advanced,
            ["system", "licenses"] => Element::Licenses,
            ["carve"] => Element::Carve,
            ["objects", "status-bars", rest @ ..] => {
                Element::StatusBars(parse_target(rest).ok_or_else(invalid)?)
            }
            ["objects", "docks", rest @ ..] => {
                Element::Docks(parse_target(rest).ok_or_else(invalid)?)
            }
            ["objects", "switcher"] => Element::Switcher,
            ["objects", "island"] => Element::Island,
            ["objects", "launcher"] => Element::Launcher,
            ["objects", "module-defaults"] => Element::ModuleDefaults(None),
            ["objects", "module-defaults", module] => {
                Element::ModuleDefaults(Some((*module).to_owned()))
            }
            ["appearance"] => Element::Composition,
            ["appearance", "theme"] => Element::Theme { document: None },
            ["appearance", "theme", document] => Element::Theme {
                document: Some((*document).to_owned()),
            },
            ["appearance", "effects"] => Element::Effects { effect: None },
            ["appearance", "effects", effect] => Element::Effects {
                effect: Some(current_effect_id(effect).to_owned()),
            },
            ["library", tab] => Element::Library {
                tab: LibraryTab::from_slug(tab).ok_or_else(invalid)?,
                item: None,
            },
            ["library", tab, item] => {
                let tab = LibraryTab::from_slug(tab).ok_or_else(invalid)?;
                let item = if tab == LibraryTab::Effects {
                    current_effect_id(item)
                } else {
                    item
                };
                Element::Library {
                    tab,
                    item: Some(item.to_owned()),
                }
            }
            _ => return Err(invalid()),
        };
        Ok(Self {
            element,
            node: node.map(str::to_owned),
            usage,
        })
    }
}

fn objects_path(slug: &str, target: Option<&ObjectTarget>) -> String {
    match target {
        None => format!("objects/{slug}"),
        Some(ObjectTarget::All) => format!("objects/{slug}/*"),
        Some(ObjectTarget::Instance {
            name,
            tab: InstanceTab::Properties,
        }) => format!("objects/{slug}/{name}"),
        Some(ObjectTarget::Instance { name, tab }) => {
            format!("objects/{slug}/{name}/{}", tab.slug())
        }
    }
}

/// `Some(None)`: the list; `Some(Some(_))`: a target; `None`: invalid form.
fn parse_target(rest: &[&str]) -> Option<Option<ObjectTarget>> {
    match rest {
        [] => Some(None),
        ["*"] => Some(Some(ObjectTarget::All)),
        [name] => Some(Some(ObjectTarget::Instance {
            name: (*name).to_owned(),
            tab: InstanceTab::Properties,
        })),
        [name, tab] => Some(Some(ObjectTarget::Instance {
            name: (*name).to_owned(),
            tab: InstanceTab::from_slug(tab)?,
        })),
        _ => None,
    }
}

/// The textual form of a route is invalid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RouteParseError {
    pub path: String,
}

impl fmt::Display for RouteParseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "invalid route \"{}\"", self.path)
    }
}

impl std::error::Error for RouteParseError {}

// ---------------------------------------------------------------------------------------------
// The current route
// ---------------------------------------------------------------------------------------------

/// The route of the page of Settings the window is on. It has no history of its own any more: the
/// one history of the window, pages and steps of Carve in the order they were lived, is
/// [`crate::history`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Router {
    current: Route,
}

impl Default for Router {
    fn default() -> Self {
        Self::new(Route::new(Element::Overview))
    }
}

impl Router {
    pub fn new(start: Route) -> Self {
        Self { current: start }
    }

    pub fn current(&self) -> &Route {
        &self.current
    }

    /// Opens a page. A route identical to the current one does nothing and returns `false`.
    pub fn navigate(&mut self, route: Route) -> bool {
        if route == self.current {
            return false;
        }
        self.current = route;
        true
    }

    /// Changes the current route: following the visible node in a scrolling page, closing a sheet,
    /// or putting the window back on a place of the history.
    pub fn replace(&mut self, route: Route) {
        self.current = route;
    }
}
