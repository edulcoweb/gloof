//! Carve's selection model: what the editor edits, and how it follows the route.
//!
//! Carve is the compact mode of the Settings window; Settings is its full mode. One
//! window, one state: the model below has no notion of window, so nothing has to be synchronized
//! when the window grows or shrinks. A [`Selection`] is the funnel of the editor (object › part ›
//! state) plus the [`Face`] it is seen through:
//!
//! | Level  | Identity                                                      | Example                   |
//! | ------ | ------------------------------------------------------------- | ------------------------- |
//! | object | an [`Object`]: the `Objects` root, the Launcher, a type, a named instance of a [`ObjectKind`], the popups, the list of the modules, what all the modules share, a module placed in one (zone and index, like [`crate::objects::Occurrence`]) or a module type | the Dock `main` |
//! | part   | a registry node id of the Theme, one level under the object's node (two where the funnel goes down twice, see below; a module also has the nodes the Dock and the Status bar keep for it) | `dock.items`, `modules.cpu.chip`, `surfaces.flyout.background`, `dock.modules.applications.indicators` |
//! | state  | a free key (`rest`, `attention`): the registry has no state ids yet | `attention`               |
//!
//! Identities are the ones the rest of the model already uses: [`ObjectKind`] and the instance
//! `name` of `objects.rs`, [`Zone`], and the registry node ids of `theme_editor`. Nothing
//! new is invented, except the state key.
//!
//! # Two levels of parts
//!
//! A part is **one** node of the Theme, so a selection holds one part. It is the node one segment under
//! the object's node (`dock.items`), except where the funnel goes down twice, where it is a node two
//! segments under it:
//!
//! - the popups go down twice: `Flyout` (`surfaces.flyout`), then `Background · Frame ·
//!   Geometry · Items` (`surfaces.flyout.background`). [`Selection::up`] climbs the second level
//!   back to the first, and the breadcrumb has both;
//! - a module goes down in three places: its own nodes (`modules.applications.icons`),
//!   and the ones the Dock and the Status bar keep for it, `dock.modules.<segment>` and
//!   `bar.modules.<segment>`. A node of the Dock that has nodes below it is a container, and its
//!   children are the parts (`Indicators`, then `Open window`); one that has settings only is a part
//!   itself (`bar.modules.applications`, `dock.modules.tray`). Variations the template generated
//!   (`dock.modules.separator`) are not parts: they are the keys a module writes in the layer of
//!   the object it is placed in.
//!
//! The Dock and the Status bar have no module among their parts: `dock.modules` is no part, and no
//! part is under it.
//!
//! A route is coarser: it reads back the first level only (`appearance/theme#surfaces.flyout.background`
//! is the Flyout).
//!
//! Which nodes are parts (and which of them have sub-parts) is the registry's and the funnel's to
//! say ([`crate::theme_editor::look::Funnel`]): the selection only keeps the id and bounds it.
//!
//! # The old routes
//!
//! No page of Settings shows a selection any more: the Objects and Appearance pages are gone. A
//! selection is still **read** from the old paths, which are aliases for good (the Launcher
//! commands of the core, the Dock menus, saved links): [`Selection::try_from_route`] reads a route.
//! The mapping is deliberately coarse, because a route carries no zone, index or state:
//!
//! - the Objects pages (`objects/docks/main`, `objects/launcher`…) read as the object on `Options`, the
//!   Theme page and its node (`appearance/theme#dock.items`) as the type and its part on `Look`;
//! - a route that only names the type reads as [`Object::Type`];
//! - a route that shows nothing Carve edits (Library, Updates, Overview…) falls back to the `Objects`
//!   root without failing: [`Selection::try_from_route`] tells the two cases apart.
//!
//! # The face
//!
//! `Look` writes the Theme, `Options` the configuration. The part and the state only exist in `Look`
//! (`Options` has no Theme parts). Switching to `Options` therefore **does not drop** them: they stay
//! on the selection, dormant, hidden by [`Selection::part`] and [`Selection::state`], and they are
//! back when the face returns to `Look`. They are cleared as soon as the object changes, which is the
//! only moment they could stop being valid.
//!
//! A Bar, a Dock, a placed module and their « all of the kind » pages have **one page**
//! ([`Object::has_object_page`], [`crate::object_page`]): behaviour and appearance together. The
//! face is no notion of theirs any more: they have a single face, `Look`, under which their Theme
//! parts stay reachable, and their configuration rows are on the same page. A selection that still
//! says `Options` for one of them (an old route, a saved selection) reads as their page
//! ([`Selection::face`]). The Launcher keeps its two faces, and the Effects and the Popups their one.
//!
//! # The scope
//!
//! The page of such an object writes for all the objects of its kind or for this one only, the same
//! for its configuration and its Theme: [`Selection::scope`]. A selection opens on all of
//! them (« parent first »), except when the object was designated on the desktop
//! ([`Selection::designated`]). The scope that applies also depends on how many objects of the kind
//! there are: [`crate::object_page`] says it.
//!
//! The selection is plain data (`Serialize`), so the UI preferences can remember it later.

use serde::{Deserialize, Serialize};

use crate::nav::ObjectKind;
use crate::objects::Zone;
use crate::options::Scope;
use crate::route::{Element, InstanceTab, ObjectTarget, Route};

// ---------------------------------------------------------------------------------------------
// Module type names
// ---------------------------------------------------------------------------------------------

/// The four Modules whose registry node (`modules.<segment>`) is not named like their type in the
/// configuration: `(registry segment, configuration type)`. The registry carries the same fact as
/// the `key` of those nodes (`modules.tray` has `key = "systray"`); a test reads it back from the
/// compiled registry, so the two cannot drift.
const RENAMED_MODULES: [(&str, &str); 4] = [
    ("active-window", "active_window"),
    ("system-menu", "system_menu"),
    ("tray", "systray"),
    ("windows-update", "windows_update"),
];

/// The module type the **configuration** holds for a registry segment (`tray` → `systray`,
/// `active-window` → `active_window`); any other name is its own. It is the form a [`Object::Module`]
/// keeps, because a selection edits the configuration draft first. A type already in that form
/// comes back unchanged.
pub fn config_module_type(name: &str) -> &str {
    RENAMED_MODULES
        .iter()
        .find_map(|(segment, config)| (*segment == name).then_some(*config))
        .unwrap_or(name)
}

/// The segment of the **registry** (the Theme, the desktop's tags: `modules.tray.chip`) for a
/// module type of the configuration: the inverse of [`config_module_type`], and the form every Theme
/// node is built from.
pub fn registry_module_segment(name: &str) -> &str {
    RENAMED_MODULES
        .iter()
        .find_map(|(segment, config)| (*config == name).then_some(*segment))
        .unwrap_or(name)
}

/// The two faces of a selection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Face {
    /// The Theme: parts, states, layers and Effects. The face Carve opens on the first time.
    #[default]
    Look,
    /// The configuration: the properties of an object, the options of a module, the Launcher.
    Options,
}

impl Face {
    pub const ALL: [Face; 2] = [Face::Look, Face::Options];

    pub fn label(self) -> &'static str {
        match self {
            Self::Look => "Appearance",
            Self::Options => "Behavior",
        }
    }

    /// The other face.
    pub fn other(self) -> Self {
        match self {
            Self::Look => Self::Options,
            Self::Options => Self::Look,
        }
    }
}

/// How deep the funnel goes: what [`Selection::up`] climbs back from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    /// Nothing selected: the `Objects` root.
    Root,
    Object,
    Part,
    State,
}

/// The level of the Theme a page writes: the one that carries the name of what was
/// designated, all its likes included, or a narrower one the user entered. Entering a level writes
/// nothing; the segment of `Applies to` changes it and never the object. Only the popups have such
/// segments left: what differs on an object is a layer, not a level.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reach {
    /// `All popups`, `Every Separator`: the parent, where every page arrives.
    #[default]
    Parent,
    /// A level under the parent, by its key: a popup (`flyout`, `overlay`, `panel`). Which keys exist
    /// is the registry's to say ([`crate::theme_editor::look::reach_levels`]). In the layer of a
    /// Dock or a Status bar, the page of a module also writes at the level of that object (`dock`,
    /// `bar`): the funnel derives it, a selection never holds it.
    Narrow(String),
}

impl Reach {
    /// The narrower level `key`.
    pub fn narrow(key: impl Into<String>) -> Self {
        Self::Narrow(key.into())
    }

    /// The parent level, which is what a selection serializes without saying so.
    pub fn is_parent(&self) -> bool {
        matches!(self, Self::Parent)
    }

    /// The key of the narrower level, `None` at the parent.
    pub fn key(&self) -> Option<&str> {
        match self {
            Self::Parent => None,
            Self::Narrow(key) => Some(key),
        }
    }
}

/// A concrete thing of the desktop, or none.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Object {
    /// Nothing selected: the `Objects` root, where the objects and the Launcher are listed.
    #[default]
    Root,
    /// The Launcher, an object of the shell: its options, and a `Look` (the Theme node
    /// `launcher`) that follows the popup it borrows until it is set.
    Launcher,
    /// An object type as a whole, with no instance: « Docks », what the Theme styles and what the
    /// scope tool calls `All Docks`. It is also what a route that names only the type reads back as.
    Type { kind: ObjectKind },
    /// A named instance: a given Dock, a given Status bar.
    Instance { kind: ObjectKind, name: String },
    /// A module placed in an instance, addressed like an occurrence of `objects.rs`: its zone and its
    /// position in it. The type travels along because the Theme styles it by type.
    Module {
        kind: ObjectKind,
        instance: String,
        zone: Zone,
        index: usize,
        module_type: String,
    },
    /// A module type, with no occurrence: `Every Battery`, also a type that is not on the desktop.
    ModuleType { module_type: String },
    /// The popups as a whole (Flyouts, Panels and Overlays): the Theme node `surfaces`. It has no
    /// configuration, so only the `Look` face.
    Popups,
    /// The list of the modules, `Objects › Modules`: every module type of the catalog,
    /// by where it is placed. A page like the root, with no tabs: the Theme has nothing for it, and
    /// each type it lists is an [`Object::ModuleType`] one step down. [`Object::is_page`] says so.
    Modules,
    /// What is on the desktop, `Composition`: the base Theme and the layers on top of
    /// it, in the order they apply, with their switch, their reach and what they hold. A page like
    /// `Modules`, with no tabs: the Theme has nothing for it. It is the `Composition` button at the
    /// bottom of the root, beside `Library`, and where a layer is made, ordered and removed.
    Composition,
    /// What all the modules share, `Shared by all modules`: what the Theme shares between the module
    /// types (`modules.common`: radius, padding, hover and the chip), at `All modules`, `Status bars`
    /// or `Docks` (a Status bar's `Module slots` lead here). `modules.common` rather than
    /// `modules`, which also holds the module types: those are [`Object::ModuleType`], one step
    /// sideways (`Customize chip for`), and the parts of the shared look are its sub-nodes. It has
    /// the `Look` face only; the module types' defaults are theirs, in [`Object::Modules`].
    AllModules,
    /// An installed Effect: its settings, one face, reached from what it dresses or from the
    /// Library.
    Effect { id: String },
    /// The list of the Effects, `Effects` in the column: each by its name, with its
    /// switch; a line opens the page of the Effect. A page like `Modules`, with no tabs.
    Effects,
}

impl Object {
    pub fn effect(id: impl Into<String>) -> Self {
        Self::Effect { id: id.into() }
    }

    pub fn instance(kind: ObjectKind, name: impl Into<String>) -> Self {
        Self::Instance {
            kind,
            name: name.into(),
        }
    }

    pub fn module(
        kind: ObjectKind,
        instance: impl Into<String>,
        zone: Zone,
        index: usize,
        module_type: impl Into<String>,
    ) -> Self {
        Self::Module {
            kind,
            instance: instance.into(),
            zone,
            index,
            module_type: module_type.into(),
        }
    }

    pub fn module_type(module_type: impl Into<String>) -> Self {
        Self::ModuleType {
            module_type: module_type.into(),
        }
    }

    /// The object type this object belongs to: `None` for the root, the Launcher and a module type.
    pub fn kind(&self) -> Option<ObjectKind> {
        match self {
            Self::Type { kind } | Self::Instance { kind, .. } | Self::Module { kind, .. } => {
                Some(*kind)
            }
            Self::Root
            | Self::Launcher
            | Self::ModuleType { .. }
            | Self::Popups
            | Self::Modules
            | Self::Composition
            | Self::AllModules
            | Self::Effect { .. }
            | Self::Effects => None,
        }
    }

    /// A page of its own, with no tabs: the `Objects` root, the list of the modules and the
    /// composition. It is drawn whatever the face, and the face stays what it was for the object the
    /// next click opens (from `Look`, `Applications` opens on `Look`).
    pub fn is_page(&self) -> bool {
        matches!(
            self,
            Self::Root | Self::Modules | Self::Composition | Self::Effects
        )
    }

    /// The module type, for a placed module or a module type.
    pub fn module_type_key(&self) -> Option<&str> {
        match self {
            Self::Module { module_type, .. } | Self::ModuleType { module_type } => {
                Some(module_type)
            }
            _ => None,
        }
    }

    /// The Theme node that styles this object (`dock`, `bar`, `surfaces`, `modules.common`,
    /// `modules.cpu`, `launcher`): the node its parts hang from. `None` where the Theme has nothing
    /// for it: the root, the list of the modules and the Effects.
    pub fn theme_node(&self) -> Option<String> {
        match self {
            Self::Root
            | Self::Modules
            | Self::Composition
            | Self::Effect { .. }
            | Self::Effects => None,
            Self::Launcher => Some("launcher".to_owned()),
            Self::Popups => Some("surfaces".to_owned()),
            Self::AllModules => Some("modules.common".to_owned()),
            Self::Type { kind } | Self::Instance { kind, .. } => Some(kind.theme_node().to_owned()),
            Self::Module { module_type, .. } | Self::ModuleType { module_type } => {
                Some(format!("modules.{}", registry_module_segment(module_type)))
            }
        }
    }

    /// The faces this object has. An Effect has only `Options`, and the popups and what all the
    /// modules share only `Look`: their configuration is not a page of its own. A Bar, a Dock, a
    /// module and their « all » pages have one page, seen as `Look`: their Theme parts hang
    /// from it, and their configuration is on it. A page ([`Object::is_page`]) has both, since it
    /// keeps the face of the object before it, and shows no tab; the Launcher has both.
    pub fn faces(&self) -> &'static [Face] {
        match self {
            Self::Effect { .. } => &[Face::Options],
            Self::Popups | Self::AllModules => &[Face::Look],
            object if object.has_object_page() => &[Face::Look],
            _ => &Face::ALL,
        }
    }

    /// The object has one page for its behaviour and its appearance: a Bar, a Dock, a placed
    /// module, and the pages of all of a kind (`All docks`, `All Clock modules`).
    pub fn has_object_page(&self) -> bool {
        matches!(
            self,
            Self::Type { .. }
                | Self::Instance { .. }
                | Self::Module { .. }
                | Self::ModuleType { .. }
        )
    }

    /// The object can be written for itself alone (`This dock only`, `This Clock only`): an instance
    /// and a placed module. The pages of all of a kind cannot.
    pub fn has_own_scope(&self) -> bool {
        matches!(self, Self::Instance { .. } | Self::Module { .. })
    }

    /// The instance this object stands in: itself, or the one a module is placed in.
    fn host(&self) -> Option<(ObjectKind, &str)> {
        match self {
            Self::Instance { kind, name } => Some((*kind, name)),
            Self::Module { kind, instance, .. } => Some((*kind, instance)),
            _ => None,
        }
    }

    /// What the `Look` of this object reaches, in words. The Theme styles a type, never an instance:
    /// the `Look` of a Dock is that of all Docks, the `Look` of a placed Battery that of every Battery.
    /// `None` where another tool says it (the Popups), where there is only one object (the Launcher:
    /// its `Look` is its own, no level to choose) or no `Look`.
    pub fn look_reach(&self, module_label: &dyn Fn(&str) -> String) -> Option<String> {
        match self {
            Self::Type { kind } | Self::Instance { kind, .. } => {
                Some(format!("All {}", kind.plural()))
            }
            Self::Module { module_type, .. } | Self::ModuleType { module_type } => {
                Some(format!("Every {}", module_noun(&module_label(module_type))))
            }
            Self::AllModules => Some("All modules".to_owned()),
            Self::Root
            | Self::Modules
            | Self::Composition
            | Self::Launcher
            | Self::Popups
            | Self::Effect { .. }
            | Self::Effects => None,
        }
    }

    /// Where the defaults this object follows are edited: every Dock for a Dock, every Battery for a
    /// placed Battery. `None` when it has no such place.
    pub fn all_of(&self) -> Option<Object> {
        match self {
            Self::Instance { kind, .. } => Some(Self::Type { kind: *kind }),
            Self::Module { module_type, .. } => Some(Self::ModuleType {
                module_type: module_type.clone(),
            }),
            _ => None,
        }
    }

    /// The object a step up leads to: a module to its instance, what all the modules share and a
    /// module type to the list of the modules, anything else to the root.
    fn parent(&self) -> Option<Object> {
        match self {
            Self::Root => None,
            Self::Module { kind, instance, .. } => Some(Self::instance(*kind, instance.clone())),
            Self::AllModules | Self::ModuleType { .. } => Some(Self::Modules),
            _ => Some(Self::Root),
        }
    }

    /// The label of the object, as the breadcrumb shows it; `label_of` gives the registry label of a
    /// Theme node (`modules.cpu` → « CPU »), and the key is humanized without it.
    pub fn label(&self, label_of: &dyn Fn(&str) -> Option<String>) -> String {
        match self {
            Self::Root => "Theme".to_owned(),
            Self::Launcher => "Launcher".to_owned(),
            Self::Type { kind } => kind.plural().to_owned(),
            // A name that already says what it is (`dock-main`, `side-bar`) stands alone, and a name
            // that is only the type (`bar`) is the type. A source that knows the configuration names
            // it by its edge instead (`Top bar`).
            Self::Instance { kind, name } => {
                label_of(&crate::objects::instance_label_id(*kind, name))
                    .unwrap_or_else(|| kind.title(name))
            }
            Self::Module { module_type, .. } | Self::ModuleType { module_type } => {
                label_of(&format!("modules.{}", registry_module_segment(module_type)))
                    .unwrap_or_else(|| humanize(module_type))
            }
            Self::Popups => "Popups".to_owned(),
            Self::Modules => "Modules".to_owned(),
            Self::Composition => "Layers".to_owned(),
            Self::Effects => "Effects".to_owned(),
            Self::AllModules => "Shared by all modules".to_owned(),
            // The window names it from the catalog; without one, its identifier reads well enough.
            Self::Effect { id } => humanize(id.strip_prefix("gloof-").unwrap_or(id)),
        }
    }
}

/// What Carve edits: an object, possibly a part of it, possibly a state of the part, seen through a
/// face. See the [module documentation](self).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(from = "SelectionData")]
pub struct Selection {
    object: Object,
    /// The Theme node of a part, one level under [`Object::theme_node`] (`dock.items`). Dormant
    /// while the face is `Options`.
    part: Option<String>,
    /// The state of the part (`attention`). Needs a part. Dormant like it.
    state: Option<String>,
    face: Face,
    /// The level the page writes. It crosses the parts and the states, sleeps while the
    /// face is `Options`, and goes back to the parent as soon as the object changes. Nothing in the
    /// selection widens it: `Esc` and [`Selection::up`] leave it as it is.
    #[serde(default, skip_serializing_if = "Reach::is_parent")]
    reach: Reach,
    /// Who the page writes for: all the objects of the kind, or this one only. One choice for
    /// the configuration and the Theme. It follows the object to its modules and its parts, and goes
    /// back to all of them on another object.
    #[serde(default, skip_serializing_if = "Scope::is_all")]
    scope: Scope,
}

/// A selection as it was serialized, read back into a [`Selection`] that holds: a face the object no
/// longer has (an old `Options` of a Dock) is its page, a scope it cannot have is all of them.
#[derive(Deserialize)]
struct SelectionData {
    object: Object,
    #[serde(default)]
    part: Option<String>,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    face: Face,
    #[serde(default)]
    reach: Reach,
    #[serde(default)]
    scope: Scope,
}

impl From<SelectionData> for Selection {
    fn from(data: SelectionData) -> Self {
        let mut selection = Self::new(data.object);
        selection.part = data.part;
        selection.state = data.state.filter(|_| selection.part.is_some());
        selection.set_face(data.face);
        selection.reach = data.reach;
        selection.set_scope(data.scope);
        selection
    }
}

impl Selection {
    /// The object alone, on its first face (`Look`, or `Options` for an Effect), for all the objects
    /// of its kind. A placed module is the exception: it is the module in its object, and only
    /// the page of the Docks opens it for all of them ([`Selection::with_scope`]).
    pub fn new(object: Object) -> Self {
        let face = if object.faces().contains(&Face::Look) {
            Face::Look
        } else {
            Face::Options
        };
        Self {
            part: None,
            state: None,
            face,
            reach: Reach::Parent,
            scope: if matches!(object, Object::Module { .. }) {
                Scope::Here
            } else {
                Scope::All
            },
            object,
        }
    }

    /// The same selection, opened by designating its object on the desktop (`Customize …`, `Select
    /// on desktop`): it writes for this object only, when the object can be written alone.
    #[must_use]
    pub fn designated(mut self) -> Self {
        self.set_scope(Scope::Here);
        self
    }

    /// Who the page writes for, as asked: `All` unless `This … only` was chosen or the object was
    /// designated. With a single object of the kind, the page still writes for all of them
    /// ([`crate::object_page::PageScope`]).
    pub fn scope(&self) -> Scope {
        self.scope
    }

    /// The kind of object this placed module is edited for as a whole: `Applications in all
    /// docks`, the page `Docks › Modules` opens. `None` for a module edited in its own object, and
    /// for anything that is not a placed module.
    pub fn in_all_of(&self) -> Option<ObjectKind> {
        match &self.object {
            Object::Module { kind, .. } if self.scope == Scope::All => Some(*kind),
            _ => None,
        }
    }

    /// Asks the page to write for all the objects of the kind or for this one only. Refused
    /// (`false`) for `Here` on an object that cannot be written alone (a type, a module type, the
    /// root).
    pub fn set_scope(&mut self, scope: Scope) -> bool {
        if scope == Scope::Here && !self.object.has_own_scope() {
            return false;
        }
        self.scope = scope;
        true
    }

    /// The same page, whoever it writes for: the scope is a choice on a page, not another page. The
    /// window's history does not stack a change of scope. A placed module is the
    /// exception: the module in all the Docks and the module in its Dock are two pages,
    /// and `Open in …` leads from the first to the second. The Launcher is one page whatever face it
    /// was opened on: it is drawn on `Look`, and a place noted on `Options` is still that page.
    pub fn same_page(&self, other: &Selection) -> bool {
        let face = if self.object == Object::Launcher {
            other.face
        } else {
            self.face
        };
        self.in_all_of() == other.in_all_of()
            && Self {
                scope: other.scope,
                face,
                ..self.clone()
            } == *other
    }

    /// The same selection under another scope, when the object has it.
    #[must_use]
    pub fn with_scope(mut self, scope: Scope) -> Self {
        self.set_scope(scope);
        self
    }

    /// Nothing selected: the `Objects` root, on `Look`.
    pub fn root() -> Self {
        Self::new(Object::Root)
    }

    /// The same selection on another face, when the object has it; otherwise unchanged.
    #[must_use]
    pub fn with_face(mut self, face: Face) -> Self {
        self.set_face(face);
        self
    }

    // -- Reading ------------------------------------------------------------------------------

    pub fn object(&self) -> &Object {
        &self.object
    }

    /// The face the selection is seen through: one the object has (an object of one page is always
    /// on it, whatever was asked).
    pub fn face(&self) -> Face {
        let faces = self.object.faces();
        if faces.contains(&self.face) {
            self.face
        } else {
            faces[0]
        }
    }

    /// The part, on `Look`. `Options` has no parts: the part kept for the way back is not shown.
    pub fn part(&self) -> Option<&str> {
        match self.face() {
            Face::Look => self.part.as_deref(),
            Face::Options => None,
        }
    }

    /// The state, on `Look`, under the same rule as [`Selection::part`].
    pub fn state(&self) -> Option<&str> {
        match self.face() {
            Face::Look => self.state.as_deref(),
            Face::Options => None,
        }
    }

    /// The level the page writes, on `Look`. `Options` has no levels of the Theme: the one kept for
    /// the way back is not shown, like the part.
    pub fn reach(&self) -> &Reach {
        const PARENT: &Reach = &Reach::Parent;
        match self.face() {
            Face::Look => &self.reach,
            Face::Options => PARENT,
        }
    }

    /// The level kept while the face is `Options`: for the tests and for persistence.
    pub fn kept_reach(&self) -> &Reach {
        &self.reach
    }

    /// The part kept while the face is `Options` (and the visible one on `Look`): for the tests and
    /// for persistence, not for display.
    pub fn kept_part(&self) -> Option<&str> {
        self.part.as_deref()
    }

    /// How deep the funnel goes right now, face included.
    pub fn level(&self) -> Level {
        if self.state().is_some() {
            Level::State
        } else if self.part().is_some() {
            Level::Part
        } else if self.object == Object::Root {
            Level::Root
        } else {
            Level::Object
        }
    }

    pub fn is_root(&self) -> bool {
        self.level() == Level::Root
    }

    /// The selection is a page with no tabs ([`Object::is_page`]): the root or the list of the
    /// modules.
    pub fn is_page(&self) -> bool {
        self.object.is_page()
    }

    /// The faces the selection can switch to.
    pub fn faces(&self) -> &'static [Face] {
        self.object.faces()
    }

    // -- Navigation ---------------------------------------------------------------------------

    /// Selects an object: the part and the state are cleared, the face is kept when the new object
    /// has it (an Effect forces `Options`). The mode of an object (its layer, or the generic) is not
    /// the selection's: it belongs to the object ([`crate::layer_mode`]), so no object forgets it.
    pub fn select_object(&mut self, object: Object) {
        // The scope belongs to the object it was chosen on: its modules keep it, and they give it
        // back to it. Any other object opens for all of its kind.
        let same_host = self.object.host().is_some() && self.object.host() == object.host();
        self.object = object;
        self.part = None;
        self.state = None;
        // Another object is another page: it opens on its parent.
        self.reach = Reach::Parent;
        if !self.object.faces().contains(&self.face) {
            self.face = self.object.faces()[0];
        }
        // A placed module is reached in its object: only the page of the Docks opens it for
        // all of them, and it does so by its own selection.
        if matches!(self.object, Object::Module { .. }) {
            self.scope = Scope::Here;
        } else if !same_host || !self.object.has_own_scope() {
            self.scope = Scope::All;
        }
    }

    /// Goes down into a part: the Theme node `node`, which must hang under the object's node
    /// (`dock.items.shadow` is read as its part `dock.items`), or, for a module, under the node the
    /// Dock or the Status bar keeps for it (`dock.modules.applications.indicators.focus`). Only on
    /// `Look`, and only on an object the Theme styles. Returns whether it applied. The state is
    /// cleared.
    pub fn descend_part(&mut self, node: &str) -> bool {
        if self.face() != Face::Look {
            return false;
        }
        let part = match &self.object {
            Object::Module { module_type, .. } | Object::ModuleType { module_type } => {
                module_part(registry_module_segment(module_type), node, true)
            }
            object => object
                .theme_node()
                .and_then(|object_node| part_under_deep(&object_node, node))
                // A module is no part of the Dock or of the Status bar: its page is its own.
                .filter(|part| !part.ends_with(".modules")),
        };
        let Some(part) = part else {
            return false;
        };
        self.state = None;
        // A kind of popup is a page of the Popups, not a part of it: `Flyout` is the Popups at the
        // level of the Flyouts, with what only the Flyouts have among its parts.
        if let Some(kind) = popup_kind_page(&self.object, &part) {
            self.part = None;
            self.reach = Reach::narrow(kind);
            return true;
        }
        self.part = Some(part);
        true
    }

    /// Enters the level `reach` (`Applies to`). Only on `Look`. It writes nothing and does not
    /// change the object or the part. Returns whether it applied.
    pub fn set_reach(&mut self, reach: Reach) -> bool {
        if self.face() != Face::Look {
            return false;
        }
        self.reach = reach;
        true
    }

    /// The same selection at another level.
    #[must_use]
    pub fn with_reach(mut self, reach: Reach) -> Self {
        self.set_reach(reach);
        self
    }

    /// Goes down into a state of the current part. Needs a part, and the `Look` face. Returns
    /// whether it applied. An empty key is refused.
    pub fn descend_state(&mut self, key: &str) -> bool {
        if self.face() != Face::Look || self.part.is_none() || key.trim().is_empty() {
            return false;
        }
        self.state = Some(key.trim().to_owned());
        true
    }

    /// Goes up one level: state → part → object → root; a module goes up to its instance first.
    /// Returns whether the selection changed (it does not at the root).
    ///
    /// The level of the page is never widened by a step: the parts and the state keep it, and a step
    /// to another object opens that object on its parent.
    ///
    /// On `Options`, where the part and the state are hidden, a step is an object step, and it drops
    /// the part kept for the way back: it belonged to the object we leave.
    pub fn up(&mut self) -> bool {
        if self.state().is_some() {
            self.state = None;
            return true;
        }
        if let Some(part) = self.part() {
            let parent = match &self.object {
                Object::Module { .. } | Object::ModuleType { .. } => placed_parent(part),
                object => object
                    .theme_node()
                    .and_then(|object_node| parent_part(&object_node, part))
                    // `All popups` is the page of the Popups themselves: no step of its own.
                    .filter(|parent| parent != "surfaces.common"),
            };
            // `Flyout › Background` goes up to the page of the Flyouts.
            match parent
                .as_deref()
                .and_then(|parent| popup_kind_page(&self.object, parent))
            {
                Some(kind) => {
                    self.reach = Reach::narrow(kind);
                    self.part = None;
                }
                None => self.part = parent,
            }
            return true;
        }
        // The page of a kind of popup goes up to `All popups`.
        if matches!(self.object, Object::Popups) && self.reach != Reach::Parent {
            self.reach = Reach::Parent;
            return true;
        }
        // A module edited for all the Docks came from the page of the Docks: it goes back
        // there, not to the Dock that happens to hold it.
        if let Some(kind) = self.in_all_of() {
            self.select_object(Object::Type { kind });
            return true;
        }
        match self.object.parent() {
            Some(parent) => {
                self.select_object(parent);
                true
            }
            None => false,
        }
    }

    /// Switches the face. The object stays; the part and the state stay too, dormant on `Options`
    /// and back with `Look`. Returns whether the object has that face (the selection is unchanged
    /// when it does not: an Effect stays on `Options`).
    pub fn set_face(&mut self, face: Face) -> bool {
        if !self.object.faces().contains(&face) {
            return false;
        }
        self.face = face;
        true
    }

    /// Switches to the other face, when the object has one. Returns whether it switched.
    pub fn toggle_face(&mut self) -> bool {
        let other = self.face().other();
        self.set_face(other)
    }

    // -- Breadcrumb ---------------------------------------------------------------------------

    /// The breadcrumb, from the root to the current level, with the labels derived from the keys
    /// (`dock.items` → « Items »). Use [`Selection::breadcrumb_with`] to show the registry labels.
    pub fn breadcrumb(&self) -> Vec<Crumb> {
        self.breadcrumb_with(&|_| None)
    }

    /// The breadcrumb, `label_of` giving the registry label of a Theme node id (the part, or
    /// `modules.<type>` for a module), for example `hierarchy::label_of`. Without an answer, the
    /// label is the last segment of the id, humanized.
    ///
    /// The root crumb is always first, and the last one is the current level. Each crumb carries the
    /// selection a click on it leads to, on the same face.
    pub fn breadcrumb_with(&self, label_of: &dyn Fn(&str) -> Option<String>) -> Vec<Crumb> {
        let mut chain = vec![self.clone()];
        while let Some(last) = chain.last() {
            let mut above = last.clone();
            if !above.up() {
                break;
            }
            chain.push(above);
        }
        chain
            .into_iter()
            .rev()
            .map(|target| Crumb {
                label: target.label(label_of),
                level: target.level(),
                target,
            })
            .collect()
    }

    /// The title of the window: what is being edited (`Background`), the last crumb of the way to it.
    pub fn title(&self, label_of: &dyn Fn(&str) -> Option<String>) -> String {
        self.breadcrumb_with(label_of)
            .pop()
            .map_or_else(String::new, |crumb| crumb.label)
    }

    /// One line for a status row or an accessible name: `Look · Theme › Dock main › Items`.
    pub fn describe(&self) -> String {
        let crumbs: Vec<String> = self
            .breadcrumb()
            .into_iter()
            .map(|crumb| crumb.label)
            .collect();
        format!("{} · {}", self.face().label(), crumbs.join(" › "))
    }

    fn label(&self, label_of: &dyn Fn(&str) -> Option<String>) -> String {
        if let Some(state) = self.state() {
            return humanize(state);
        }
        if let Some(part) = self.part() {
            return label_of(part).unwrap_or_else(|| humanize(last_segment(part)));
        }
        if let (Object::Popups, Reach::Narrow(kind)) = (&self.object, &self.reach) {
            return label_of(&format!("surfaces.{kind}")).unwrap_or_else(|| humanize(kind));
        }
        self.object.label(label_of)
    }

    // -- Old routes ---------------------------------------------------------------------------

    /// The selection a route shows, or `None` when the route shows nothing Carve edits (the Library,
    /// Updates, Advanced, Overview, Effects, the Composition, a Theme node outside the objects and
    /// the modules).
    ///
    /// Reading is best effort, since a route is coarser than a selection: the type-wide pages read as
    /// [`Object::Type`], a Theme node as the type (or module type) it belongs to with its part, a
    /// Modules or Properties tab as the instance, the Appearance tab as the instance on `Look`, the
    /// `surfaces` nodes as [`Object::Popups`]. The shared modules nodes (`modules`, `modules.common`)
    /// still read as the `Objects` root: [`Object::AllModules`] is one a selection reaches inside
    /// Carve, not one a route names.
    pub fn try_from_route(route: &Route) -> Option<Self> {
        let by_kind = |kind, target: &Option<ObjectTarget>| match target {
            None => Some(Self::new(Object::Root).with_face(Face::Options)),
            Some(ObjectTarget::All) => {
                Some(Self::new(Object::Type { kind }).with_face(Face::Options))
            }
            Some(ObjectTarget::Instance { name, tab }) => {
                let face = match tab {
                    InstanceTab::Appearance => Face::Look,
                    InstanceTab::Properties | InstanceTab::Modules => Face::Options,
                };
                Some(Self::new(Object::instance(kind, name.clone())).with_face(face))
            }
        };
        match route.element() {
            Element::StatusBars(target) => by_kind(ObjectKind::StatusBar, target),
            Element::Docks(target) => by_kind(ObjectKind::Dock, target),
            Element::Switcher | Element::Island | Element::ModuleDefaults(None) => {
                Some(Self::new(Object::Root).with_face(Face::Options))
            }
            Element::Launcher => Some(Self::new(Object::Launcher).with_face(Face::Options)),
            Element::ModuleDefaults(Some(module_type)) => {
                Some(Self::new(Object::module_type(module_type.clone())).with_face(Face::Options))
            }
            Element::Theme { .. } => Self::from_theme_node(route.node()),
            Element::Overview
            | Element::Composition
            | Element::Effects { .. }
            | Element::Library { .. }
            | Element::Updates
            | Element::Advanced
            | Element::Licenses
            // The page of the editor names no target: the selection is the editor's own.
            | Element::Carve => None,
        }
    }

    /// [`Selection::try_from_route`], falling back to the `Objects` root: a route Carve cannot show
    /// never makes it fail.
    pub fn from_route(route: &Route) -> Self {
        Self::try_from_route(route).unwrap_or_default()
    }

    /// The selection that holds a Theme node: the object and the part the node belongs to. `None`
    /// for a node no object, part or module type reads as (`foundations`, `palette.primary`,
    /// `shell.background`, `details`).
    pub fn for_theme_node(node: &str) -> Option<Self> {
        Self::from_theme_node(Some(node))
    }

    fn from_theme_node(node: Option<&str>) -> Option<Self> {
        let Some(node) = node else {
            // The Theme page without a node: the root, on Look.
            return Some(Self::root());
        };
        let (head, rest) = node.split_once('.').map_or((node, ""), |split| split);
        let (object, part) = match head {
            "modules" => match rest.split_once('.') {
                // « All modules », the shared page: no particular module type.
                _ if rest.is_empty() || rest == "common" || rest.starts_with("common.") => {
                    (Object::Root, None)
                }
                Some((module_type, _)) => (
                    Object::module_type(config_module_type(module_type)),
                    module_part(module_type, node, false),
                ),
                None => (Object::module_type(config_module_type(rest)), None),
            },
            "surfaces" => (Object::Popups, part_under("surfaces", node)),
            "launcher" => (Object::Launcher, part_under("launcher", node)),
            _ => {
                let kind = ObjectKind::of_type_key(head)?;
                // The modules of a Dock or of a Status bar are the module's: `dock.modules.tray` is
                // the Tray, and `dock.modules.separator.width` the Separator's width in Docks.
                match rest.strip_prefix("modules.") {
                    Some(placed) => {
                        let (segment, below) = placed.split_once('.').unwrap_or((placed, ""));
                        if NOT_MODULES.contains(&segment) {
                            (Object::Type { kind }, None)
                        } else {
                            let mut part = module_part(segment, node, false);
                            // Nothing of the object's own is under it: the template generated it from
                            // a setting of the module, which is that setting at the level of the
                            // object. A part is named only past the first segment, which may be a
                            // setting.
                            if part.is_none() && !below.is_empty() {
                                part = below
                                    .contains('.')
                                    .then(|| {
                                        module_part(segment, &format!("modules.{placed}"), false)
                                    })
                                    .flatten();
                            }
                            (Object::module_type(config_module_type(segment)), part)
                        }
                    }
                    None if rest == "modules" => (Object::Type { kind }, None),
                    None => (Object::Type { kind }, part_under(head, node)),
                }
            }
        };
        let mut selection = Self::new(object);
        // An old route to a kind of popup (`surfaces.flyout`) opens the page of that kind.
        if let Some(kind) = part
            .as_deref()
            .and_then(|part| popup_kind_page(&selection.object, part))
        {
            selection.reach = Reach::narrow(kind);
            return Some(selection);
        }
        selection.part = part;
        Some(selection)
    }
}

/// The kind of popup `part` names when it is the node of a kind itself (`surfaces.flyout` →
/// `flyout`): a page of the Popups at that level, never a part.
fn popup_kind_page<'a>(object: &Object, part: &'a str) -> Option<&'a str> {
    if !matches!(object, Object::Popups) {
        return None;
    }
    part.strip_prefix("surfaces.").filter(|kind| {
        crate::column::POPUP_KINDS
            .iter()
            .any(|(key, _)| key == kind)
    })
}

/// A link of the breadcrumb: its label and the selection a click on it leads to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Crumb {
    pub label: String,
    pub level: Level,
    pub target: Selection,
}

/// The window mode a [`CarveSession`] is shown in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Mode {
    /// Carve: the compact mode of the window.
    #[default]
    Compact,
    /// Settings: the full mode of the same window.
    Full,
}

/// The state of Carve that outlives a mode switch: the selection, and the mode it is shown in.
///
/// The model knows nothing of the window. The host resizes it, and calls [`CarveSession::show_full`]
/// to go to full Settings and [`CarveSession::show_compact`] to come back: the selection is what it
/// was, since no page of full Settings edits one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CarveSession {
    selection: Selection,
    mode: Mode,
}

impl CarveSession {
    pub fn new(selection: Selection) -> Self {
        Self {
            selection,
            mode: Mode::Compact,
        }
    }

    pub fn selection(&self) -> &Selection {
        &self.selection
    }

    /// Edits the selection (funnel moves, face switch…); the mode is untouched.
    pub fn selection_mut(&mut self) -> &mut Selection {
        &mut self.selection
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Switches to the full mode.
    pub fn show_full(&mut self) {
        self.mode = Mode::Full;
    }

    /// Comes back to the compact mode. The selection is what it was.
    pub fn show_compact(&mut self) -> &Selection {
        self.mode = Mode::Compact;
        &self.selection
    }
}

/// The part of `node` under `object_node`: the first segment below it (`dock` + `dock.items.shadow`
/// → `dock.items`), `None` for the object node itself or a node outside it. A route reads this way:
/// it is coarser than the funnel, so the second level is lost on the way back (see
/// [`part_under_deep`]).
fn part_under(object_node: &str, node: &str) -> Option<String> {
    let below = node
        .strip_prefix(object_node)?
        .strip_prefix('.')
        .filter(|below| !below.is_empty())?;
    let first = below
        .split('.')
        .next()
        .filter(|segment| !segment.is_empty())?;
    Some(format!("{object_node}.{first}"))
}

/// [`part_under`], going down a second level where the funnel does: in the popups
/// (`surfaces.flyout.background.color` → `surfaces.flyout.background`). What a gesture descends into.
fn part_under_deep(object_node: &str, node: &str) -> Option<String> {
    let part = part_under(object_node, node)?;
    let second = node
        .strip_prefix(part.as_str())
        .and_then(|rest| rest.strip_prefix('.'))
        .and_then(|rest| rest.split('.').next())
        .filter(|segment| !segment.is_empty());
    match second {
        Some(second) if object_node == "surfaces" => Some(format!("{part}.{second}")),
        _ => Some(part),
    }
}

/// The part a second-level part sits under (`surfaces.flyout.background` → `surfaces.flyout`), `None`
/// when `part` has no part above it: a first-level part.
fn parent_part(object_node: &str, part: &str) -> Option<String> {
    let below = part.strip_prefix(object_node)?.strip_prefix('.')?;
    let (first, _) = below.split_once('.')?;
    Some(format!("{object_node}.{first}"))
}

/// What the Dock and the Status bar keep for a module, as parts of its page: each
/// first-level part, the nodes below it that are its sub-parts, and the settings it holds itself. A
/// node of those that holds settings only is a part itself (`bar.modules.applications`,
/// `dock.modules.tray`); one that has nodes below it is a container, and its children are the parts
/// (`Indicators`, then `Open window`). What the template generated from the module's own nodes
/// (`dock.modules.separator`, `dock.modules.applications.icons`) is a level of `Applies to` and no
/// part.
///
/// The selection never reads the registry, so the facts are here; the funnel reads them from the
/// registry and a test reads them back from the compiled one, so the two cannot drift.
const PLACED_PARTS: [Placed; 4] = [
    Placed {
        part: "dock.modules.applications.indicators",
        subs: &["open-window", "focus", "counter"],
        settings: &["edge-offset"],
    },
    Placed {
        part: "bar.modules.applications",
        subs: &[],
        settings: &["icon-size", "gap"],
    },
    Placed {
        part: "dock.modules.tray",
        subs: &[],
        settings: &["size", "icon-size", "gap"],
    },
    Placed {
        part: "bar.modules.tray",
        subs: &[],
        settings: &["size", "icon-size", "gap"],
    },
];

/// A part of a module's page that its object keeps for it ([`PLACED_PARTS`]).
struct Placed {
    part: &'static str,
    /// The nodes below it that are its sub-parts, by their last segment.
    subs: &'static [&'static str],
    /// The settings it holds itself, by their last segment.
    settings: &'static [&'static str],
}

impl Placed {
    /// Whether `node` is this part, a setting of it or something under a sub-part.
    fn holds(&self, node: &str) -> bool {
        let Some(rest) = node.strip_prefix(self.part) else {
            return false;
        };
        let Some(rest) = rest.strip_prefix('.') else {
            return rest.is_empty();
        };
        let first = rest.split('.').next().unwrap_or_default();
        self.settings.contains(&rest) || self.subs.contains(&first)
    }
}

/// The nodes under `dock.modules` and `bar.modules` that no module of the catalog is: what all the
/// modules share (`common`) and the text of the Dock's clocks.
const NOT_MODULES: [&str; 2] = ["common", "text"];

/// The module a key the Dock or the Status bar keeps for it belongs to: the object and
/// the registry's name of the module (`bar.modules.tray.icon-size` → Status bar, `tray`;
/// `dock.modules.separator.width` → Dock, `separator`). `None` for any other key, and for what is
/// the object's own under `modules` ([`NOT_MODULES`]): the same rule as [`Selection::for_theme_node`].
pub fn placed_module(key: &str) -> Option<(ObjectKind, &str)> {
    let (head, rest) = key.split_once('.')?;
    let kind = ObjectKind::of_type_key(head)?;
    let placed = rest.strip_prefix("modules.")?;
    let segment = placed.split('.').next().unwrap_or(placed);
    (!segment.is_empty() && !NOT_MODULES.contains(&segment)).then_some((kind, segment))
}

/// Whether `part` is a setting of the object `kind` (`dock.modules.applications.indicators` for a
/// Dock) that a module placed in it shows: the keys an instance of that object accepts.
pub fn of_object(kind: &ObjectKind, part: &str) -> bool {
    part.strip_prefix(kind.theme_node())
        .is_some_and(|rest| rest.starts_with(".modules."))
}

/// The part of a module's page that `node` belongs to, `None` for a node that is none.
/// `segment` is the registry's name of the module (`applications`, `tray`): its own nodes, one level
/// (`modules.applications.icons`), or the ones the Dock and the Status bar keep for it
/// ([`PLACED_PARTS`]), with `deep` the second level (`…indicators.focus`).
fn module_part(segment: &str, node: &str, deep: bool) -> Option<String> {
    if let Some(part) = part_under(&format!("modules.{segment}"), node) {
        return Some(part);
    }
    let placed = PLACED_PARTS
        .iter()
        .find(|placed| placed.part.split('.').nth(2) == Some(segment) && placed.holds(node))?;
    let sub = node
        .strip_prefix(placed.part)
        .and_then(|rest| rest.strip_prefix('.'))
        .and_then(|rest| rest.split('.').next())
        .filter(|sub| deep && placed.subs.contains(sub));
    Some(match sub {
        Some(sub) => format!("{}.{sub}", placed.part),
        None => placed.part.to_owned(),
    })
}

/// The sub-parts of a first-level part a Dock or a Status bar keeps for a module, as nodes
/// (`…indicators` → `…indicators.open-window`, `…focus`, `…counter`): the boxes the desktop tags below
/// the part. None for any other part.
pub fn placed_sub_parts(part: &str) -> Vec<String> {
    PLACED_PARTS
        .iter()
        .filter(|placed| placed.part == part)
        .flat_map(|placed| placed.subs.iter().map(|sub| format!("{part}.{sub}")))
        .collect()
}

/// The part a second-level part of a module sits under (`dock.modules.applications.indicators.focus`
/// → `…indicators`), `None` for a first-level one.
pub(crate) fn placed_parent(part: &str) -> Option<String> {
    PLACED_PARTS
        .iter()
        .any(|placed| {
            part.strip_prefix(placed.part)
                .and_then(|rest| rest.strip_prefix('.'))
                .is_some_and(|sub| placed.subs.contains(&sub))
        })
        .then(|| part.rsplit_once('.').map(|(parent, _)| parent.to_owned()))
        .flatten()
}

fn last_segment(id: &str) -> &str {
    id.rsplit('.').next().unwrap_or(id)
}

/// `attention` → « Attention », `focus-squash` → « Focus squash ».
fn humanize(key: &str) -> String {
    let words = key.replace(['-', '_'], " ");
    let mut chars = words.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The scope of every occurrence of a Module type: `All Battery modules`, `All Applications
/// modules`. `label` is the Module's label as the catalog gives it.
pub fn all_modules_words(label: &str) -> String {
    format!("All {label} modules")
}

/// The scope of one occurrence: `This Battery only`, `This Applications module only`.
pub fn this_module_only(label: &str) -> String {
    format!("This {} only", module_noun(label))
}

/// A label of a Module type as the object of `This …` and `Every …`: a plural label takes the word
/// `module` (`Every Applications module`, not `Every Applications`), a singular one is left as it
/// is (`Every Separator`). The one place that decides, for every title, scope and sentence.
pub fn module_noun(label: &str) -> String {
    if label.ends_with('s') && !label.ends_with("ss") {
        format!("{label} module")
    } else {
        label.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_plural_labels_of_the_registry_take_the_word_module() {
        let registry = Registry::from_value(&loof_registry::Registry.to_json())
            .expect("the registry of the product");
        let plural: Vec<String> = registry
            .nodes()
            .iter()
            .filter(|node| {
                node.id.starts_with("modules.")
                    && node.id.matches('.').count() == 1
                    && node.id != "modules.common"
            })
            .filter(|node| module_noun(&node.label) != node.label)
            .map(|node| node.label.clone())
            .collect();
        assert_eq!(plural, ["Notifications", "Applications"]);
        assert_eq!(module_noun("Applications"), "Applications module");
        assert_eq!(module_noun("Separator"), "Separator");
        assert_eq!(module_noun("Brightness"), "Brightness");
    }

    #[test]
    fn a_name_that_says_what_it_is_stands_alone() {
        let none = |_: &str| None;
        let label = |kind, name: &str| Object::instance(kind, name).label(&none);
        assert_eq!(label(ObjectKind::Dock, "main"), "Dock main");
        assert_eq!(label(ObjectKind::Dock, "dock-main"), "dock-main");
        assert_eq!(label(ObjectKind::StatusBar, "main"), "Bar main");
        assert_eq!(label(ObjectKind::StatusBar, "side-bar"), "side-bar");
        // A name that is only the type is the type: never `Status bar bar`.
        assert_eq!(label(ObjectKind::StatusBar, "bar"), "Bar");
        assert_eq!(label(ObjectKind::StatusBar, "status-bar"), "Bar");
        assert_eq!(label(ObjectKind::Dock, "Dock"), "Dock");
    }

    /// The Launcher opens on `Options` and is drawn on `Look`: one page, so `Previous` leaves it.
    #[test]
    fn the_launcher_is_one_page_whatever_its_face() {
        let look = Selection::new(Object::Launcher);
        let options = look.clone().with_face(Face::Options);
        assert_ne!(look, options);
        assert!(look.same_page(&options) && options.same_page(&look));
        let mut items = look.clone();
        items.descend_part("launcher.items");
        assert!(!items.same_page(&look), "a part is a page of its own");
        // Elsewhere the face still tells two places apart.
        let modules = Selection::new(Object::Modules);
        assert!(!modules.same_page(&modules.clone().with_face(Face::Options)));
    }

    #[test]
    fn the_title_is_what_is_edited() {
        let none = |_: &str| None;
        assert_eq!(Selection::root().title(&none), "Theme");
        let dock = Selection::new(Object::instance(ObjectKind::Dock, "main"));
        assert_eq!(dock.title(&none), "Dock main");
        let mut part = Selection::new(Object::Popups);
        part.descend_part("surfaces.flyout.background");
        assert_eq!(part.title(&none), "Background");
        // A Dock has one page: its part is its title, there is no `Options` to go back to.
        let mut items = dock.clone();
        items.descend_part("dock.items");
        assert_eq!(items.title(&none), "Items");
        assert_eq!(items.clone().with_face(Face::Options).title(&none), "Items");
        // The Launcher's `Options` has no parts: the title goes back to the object.
        let mut options = Selection::new(Object::Launcher);
        options.descend_part("launcher.items");
        assert_eq!(options.title(&none), "Items");
        options.set_face(Face::Options);
        assert_eq!(options.title(&none), "Launcher");
    }

    #[test]
    fn the_look_of_an_instance_reaches_its_whole_type() {
        let label = |module: &str| module.to_uppercase();
        let dock = Object::instance(ObjectKind::Dock, "main");
        assert_eq!(dock.look_reach(&label).as_deref(), Some("All Docks"));
        let module = Object::module(ObjectKind::Dock, "main", Zone::End, 0, "battery");
        assert_eq!(module.look_reach(&label).as_deref(), Some("Every BATTERY"));
        assert_eq!(
            Object::AllModules.look_reach(&label).as_deref(),
            Some("All modules")
        );
        assert_eq!(Object::Popups.look_reach(&label), None);
        assert_eq!(Object::Launcher.look_reach(&label), None);
    }

    #[test]
    fn an_object_knows_where_its_defaults_are_edited() {
        assert_eq!(
            Object::instance(ObjectKind::Dock, "main").all_of(),
            Some(Object::Type {
                kind: ObjectKind::Dock
            })
        );
        assert_eq!(
            Object::module(ObjectKind::Dock, "main", Zone::Start, 0, "battery").all_of(),
            Some(Object::module_type("battery"))
        );
        assert_eq!(Object::Popups.all_of(), None);
        assert_eq!(
            Object::Type {
                kind: ObjectKind::Dock
            }
            .all_of(),
            None
        );
    }
    use crate::registry::Registry;
    use crate::route::LibraryTab;

    const DOCK: ObjectKind = ObjectKind::Dock;
    const BAR: ObjectKind = ObjectKind::StatusBar;

    fn dock_main() -> Object {
        Object::instance(DOCK, "main")
    }

    fn cpu() -> Object {
        Object::module(BAR, "top", Zone::End, 2, "cpu")
    }

    fn cpu_in_main() -> Object {
        Object::module(DOCK, "main", Zone::End, 0, "cpu")
    }

    /// A funnel on the Dock `main`: part `dock.items`, state `attention`, on `Look`.
    fn deep() -> Selection {
        let mut selection = Selection::new(dock_main());
        assert!(selection.descend_part("dock.items"));
        assert!(selection.descend_state("attention"));
        selection
    }

    fn every_object() -> Vec<Object> {
        vec![
            Object::Root,
            Object::Launcher,
            Object::Type { kind: DOCK },
            Object::Type { kind: BAR },
            dock_main(),
            Object::instance(BAR, "top"),
            cpu(),
            Object::module_type("battery"),
            Object::Modules,
            Object::Composition,
            Object::AllModules,
        ]
    }

    // -- Funnel ---------------------------------------------------------------------------------

    #[test]
    fn the_default_is_the_objects_root_on_look() {
        let selection = Selection::default();
        assert_eq!(selection, Selection::root());
        assert_eq!(selection.object(), &Object::Root);
        assert_eq!(selection.face(), Face::Look);
        assert_eq!(selection.level(), Level::Root);
        assert!(selection.is_root());
    }

    #[test]
    fn the_launcher_has_both_faces_and_opens_on_look() {
        let selection = Selection::new(Object::Launcher);
        assert_eq!(selection.face(), Face::Look);
        assert_eq!(selection.faces(), &[Face::Look, Face::Options]);
        assert_eq!(Object::Launcher.theme_node().as_deref(), Some("launcher"));
        // A Dock, a Bar, a module and their pages of all of a kind have one page.
        for object in [
            dock_main(),
            Object::Type { kind: BAR },
            cpu(),
            Object::module_type("battery"),
        ] {
            assert_eq!(
                Selection::new(object.clone()).faces(),
                &[Face::Look],
                "{object:?}"
            );
            assert!(object.has_object_page());
        }
        assert!(!Object::Launcher.has_object_page());
    }

    #[test]
    fn descending_goes_object_part_state() {
        let mut selection = Selection::new(dock_main());
        assert_eq!(selection.level(), Level::Object);
        assert!(selection.descend_part("dock.items"));
        assert_eq!(selection.part(), Some("dock.items"));
        assert_eq!(selection.level(), Level::Part);
        assert!(selection.descend_state("attention"));
        assert_eq!(selection.state(), Some("attention"));
        assert_eq!(selection.level(), Level::State);
    }

    #[test]
    fn a_node_below_a_part_is_read_as_the_part() {
        let mut selection = Selection::new(dock_main());
        assert!(selection.descend_part("dock.items.shadow.color"));
        assert_eq!(selection.part(), Some("dock.items"));
    }

    #[test]
    fn a_part_must_hang_under_the_objects_node() {
        let mut selection = Selection::new(dock_main());
        assert!(!selection.descend_part("bar.background"));
        assert!(!selection.descend_part("dock"));
        assert!(!selection.descend_part("docking.items"));
        assert!(!selection.descend_part(""));
        assert_eq!(selection.part(), None);

        // The modules are the module's: no part of a Status bar or of a Dock is under `modules`.
        let mut status = Selection::new(Object::instance(BAR, "top"));
        assert!(!status.descend_part("bar.modules"));
        assert!(!status.descend_part("bar.modules.tray"));
        assert_eq!(status.part(), None);
    }

    #[test]
    fn the_root_has_no_parts_and_the_launcher_has_its_own() {
        let mut root = Selection::root();
        assert!(!root.descend_part("dock.items"));
        let mut launcher = Selection::new(Object::Launcher);
        // A part of another object is not one of the Launcher.
        assert!(!launcher.descend_part("dock.items"));
        assert_eq!(launcher.part(), None);
        // A setting of a part reads as the part; `launcher.frame.border` goes no deeper than `frame`.
        assert!(launcher.descend_part("launcher.items.radius"));
        assert_eq!(launcher.part(), Some("launcher.items"));
        assert!(launcher.descend_part("launcher.frame.border.color"));
        assert_eq!(launcher.part(), Some("launcher.frame"));
        // Up from a part is the Launcher, then the root; the part is not kept for `Options`.
        assert!(launcher.up());
        assert_eq!(launcher.part(), None);
        assert_eq!(launcher.object(), &Object::Launcher);
    }

    #[test]
    fn a_state_needs_a_part_and_a_key() {
        let mut selection = Selection::new(dock_main());
        assert!(!selection.descend_state("attention"));
        assert!(selection.descend_part("dock.items"));
        assert!(!selection.descend_state("  "));
        assert!(selection.descend_state(" attention "));
        assert_eq!(selection.state(), Some("attention"));
    }

    #[test]
    fn choosing_another_part_clears_the_state() {
        let mut selection = deep();
        assert!(selection.descend_part("dock.frame"));
        assert_eq!(selection.part(), Some("dock.frame"));
        assert_eq!(selection.state(), None);
    }

    #[test]
    fn selecting_an_object_clears_the_part_and_the_state_and_keeps_the_face() {
        let mut selection = deep();
        selection.select_object(Object::instance(DOCK, "side"));
        assert_eq!(selection.object(), &Object::instance(DOCK, "side"));
        assert_eq!(selection.part(), None);
        assert_eq!(selection.kept_part(), None);
        assert_eq!(selection.state(), None);
        assert_eq!(selection.face(), Face::Look);

        // The face of the Launcher is kept for the next object that has two.
        selection.select_object(Object::Launcher);
        selection.set_face(Face::Options);
        selection.select_object(Object::Root);
        assert_eq!(selection.face(), Face::Options);
        // An object of one page is on its page.
        selection.select_object(Object::instance(BAR, "top"));
        assert_eq!(selection.face(), Face::Look);
    }

    #[test]
    fn selecting_an_effect_forces_options() {
        let mut selection = Selection::new(dock_main());
        assert_eq!(selection.face(), Face::Look);
        selection.select_object(Object::effect("gloof-surface-motion"));
        assert_eq!(selection.face(), Face::Options);
        // Coming back to an object with two faces does not bring Look back by itself.
        selection.select_object(Object::Launcher);
        assert_eq!(selection.face(), Face::Options);
        // A Dock is one page.
        selection.select_object(dock_main());
        assert_eq!(selection.face(), Face::Look);
    }

    #[test]
    fn up_climbs_state_part_object_root() {
        let mut selection = deep();
        assert!(selection.up());
        assert_eq!(
            (selection.part(), selection.state()),
            (Some("dock.items"), None)
        );
        assert!(selection.up());
        assert_eq!(selection.level(), Level::Object);
        assert_eq!(selection.object(), &dock_main());
        assert!(selection.up());
        assert!(selection.is_root());
        assert!(!selection.up());
        assert!(selection.is_root());
    }

    #[test]
    fn a_module_goes_up_to_its_instance() {
        let mut selection = Selection::new(cpu());
        assert!(selection.descend_part("modules.cpu.chip"));
        assert_eq!(selection.part(), Some("modules.cpu.chip"));
        assert!(selection.up());
        assert_eq!(selection.object(), &cpu());
        assert!(selection.up());
        assert_eq!(selection.object(), &Object::instance(BAR, "top"));
        assert!(selection.up());
        assert!(selection.is_root());
    }

    #[test]
    fn a_type_goes_up_to_the_root() {
        let mut selection = Selection::new(Object::Type { kind: DOCK });
        assert!(selection.up());
        assert!(selection.is_root());
    }

    #[test]
    fn a_module_type_and_what_all_the_modules_share_go_up_to_the_list() {
        for object in [Object::module_type("battery"), Object::AllModules] {
            let mut selection = Selection::new(object);
            assert!(selection.up());
            assert_eq!(selection.object(), &Object::Modules);
            assert!(!selection.is_root());
            assert!(selection.up());
            assert!(selection.is_root());
        }
        // A placed module still goes to its instance, not to the list.
        let mut placed = Selection::new(cpu());
        assert!(placed.up());
        assert_eq!(placed.object(), &Object::instance(BAR, "top"));
    }

    // -- Faces ----------------------------------------------------------------------------------

    /// The Launcher, the object that keeps two faces: part `launcher.items`, state `attention`.
    fn launcher_deep() -> Selection {
        let mut selection = Selection::new(Object::Launcher);
        assert!(selection.descend_part("launcher.items"));
        assert!(selection.descend_state("attention"));
        selection
    }

    #[test]
    fn switching_the_face_keeps_the_object() {
        let mut selection = Selection::new(Object::Launcher);
        assert!(selection.set_face(Face::Options));
        assert_eq!(selection.object(), &Object::Launcher);
        assert!(selection.toggle_face());
        assert_eq!(selection.face(), Face::Look);
        // A Dock has no face to switch to.
        let mut dock = Selection::new(dock_main());
        assert!(!dock.set_face(Face::Options));
        assert!(!dock.toggle_face());
        assert_eq!(dock.face(), Face::Look);
    }

    #[test]
    fn the_part_and_the_state_are_dormant_on_options_and_back_on_look() {
        let mut selection = launcher_deep();
        assert!(selection.set_face(Face::Options));
        assert_eq!(selection.part(), None);
        assert_eq!(selection.state(), None);
        assert_eq!(selection.level(), Level::Object);
        assert_eq!(selection.kept_part(), Some("launcher.items"));

        assert!(selection.set_face(Face::Look));
        assert_eq!(selection, launcher_deep());
    }

    #[test]
    fn options_has_no_parts_to_descend_into() {
        let mut selection = Selection::new(Object::Launcher).with_face(Face::Options);
        assert!(!selection.descend_part("launcher.items"));
        assert!(!selection.descend_state("attention"));
        assert_eq!(selection.kept_part(), None);
        // The page of a Dock always has its parts.
        let mut dock = Selection::new(dock_main()).with_face(Face::Options);
        assert!(dock.descend_part("dock.items"));
    }

    #[test]
    fn up_on_options_steps_the_object_and_forgets_the_dormant_part() {
        let mut selection = launcher_deep();
        selection.set_face(Face::Options);
        assert!(selection.up());
        assert!(selection.is_root());
        selection.set_face(Face::Look);
        assert_eq!(selection.part(), None);
    }

    #[test]
    fn an_effect_refuses_look_and_the_launcher_switches() {
        let mut effect = Selection::new(Object::effect("gloof-surface-motion"));
        assert!(!effect.set_face(Face::Look));
        assert!(!effect.toggle_face());
        assert_eq!(effect.face(), Face::Options);
        assert_eq!(effect.clone().with_face(Face::Look), effect);
        let mut launcher = Selection::new(Object::Launcher);
        assert!(launcher.toggle_face());
        assert_eq!(launcher.face(), Face::Options);
        assert!(launcher.set_face(Face::Look));
    }

    // -- The old routes ------------------------------------------------------------------------

    /// The selection an old path reads as; the `Objects` root when the text is not a route.
    fn from_path(path: &str) -> Selection {
        Route::from_path(path)
            .map(|route| Selection::from_route(&route))
            .unwrap_or_default()
    }

    #[test]
    fn the_old_paths_of_the_objects_read_as_the_object_on_options() {
        let options = |object: Object| Selection::new(object).with_face(Face::Options);
        for (path, expected) in [
            (
                "objects/status-bars",
                Selection::root().with_face(Face::Options),
            ),
            ("objects/launcher", options(Object::Launcher)),
            ("objects/docks/*", options(Object::Type { kind: DOCK })),
            ("objects/status-bars/*", options(Object::Type { kind: BAR })),
            ("objects/docks/main", options(dock_main())),
            // A module reads as its instance: a route carries no zone and no index.
            (
                "objects/status-bars/top/modules",
                options(Object::instance(BAR, "top")),
            ),
            (
                "objects/module-defaults/battery",
                options(Object::module_type("battery")),
            ),
        ] {
            assert_eq!(from_path(path), expected, "{path}");
        }
    }

    #[test]
    fn the_old_paths_of_the_theme_read_as_the_type_and_its_part_on_look() {
        let part = |object: Object, part: &str| {
            let mut selection = Selection::new(object);
            assert!(selection.descend_part(part), "{part}");
            selection
        };
        for (path, expected) in [
            ("appearance/theme", Selection::root()),
            (
                "appearance/theme#dock",
                Selection::new(Object::Type { kind: DOCK }),
            ),
            (
                "appearance/theme#bar",
                Selection::new(Object::Type { kind: BAR }),
            ),
            (
                "appearance/theme#modules.battery",
                Selection::new(Object::module_type("battery")),
            ),
            (
                "appearance/theme#dock.items",
                part(Object::Type { kind: DOCK }, "dock.items"),
            ),
            (
                "appearance/theme#modules.cpu.chip",
                part(Object::module_type("cpu"), "modules.cpu.chip"),
            ),
        ] {
            assert_eq!(from_path(path), expected, "{path}");
        }
    }

    #[test]
    fn the_appearance_tab_of_an_instance_opens_it_on_look() {
        let route = Route::new(Element::Docks(Some(ObjectTarget::Instance {
            name: "main".to_owned(),
            tab: InstanceTab::Appearance,
        })));
        assert_eq!(Selection::from_route(&route), Selection::new(dock_main()));
        for tab in [InstanceTab::Properties, InstanceTab::Modules] {
            let route = Route::new(Element::Docks(Some(ObjectTarget::Instance {
                name: "main".to_owned(),
                tab,
            })));
            assert_eq!(
                Selection::from_route(&route),
                Selection::new(dock_main()).with_face(Face::Options)
            );
        }
    }

    #[test]
    fn the_list_pages_and_the_coming_soon_pages_read_as_the_objects_root() {
        let root = Selection::root().with_face(Face::Options);
        for element in [
            Element::StatusBars(None),
            Element::Docks(None),
            Element::Switcher,
            Element::Island,
            Element::ModuleDefaults(None),
        ] {
            assert_eq!(Selection::from_route(&Route::new(element)), root);
        }
    }

    #[test]
    fn a_deep_theme_node_reads_as_its_part() {
        let route = Route::from_path("appearance/theme/violet#dock.items.shadow.color").unwrap();
        let selection = Selection::from_route(&route);
        assert_eq!(selection.object(), &Object::Type { kind: DOCK });
        assert_eq!(selection.part(), Some("dock.items"));
        assert_eq!(selection.face(), Face::Look);
    }

    #[test]
    fn the_shared_modules_pages_read_as_the_root() {
        for path in [
            "appearance/theme#modules",
            "appearance/theme#modules.common",
            "appearance/theme#modules.common.chip",
        ] {
            assert_eq!(from_path(path), Selection::root(), "{path}");
        }
    }

    #[test]
    fn a_module_types_chip_reads_as_a_part_of_the_module_type() {
        let selection = from_path("appearance/theme#modules.cpu.chip.border.color");
        assert_eq!(selection.object(), &Object::module_type("cpu"));
        assert_eq!(selection.part(), Some("modules.cpu.chip"));
    }

    #[test]
    fn the_nodes_a_dock_or_a_bar_keeps_for_a_module_read_as_the_module() {
        let module_part = |path: &str, module_type: &str| {
            let selection = from_path(path);
            assert_eq!(
                selection.object(),
                &Object::module_type(module_type),
                "{path}"
            );
            assert_eq!(selection.face(), Face::Look, "{path}");
            selection
        };
        let indicators = module_part(
            "appearance/theme#dock.modules.applications.indicators",
            "applications",
        );
        assert_eq!(
            indicators.part(),
            Some("dock.modules.applications.indicators")
        );
        assert_eq!(indicators.reach(), &Reach::Parent);
        // A route reads the first level only, the setting under it included.
        let focus = module_part(
            "appearance/theme#dock.modules.applications.indicators.focus.color",
            "applications",
        );
        assert_eq!(focus, indicators);
        let tray = module_part("appearance/theme#dock.modules.tray.gap", "systray");
        assert_eq!(tray.part(), Some("dock.modules.tray"));
        let size = module_part(
            "appearance/theme#bar.modules.applications.gap",
            "applications",
        );
        assert_eq!(size.part(), Some("bar.modules.applications"));
        // The container alone is the module.
        let whole = module_part("appearance/theme#dock.modules.applications", "applications");
        assert_eq!(whole.part(), None);
        // A variation is the module's own setting, as the object reads it: no part, no level (the
        // layer of the object is where it is written).
        let separator = module_part("appearance/theme#dock.modules.separator.width", "separator");
        assert_eq!(
            (separator.part(), separator.reach()),
            (None, &Reach::Parent)
        );
        let icons = module_part(
            "appearance/theme#bar.modules.applications.icons.tint",
            "applications",
        );
        assert_eq!(icons.part(), Some("modules.applications.icons"));
        assert_eq!(icons.reach(), &Reach::Parent);
        // What no module holds stays on the object, with no part.
        for path in [
            "appearance/theme#dock.modules",
            "appearance/theme#dock.modules.text.size",
            "appearance/theme#bar.modules.common.padding",
        ] {
            let selection = from_path(path);
            assert!(matches!(selection.object(), Object::Type { .. }), "{path}");
            assert_eq!(selection.part(), None, "{path}");
        }
    }

    #[test]
    fn the_launcher_node_of_the_theme_reads_as_the_launcher_and_its_part_on_look() {
        let whole = from_path("appearance/theme#launcher");
        assert_eq!(whole, Selection::new(Object::Launcher));
        assert_eq!(whole.face(), Face::Look);
        let items = from_path("appearance/theme#launcher.items.radius");
        assert_eq!(items.object(), &Object::Launcher);
        assert_eq!(items.part(), Some("launcher.items"));
    }

    #[test]
    fn unmappable_routes_fall_back_to_the_objects_root() {
        let fallbacks = [
            "overview",
            "appearance",
            "appearance/effects",
            "appearance/effects/gloof-dock-app-response",
            "library/themes",
            "library/modules/battery",
            "updates",
            "advanced",
            "appearance/theme#foundations",
            "appearance/theme#nothing.at.all",
            "appearance/theme#docker.items",
        ];
        for path in fallbacks {
            let route = Route::from_path(path).unwrap();
            assert_eq!(Selection::try_from_route(&route), None, "{path}");
            assert_eq!(Selection::from_route(&route), Selection::root(), "{path}");
        }
        // Text that is not a route at all.
        for path in ["", "nonsense", "objects/docks/a/b/c/d", "//"] {
            assert_eq!(from_path(path), Selection::root(), "{path:?}");
        }
        let library = Route::new(Element::Library {
            tab: LibraryTab::Setups,
            item: None,
        });
        assert_eq!(Selection::from_route(&library), Selection::root());
    }

    #[test]
    fn every_registry_node_a_selection_names_exists() {
        let registry = Registry::from_value(&loof_registry::Registry.to_json())
            .expect("the compiled registry");
        for node in [
            "dock",
            "bar",
            "dock.items",
            "dock.frame",
            "dock.background",
            "bar.modules",
        ] {
            assert!(registry.node(node).is_some(), "{node}");
        }
        // The Theme node of an object is the registry's own for each object type.
        for kind in [DOCK, BAR] {
            assert!(registry.node(kind.theme_node()).is_some());
        }
        // A module type and its chip: the parts the Theme generates for each module type are one
        // level under `modules.<type>`, as the selection reads them.
        // A part is a generated node of a module type whose parent is not itself generated
        // (`modules.cpu.chip`, not `modules.cpu.chip.border`).
        let parts: Vec<_> = registry
            .nodes()
            .iter()
            .filter(|node| node.generated_from.is_some())
            .filter_map(|node| {
                let module_type = node.module_type.as_deref()?;
                let (type_id, _) = node.id.rsplit_once('.')?;
                registry
                    .node(type_id)?
                    .module_type
                    .is_none()
                    .then_some((module_type, node.id.as_str()))
            })
            .collect();
        assert!(!parts.is_empty());
        for (module_type, node_id) in parts {
            let mut selection =
                Selection::new(Object::module_type(config_module_type(module_type)));
            assert!(selection.descend_part(node_id), "{node_id}");
            assert_eq!(selection.part(), Some(node_id));
        }
    }

    /// `PLACED_PARTS` and `NOT_MODULES` are the selection's copy of what the registry says: they stay
    /// what the funnel lists.
    #[test]
    fn the_parts_a_dock_and_a_bar_keep_for_a_module_are_the_registrys() {
        let registry = Registry::from_value(&loof_registry::Registry.to_json())
            .expect("the compiled registry");
        let visible = |node: &str| {
            let prefix = format!("{node}.");
            registry.params().iter().any(|param| {
                param.id.starts_with(&prefix)
                    && param.document == "theme"
                    && param.level == "simple"
                    && param.status != "orphan"
                    && !param.derived
                    && !param
                        .id
                        .split('.')
                        .any(|s| matches!(s, "composed" | "motion"))
            })
        };
        let below = |node: &str| -> Vec<String> {
            registry
                .nodes()
                .iter()
                .filter(|child| child.generated_from.is_none())
                .filter_map(|child| child.id.strip_prefix(&format!("{node}.")))
                .filter(|rest| !rest.contains('.') && !matches!(*rest, "composed" | "motion"))
                .map(str::to_owned)
                .collect()
        };
        let mut found: Vec<(String, Vec<String>, Vec<String>)> = Vec::new();
        for node in registry.nodes() {
            let segments: Vec<&str> = node.id.split('.').collect();
            let ["dock" | "bar", "modules", segment] = segments.as_slice() else {
                continue;
            };
            if node.generated_from.is_some() {
                continue;
            }
            // Everything that is not a module of the catalog is listed, and nothing else.
            let module = registry.node(&format!("modules.{segment}")).is_some();
            assert_eq!(
                module,
                !NOT_MODULES.contains(segment),
                "{}: a module, or listed in NOT_MODULES",
                node.id
            );
            if !module {
                continue;
            }
            let parts: Vec<String> = below(&node.id)
                .into_iter()
                .filter(|child| visible(&format!("{}.{child}", node.id)))
                .collect();
            let parts = if parts.is_empty() && visible(&node.id) {
                vec![node.id.clone()]
            } else {
                parts
                    .iter()
                    .map(|part| format!("{}.{part}", node.id))
                    .collect()
            };
            for id in parts {
                let subs: Vec<String> = below(&id)
                    .into_iter()
                    .filter(|sub| visible(&format!("{id}.{sub}")))
                    .collect();
                let prefix = format!("{id}.");
                let settings: Vec<String> = registry
                    .params()
                    .iter()
                    .filter(|param| {
                        param.document == "theme"
                            && param.level == "simple"
                            && param.status == "active"
                            && !param.derived
                    })
                    .filter_map(|param| param.id.strip_prefix(&prefix))
                    .filter(|rest| !rest.contains('.'))
                    .map(str::to_owned)
                    .collect();
                found.push((id, subs, settings));
            }
        }
        let table: Vec<(String, Vec<String>, Vec<String>)> = PLACED_PARTS
            .iter()
            .map(|placed| {
                let owned = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect();
                (
                    placed.part.to_owned(),
                    owned(placed.subs),
                    owned(placed.settings),
                )
            })
            .collect();
        let sorted = |mut list: Vec<(String, Vec<String>, Vec<String>)>| {
            for (_, subs, settings) in &mut list {
                subs.sort();
                settings.sort();
            }
            list.sort();
            list
        };
        assert_eq!(sorted(found), sorted(table));
    }

    // -- Popups, all the modules, the second level ----------------------------------------------

    #[test]
    fn the_popups_and_all_the_modules_are_objects_of_the_theme() {
        let popups = Selection::new(Object::Popups);
        assert_eq!(popups.object().theme_node().as_deref(), Some("surfaces"));
        assert_eq!(popups.faces(), &[Face::Look]);
        assert_eq!(popups.face(), Face::Look);
        assert_eq!(popups.object().kind(), None);
        assert_eq!(labels(&popups), ["Theme", "Popups"]);

        let shared = Selection::new(Object::AllModules);
        assert_eq!(
            shared.object().theme_node().as_deref(),
            Some("modules.common")
        );
        assert_eq!(shared.faces(), &[Face::Look]);
        assert_eq!(
            labels(&shared),
            ["Theme", "Modules", "Shared by all modules"]
        );
        let mut popups = Selection::new(Object::Popups);
        assert!(popups.up());
        assert!(popups.is_root());
    }

    #[test]
    fn what_all_the_modules_share_has_no_options() {
        let mut shared = Selection::new(Object::AllModules);
        assert!(!shared.set_face(Face::Options));
        assert!(!shared.toggle_face());
        assert_eq!(shared.face(), Face::Look);
        // Reached from the options of a module type, it opens on its only face.
        let mut selection = Selection::new(Object::module_type("battery")).with_face(Face::Options);
        selection.select_object(Object::AllModules);
        assert_eq!(selection.face(), Face::Look);
    }

    #[test]
    fn the_list_of_the_modules_is_a_page_with_no_theme_node() {
        let list = Selection::new(Object::Modules);
        assert_eq!(list.object().theme_node(), None);
        assert_eq!(list.object().kind(), None);
        assert_eq!(list.object().look_reach(&|name| name.to_owned()), None);
        assert_eq!(list.object().all_of(), None);
        assert_eq!(labels(&list), ["Theme", "Modules"]);
        assert!(list.is_page() && !list.is_root());
        assert_eq!(list.level(), Level::Object);
        assert!(Selection::root().is_page());
        assert!(!Selection::new(Object::AllModules).is_page());
        // It holds no part, and one step up is the root.
        let mut list = list;
        assert!(!list.descend_part("modules.common"));
        assert!(list.up());
        assert!(list.is_root());
    }

    #[test]
    fn the_composition_is_a_page_with_no_theme_node_whose_way_up_is_the_root() {
        let page = Selection::new(Object::Composition);
        assert_eq!(page.object().theme_node(), None);
        assert_eq!(page.object().kind(), None);
        assert_eq!(page.object().look_reach(&|name| name.to_owned()), None);
        assert_eq!(page.object().all_of(), None);
        assert_eq!(labels(&page), ["Theme", "Layers"]);
        assert!(page.is_page() && !page.is_root());
        assert_eq!(page.level(), Level::Object);
        // It keeps the face of the object before it, like the list of the modules.
        for face in Face::ALL {
            let mut selection = Selection::new(Object::Launcher).with_face(face);
            selection.select_object(Object::Composition);
            assert_eq!(selection.face(), face);
        }
        let mut page = page;
        assert!(!page.descend_part("modules.common"));
        assert!(page.up());
        assert!(page.is_root());
    }

    #[test]
    fn the_list_of_the_modules_keeps_the_face_of_the_object_before_it() {
        // From `Look`, a module type opens on `Look`; from `Options`, on `Options`: the list shows no
        // tab, so it does not change the face on the way.
        for face in Face::ALL {
            let mut selection = Selection::new(Object::Launcher).with_face(face);
            selection.select_object(Object::Modules);
            assert_eq!(selection.face(), face);
            assert_eq!(selection.faces(), &[Face::Look, Face::Options]);
            // A module type is one page, whatever the face before it.
            selection.select_object(Object::module_type("applications"));
            assert_eq!(selection.face(), Face::Look);
            // The way back is the list.
            assert!(selection.up());
            assert_eq!(selection.object(), &Object::Modules);
        }
    }

    #[test]
    fn a_click_on_a_module_chip_keeps_the_face_and_the_way_back_is_the_instance() {
        for scope in Scope::ALL {
            let mut selection = Selection::new(dock_main()).with_scope(scope);
            selection.select_object(cpu_in_main());
            assert_eq!(selection.object(), &cpu_in_main());
            assert_eq!(selection.face(), Face::Look, "one page");
            // A placed module is the module in its Dock, whatever the page left wrote for.
            assert_eq!(selection.scope(), Scope::Here, "the module in its dock");
            assert_eq!(selection.in_all_of(), None);
            assert!(selection.up());
            assert_eq!(selection.object(), &dock_main());
            assert_eq!(
                selection.scope(),
                Scope::Here,
                "the way back is the page of that dock"
            );
        }
    }

    #[test]
    fn the_popups_refuse_options() {
        let mut popups = Selection::new(Object::Popups);
        assert!(!popups.set_face(Face::Options));
        assert!(!popups.toggle_face());
        // A kind of popup is the page of the Popups at its level, not a part of its own.
        assert!(popups.descend_part("surfaces.flyout"));
        assert_eq!(popups.part(), None);
        assert_eq!(popups.reach(), &Reach::narrow("flyout"));
    }

    #[test]
    fn all_the_modules_go_down_to_the_shared_node() {
        let mut modules = Selection::new(Object::AllModules);
        assert!(modules.descend_part("modules.common.chip.border.color"));
        assert_eq!(modules.part(), Some("modules.common.chip"));
    }

    #[test]
    fn the_surfaces_nodes_read_as_the_popups_and_all_modules_stay_the_root() {
        let selection = from_path("appearance/theme#surfaces.flyout");
        assert_eq!(selection.object(), &Object::Popups);
        assert_eq!(selection.part(), None);
        assert_eq!(selection.reach(), &Reach::narrow("flyout"));
        // A route reads the first level only.
        let deep = from_path("appearance/theme#surfaces.flyout.background.color");
        assert_eq!(deep, selection);
        let object = from_path("appearance/theme#surfaces");
        assert_eq!(object, Selection::new(Object::Popups));
        // `modules.common` is still the Objects root (the existing reading), whatever the selection.
        assert_eq!(
            from_path("appearance/theme#modules.common"),
            Selection::root()
        );
    }

    #[test]
    fn a_popup_part_goes_down_twice_and_up_twice() {
        let registry_label = |id: &str| match id {
            "surfaces.flyout" => Some("Flyout".to_owned()),
            "surfaces.flyout.background" => Some("Background".to_owned()),
            _ => None,
        };
        let mut selection = Selection::new(Object::Popups);
        assert!(selection.descend_part("surfaces.flyout"));
        assert_eq!(selection.part(), None);
        assert_eq!(selection.reach(), &Reach::narrow("flyout"));
        assert!(selection.descend_part("surfaces.flyout.background"));
        assert_eq!(selection.part(), Some("surfaces.flyout.background"));
        assert!(selection.descend_part("surfaces.flyout.background.grain.size"));
        assert_eq!(selection.part(), Some("surfaces.flyout.background"));
        let crumbs: Vec<String> = selection
            .breadcrumb_with(&registry_label)
            .into_iter()
            .map(|crumb| crumb.label)
            .collect();
        assert_eq!(crumbs, ["Theme", "Popups", "Flyout", "Background"]);
        assert_eq!(selection.level(), Level::Part);
        // Up to the page of the Flyouts, then to All popups, then the root.
        assert!(selection.up());
        assert_eq!(selection.part(), None);
        assert_eq!(selection.reach(), &Reach::narrow("flyout"));
        assert!(selection.up());
        assert_eq!(selection, Selection::new(Object::Popups));
        assert!(selection.up());
        assert!(selection.is_root());
    }

    #[test]
    fn the_modules_of_a_dock_are_no_part_of_it() {
        let mut selection = Selection::new(dock_main());
        for node in [
            "dock.modules",
            "dock.modules.tray",
            "dock.modules.tray.gap",
            "dock.modules.applications.indicators",
        ] {
            assert!(!selection.descend_part(node), "{node}");
        }
        assert_eq!(selection.part(), None);
        // Elsewhere, a deeper node is still read as its first-level part.
        assert!(selection.descend_part("dock.items.shadow.color"));
        assert_eq!(selection.part(), Some("dock.items"));
    }

    fn applications() -> Selection {
        Selection::new(Object::module(
            DOCK,
            "main",
            Zone::Center,
            1,
            "applications",
        ))
    }

    #[test]
    fn a_module_goes_down_into_the_nodes_its_object_keeps_for_it() {
        let mut selection = applications();
        // Its own nodes, as before.
        assert!(selection.descend_part("modules.applications.icons.tint"));
        assert_eq!(selection.part(), Some("modules.applications.icons"));
        // A container of the Dock goes down to its child, and one level more.
        assert!(selection.descend_part("dock.modules.applications.indicators.edge-offset"));
        assert_eq!(
            selection.part(),
            Some("dock.modules.applications.indicators")
        );
        assert!(selection.descend_part("dock.modules.applications.indicators.focus.shadow.blur"));
        assert_eq!(
            selection.part(),
            Some("dock.modules.applications.indicators.focus")
        );
        // Up climbs the two levels, then the module.
        assert!(selection.up());
        assert_eq!(
            selection.part(),
            Some("dock.modules.applications.indicators")
        );
        assert!(selection.up());
        assert_eq!(selection.part(), None);
        assert_eq!(selection.object(), applications().object());
        assert!(selection.up());
        assert_eq!(selection.object(), &dock_main());
        // A node with settings only is a part itself, in a Status bar as in a Dock.
        for (node, part) in [
            ("bar.modules.applications.gap", "bar.modules.applications"),
            ("bar.modules.applications", "bar.modules.applications"),
        ] {
            let mut selection = applications();
            assert!(selection.descend_part(node), "{node}");
            assert_eq!(selection.part(), Some(part));
            assert!(selection.up());
            assert_eq!(selection.part(), None);
        }
        let mut tray = Selection::new(Object::module_type("systray"));
        assert!(tray.descend_part("dock.modules.tray.gap"));
        assert_eq!(tray.part(), Some("dock.modules.tray"));
    }

    #[test]
    fn a_variation_or_a_container_is_no_part_of_a_module() {
        let mut selection = applications();
        // The container itself, its generated variations and the nodes of another module.
        for node in [
            "dock.modules.applications",
            "dock.modules.applications.icons",
            "dock.modules.applications.icons.tint",
            "dock.modules.tray",
            "dock.items",
        ] {
            assert!(!selection.descend_part(node), "{node}");
        }
        let mut separator = Selection::new(Object::module_type("separator"));
        for node in ["dock.modules.separator", "bar.modules.separator.width"] {
            assert!(!separator.descend_part(node), "{node}");
        }
        assert_eq!(selection.part(), None);
        assert_eq!(separator.part(), None);
    }

    #[test]
    fn going_down_a_module_and_back_up_keeps_no_level_and_no_mode() {
        // The mode of an object (its layer, or the generic) is not the selection's: the
        // trip Dock › Applications › Indicators › Open window and back leaves nothing on the way.
        let mut selection = Selection::new(dock_main());
        selection.select_object(Object::module(
            DOCK,
            "main",
            Zone::Center,
            0,
            "applications",
        ));
        assert!(selection.descend_part("dock.modules.applications.indicators"));
        assert!(selection.descend_part("dock.modules.applications.indicators.open-window"));
        assert_eq!(selection.reach(), &Reach::Parent);
        assert!(selection.up());
        assert!(selection.up());
        assert!(selection.up());
        assert_eq!(selection.object(), &dock_main());
        assert_eq!(selection.reach(), &Reach::Parent);
        assert_eq!(selection, Selection::new(dock_main()).designated());
    }

    #[test]
    fn the_second_level_survives_persistence_and_an_old_path_keeps_the_first() {
        let mut selection = Selection::new(Object::Popups);
        selection.descend_part("surfaces.panel.frame");
        let json = serde_json::to_string(&selection).unwrap();
        assert_eq!(serde_json::from_str::<Selection>(&json).unwrap(), selection);
        // An old path reads the first level: the page of the Panels.
        let back = from_path("appearance/theme#surfaces.panel.frame");
        assert_eq!(back.part(), None);
        assert_eq!(back.reach(), &Reach::narrow("panel"));
    }

    // -- Breadcrumb -----------------------------------------------------------------------------

    fn labels(selection: &Selection) -> Vec<String> {
        selection
            .breadcrumb()
            .into_iter()
            .map(|crumb| crumb.label)
            .collect()
    }

    #[test]
    fn the_breadcrumb_follows_the_funnel() {
        assert_eq!(labels(&Selection::root()), ["Theme"]);
        assert_eq!(labels(&Selection::new(dock_main())), ["Theme", "Dock main"]);
        assert_eq!(
            labels(&deep()),
            ["Theme", "Dock main", "Items", "Attention"]
        );
        assert_eq!(
            labels(&Selection::new(Object::Type { kind: BAR })),
            ["Theme", "Bars"]
        );
        assert_eq!(
            labels(&Selection::new(Object::Launcher)),
            ["Theme", "Launcher"]
        );
    }

    #[test]
    fn a_module_sits_under_its_instance_in_the_breadcrumb() {
        let mut selection = Selection::new(cpu());
        selection.descend_part("modules.cpu.chip");
        assert_eq!(labels(&selection), ["Theme", "Bar top", "Cpu", "Chip"]);
    }

    #[test]
    fn registry_labels_replace_the_humanized_keys() {
        let mut selection = Selection::new(cpu());
        selection.descend_part("modules.cpu.chip");
        let registry_label = |id: &str| match id {
            "modules.cpu" => Some("CPU".to_owned()),
            "modules.cpu.chip" => Some("CPU chip".to_owned()),
            _ => None,
        };
        let crumbs: Vec<String> = selection
            .breadcrumb_with(&registry_label)
            .into_iter()
            .map(|crumb| crumb.label)
            .collect();
        assert_eq!(crumbs, ["Theme", "Bar top", "CPU", "CPU chip"]);
    }

    #[test]
    fn a_crumb_leads_to_the_selection_of_its_level_on_the_same_face() {
        let selection = deep();
        let crumbs = selection.breadcrumb();
        assert_eq!(crumbs.len(), 4);
        assert_eq!(crumbs[0].target, Selection::root());
        assert_eq!(crumbs[1].target, Selection::new(dock_main()));
        assert_eq!(crumbs[3].target, selection);
        let levels: Vec<Level> = crumbs.iter().map(|crumb| crumb.level).collect();
        assert_eq!(
            levels,
            [Level::Root, Level::Object, Level::Part, Level::State]
        );

        // On Options the part and the state are not shown, so neither are their crumbs (the
        // Launcher: a Dock has no Options any more).
        let options = launcher_deep().with_face(Face::Options);
        assert_eq!(labels(&options), ["Theme", "Launcher"]);
        assert!(
            options
                .breadcrumb()
                .iter()
                .all(|crumb| crumb.target.face() == Face::Options)
        );
    }

    #[test]
    fn describe_says_the_face_and_the_path() {
        assert_eq!(
            deep().describe(),
            "Appearance · Theme › Dock main › Items › Attention"
        );
        assert_eq!(
            Selection::new(Object::Launcher).describe(),
            "Appearance · Theme › Launcher"
        );
    }

    // -- Mode switch ----------------------------------------------------------------------------

    #[test]
    fn a_compact_full_compact_trip_changes_nothing() {
        for object in every_object() {
            let mut base = Selection::new(object.clone());
            if let Some(node) = object.theme_node() {
                base.descend_part(&format!("{node}.part"));
                base.descend_state("rest");
            }
            for face in base.faces() {
                let selection = base.clone().with_face(*face);
                let mut session = CarveSession::new(selection.clone());
                assert_eq!(session.mode(), Mode::Compact);

                session.show_full();
                assert_eq!(session.mode(), Mode::Full);
                assert_eq!(session.selection(), &selection, "{}", selection.describe());

                assert_eq!(session.show_compact(), &selection);
                assert_eq!(session.mode(), Mode::Compact);
            }
        }
    }

    #[test]
    fn several_trips_and_face_switches_keep_the_funnel() {
        let mut session = CarveSession::new(launcher_deep());
        for _ in 0..3 {
            session.show_full();
            session.show_compact();
            // Options in compact mode, then full, then back to Look in compact.
            assert!(session.selection_mut().set_face(Face::Options));
            session.show_full();
            session.show_compact();
            assert!(session.selection_mut().set_face(Face::Look));
        }
        assert_eq!(session.selection(), &launcher_deep());
    }

    // -- Serde ----------------------------------------------------------------------------------

    #[test]
    fn a_selection_round_trips_through_json() {
        for object in every_object() {
            let mut selection = Selection::new(object.clone());
            if let Some(node) = object.theme_node() {
                selection.descend_part(&format!("{node}.part"));
                selection.descend_state("attention");
            }
            for face in selection.faces() {
                let selection = selection.clone().with_face(*face);
                let json = serde_json::to_string(&selection).unwrap();
                let back: Selection = serde_json::from_str(&json).unwrap();
                assert_eq!(back, selection, "{json}");
            }
        }
    }

    #[test]
    fn the_json_form_is_stable_and_readable() {
        let json = serde_json::to_value(deep()).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "object": { "instance": { "kind": "dock", "name": "main" } },
                "part": "dock.items",
                "state": "attention",
                "face": "look",
            })
        );
        let module = serde_json::to_value(Selection::new(cpu()).designated()).unwrap();
        assert_eq!(module["object"]["module"]["zone"], "end");
        assert_eq!(module["object"]["module"]["module_type"], "cpu");
        assert_eq!(module["face"], "look");
        // The scope says itself only when it is this one only.
        assert_eq!(module["scope"], "here");
        let launcher =
            serde_json::to_value(Selection::new(Object::Launcher).with_face(Face::Options))
                .unwrap();
        assert_eq!(launcher["face"], "options");
    }

    #[test]
    fn a_selection_opens_on_the_parent_and_its_json_form_does_not_say_so() {
        let selection = Selection::new(Object::Popups);
        assert_eq!(selection.reach(), &Reach::Parent);
        assert!(
            serde_json::to_value(&selection)
                .unwrap()
                .get("reach")
                .is_none()
        );
        // A selection written before the level existed reads back on the parent.
        let old: Selection =
            serde_json::from_str(r#"{"object":"popups","part":null,"state":null,"face":"look"}"#)
                .unwrap();
        assert_eq!(old.reach(), &Reach::Parent);
        // A level survives persistence.
        let flyout = selection.with_reach(Reach::narrow("flyout"));
        let back: Selection =
            serde_json::from_str(&serde_json::to_string(&flyout).unwrap()).unwrap();
        assert_eq!(back.reach(), &Reach::narrow("flyout"));
    }

    #[test]
    fn the_level_crosses_the_parts_and_the_states_and_nothing_widens_it() {
        let mut selection = Selection::new(dock_main());
        assert!(selection.set_reach(Reach::narrow("main")));
        assert!(selection.descend_part("dock.items"));
        assert!(selection.descend_state("attention"));
        assert_eq!(selection.reach(), &Reach::narrow("main"));
        // Up through the state and the part: the level is the page's, not the part's.
        assert!(selection.up());
        assert!(selection.up());
        assert_eq!(
            selection.reach(),
            &Reach::narrow("main"),
            "Esc never widens"
        );
        // Another object is another page, which opens on its parent.
        assert!(selection.up());
        assert_eq!(selection.reach(), &Reach::Parent);
        let mut module = Selection::new(cpu());
        module.set_reach(Reach::narrow("dock"));
        assert!(module.up(), "a module goes up to its instance");
        assert_eq!(module.reach(), &Reach::Parent);
        let mut other = Selection::new(dock_main()).with_reach(Reach::narrow("main"));
        other.select_object(Object::Popups);
        assert_eq!(other.reach(), &Reach::Parent);
    }

    #[test]
    fn the_level_sleeps_on_options_and_is_back_with_look() {
        let mut selection = Selection::new(Object::Launcher).with_reach(Reach::narrow("main"));
        assert!(selection.set_face(Face::Options));
        assert_eq!(selection.reach(), &Reach::Parent, "Options has no level");
        assert_eq!(selection.kept_reach(), &Reach::narrow("main"));
        assert!(
            !selection.set_reach(Reach::Parent),
            "a level is entered on Look only"
        );
        assert_eq!(selection.kept_reach(), &Reach::narrow("main"));
        assert!(selection.set_face(Face::Look));
        assert_eq!(selection.reach(), &Reach::narrow("main"));
    }

    #[test]
    fn the_dormant_part_survives_persistence() {
        let mut selection = launcher_deep();
        selection.set_face(Face::Options);
        let back: Selection =
            serde_json::from_str(&serde_json::to_string(&selection).unwrap()).unwrap();
        let mut back = back;
        back.set_face(Face::Look);
        assert_eq!(back, launcher_deep());
    }
}
