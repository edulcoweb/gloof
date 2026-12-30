//! The right-click menus of a Dock and of a Bar, only ever with the key of
//! `customize_modifier` held (Shift by default, [`Modifier`]): on what shows between the items,
//! `Customize Top bar` and `Add a module`; on a module, `Customize Clock`, `Customize Top bar`,
//! then `Remove Clock` and `Add a module`. That combination opens gloof's menu on **every** module,
//! whatever its own right-click does (a Flyout, an application's menu, an icon of the tray, a
//! Gloofy with an action), and never reaches the module. A right-click alone opens no menu of
//! gloof's: it does the module's own action, or nothing ([`decide`], [`decide_background`]).
//!
//! Every entry asks the core to open Settings, next to the object: `system.open_settings` with the
//! route of the object (and of the module where it stands, `loof_ipc::system::module_route_node`),
//! `presentation: "carve"`, the point of the click and the window of the surface, and for `Remove`
//! and `Add` the action Settings does there (`remove-module`, `add-module`). The shell never writes
//! the configuration: the removal is Settings' own, live, with its `Undo`. Both figures are
//! **physical pixels of the virtual desktop** (the contract of `loof_ipc::system::OpenSettings`):
//! Settings picks the monitor from the anchor and keeps the editor clear of the rectangle.
//!
//! The menus are plain data ([`entries`], [`module_entries`]); [`open`] and [`open_module`] turn
//! the click into its physical figures and show them, in the popup the other menus of the shell use
//! (it follows the Theme). An item keeps its own menu: the handlers of the items stop the click, so
//! it never reaches the surface behind them. Nothing here runs while no menu is asked for: a module
//! only carries its listener ([`RightClick`]), which reads nothing until a right button goes down on
//! it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, DispatchPhase, IntoElement, MouseButton, MouseDownEvent, Pixels,
    Point, Window, px,
};
use loof_ipc::object_names::{self, Noun};
use loof_ipc::system::{self, Avoid, SettingsAction};
use serde_json::{Value, json};

use crate::args::Edge;
use crate::core_link::Command;
use crate::popup::MenuEntry;

/// What the menu edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Dock,
    StatusBar,
}

impl Kind {
    fn noun(self) -> Noun {
        match self {
            Self::Dock => Noun::Dock,
            Self::StatusBar => Noun::Bar,
        }
    }

    /// The segment of the Settings route that lists these objects.
    fn route_segment(self) -> &'static str {
        match self {
            Self::Dock => "docks",
            Self::StatusBar => "status-bars",
        }
    }

    /// The menu is owned by the surface, so that a second right-click replaces it.
    fn owner(self, surface: &str) -> String {
        match self {
            Self::Dock => format!("dock-background:{surface}"),
            Self::StatusBar => format!("bar-background:{surface}"),
        }
    }
}

/// A module under the right-click: its type, as the registry names it (`datetime`, `tray`), and
/// where it is declared, its zone (0 Start, 1 Center, 2 End) and its index there, as Pick names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleAt {
    pub segment: String,
    pub zone: usize,
    pub index: usize,
}

impl ModuleAt {
    pub fn new(segment: impl Into<String>, zone: usize, index: usize) -> Self {
        Self {
            segment: segment.into(),
            zone,
            index,
        }
    }

    /// The module of the slot `zone:index` Pick tags it with.
    pub fn of_slot(segment: impl Into<String>, slot: &str) -> Option<Self> {
        let (zone, index) = crate::pick::slot_of(slot)?;
        Some(Self::new(segment, zone, index))
    }

    /// What the module is called in the menu: the registry's label of its type (`CPU`), its type
    /// otherwise.
    pub fn label(&self) -> String {
        loof_registry::Registry
            .node(&format!("modules.{}", self.segment))
            .map(|node| node.label.to_owned())
            .unwrap_or_else(|| {
                let mut words = self.segment.replace(['-', '_'], " ");
                if let Some(first) = words.get_mut(0..1) {
                    first.make_ascii_uppercase();
                }
                words
            })
    }

    /// The node of the route that names it where it stands.
    fn route_node(&self) -> Option<String> {
        let zone = ["start", "center", "end"].get(self.zone)?;
        system::module_route_node(&self.segment, zone, self.index)
    }
}

/// The registry segment of a module of a Bar or a Dock (`cpu`, `tray`, `separator`), the type its
/// menu names; `None` for a module the shell does not know, which has no menu of its own (the one
/// of the object answers).
pub fn module_segment(module: &crate::bar::Module) -> Option<&'static str> {
    use crate::bar::Module;
    match (module.chip_kind(), module) {
        (Some(kind), _) => Some(crate::pick::type_of(kind)),
        (None, Module::Separator) => Some("separator"),
        (None, Module::Spacer(_)) => Some("spacer"),
        _ => None,
    }
}

/// A Bar or a Dock the core declared, as its title reads it: `type`, name, edge, and the number of
/// its screen (`1` for the main one, as Settings numbers them), `None` when it is not connected.
type Declared = (String, String, String, Option<usize>);

thread_local! {
    /// The Bars and the Docks the core declared, in the order of the configuration: what their
    /// titles are read from ([`object_title`]).
    static OBJECTS: RefCell<Vec<Declared>> = const { RefCell::new(Vec::new()) };
}

/// Keeps the objects the core declared, for their titles in the menus; their screens are read once
/// here, not at each menu.
pub fn set_objects(specs: &[crate::args::SurfaceSpec]) {
    let screens: Vec<crate::monitor::Candidate> = loof_monitor::list()
        .into_iter()
        .map(|monitor| crate::monitor::Candidate {
            device: monitor.device,
            physical_id: monitor.physical_id,
            primary: monitor.primary,
        })
        .collect();
    let objects = specs
        .iter()
        .map(|spec| {
            (
                spec.kind.clone(),
                spec.name.to_string(),
                spec.edge.clone(),
                screen_number(&spec.monitor, &screens),
            )
        })
        .collect();
    OBJECTS.with_borrow_mut(|known| *known = objects);
}

/// The number of the screen `target` designates among `screens` (the list of `loof_monitor`, the
/// main one first, the one the core gives Settings): its rank, from 1. `None` when it is not
/// connected or no screen was read, so that the title falls back to the rule without screens.
fn screen_number(target: &str, screens: &[crate::monitor::Candidate]) -> Option<usize> {
    let device = crate::monitor::device_for(target, screens)?;
    let mut ordered: Vec<&crate::monitor::Candidate> = screens.iter().collect();
    ordered.sort_by_key(|screen| !screen.primary);
    ordered
        .iter()
        .position(|screen| screen.device == device)
        .map(|index| index + 1)
}

/// What the object `surface` is called, the way Settings calls it (`Top bar`, `Dock main`,
/// `Bottom dock · Screen 2`).
pub fn object_title(kind: Kind, surface: &str) -> String {
    OBJECTS.with_borrow(|objects| object_title_among(kind, surface, objects))
}

/// [`object_title`] among `objects`.
fn object_title_among(kind: Kind, surface: &str, objects: &[Declared]) -> String {
    let placed: Vec<object_names::Placed<'_>> = objects
        .iter()
        .map(|(type_key, name, edge, screen)| object_names::Placed {
            type_key,
            name,
            edge: Some(edge),
            screen: *screen,
        })
        .collect();
    object_names::placed_title(kind.noun(), surface, &placed)
}

/// A surface name is lowercase letters, digits, `-` and `_`, which the route alphabet allows;
/// anything else (a `/`, a `.`) would not be one segment of the route.
fn surface_ok(surface: &str) -> bool {
    let segment =
        |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"-_".contains(&byte);
    !surface.is_empty() && surface.bytes().all(segment)
}

/// Settings route of the appearance of the object `surface` (`objects/docks/<name>/appearance`), if
/// the name makes a valid route.
pub fn route(kind: Kind, surface: &str) -> Option<String> {
    if !surface_ok(surface) {
        return None;
    }
    let route = format!("objects/{}/{surface}/appearance", kind.route_segment());
    system::is_valid_route_text(&route).then_some(route)
}

/// Settings route of the contents of `surface`, on `module` when there is one
/// (`objects/docks/<name>/modules#modules.datetime.end.2`).
fn contents_route(kind: Kind, surface: &str, module: Option<&ModuleAt>) -> Option<String> {
    if !surface_ok(surface) {
        return None;
    }
    let mut route = format!("objects/{}/{surface}/modules", kind.route_segment());
    if let Some(module) = module {
        route.push('#');
        route.push_str(&module.route_node()?);
    }
    system::is_valid_route_text(&route).then_some(route)
}

/// The parameters of `system.open_settings` for the editor on `route`, with `action` there, or
/// `None` when any part is not one the core would accept (a route with a stray character, an empty
/// rectangle, a coordinate off the virtual desktop): the shell never sends what the core would drop.
fn open_request(
    route: String,
    action: Option<SettingsAction>,
    anchor: (i32, i32),
    avoid: Avoid,
) -> Option<Value> {
    let mut params = json!({
        "route": route,
        "presentation": system::Presentation::Carve.slug(),
        "anchor": { "x": anchor.0, "y": anchor.1 },
        "avoid": avoid,
    });
    if let Some(action) = action {
        params["action"] = json!(action.slug());
    }
    let (read, ignored) = system::OpenSettings::from_params(&params);
    let whole = ignored.is_empty()
        && read.route.is_some()
        && read.action == action
        && read.presentation == Some(system::Presentation::Carve)
        && read.anchor.is_some()
        && read.avoid.is_some();
    whole.then_some(params)
}

/// `Customize Top bar`: the page of the object, designated (for this object only).
pub fn request(kind: Kind, surface: &str, anchor: (i32, i32), avoid: Avoid) -> Option<Value> {
    open_request(route(kind, surface)?, None, anchor, avoid)
}

/// `Customize Clock`: the page of the module, where it stands.
pub fn customize_module_request(
    kind: Kind,
    surface: &str,
    module: &ModuleAt,
    anchor: (i32, i32),
    avoid: Avoid,
) -> Option<Value> {
    open_request(
        contents_route(kind, surface, Some(module))?,
        None,
        anchor,
        avoid,
    )
}

/// `Remove Clock`: the page of the object, the module removed by Settings.
pub fn remove_module_request(
    kind: Kind,
    surface: &str,
    module: &ModuleAt,
    anchor: (i32, i32),
    avoid: Avoid,
) -> Option<Value> {
    open_request(
        contents_route(kind, surface, Some(module))?,
        Some(SettingsAction::RemoveModule),
        anchor,
        avoid,
    )
}

/// `Add a module`: the page of the object, its `Add a module` sheet open.
pub fn add_module_request(
    kind: Kind,
    surface: &str,
    anchor: (i32, i32),
    avoid: Avoid,
) -> Option<Value> {
    open_request(
        contents_route(kind, surface, None)?,
        Some(SettingsAction::AddModule),
        anchor,
        avoid,
    )
}

fn entry(label: String, params: Option<Value>) -> Option<MenuEntry> {
    params.map(|params| MenuEntry::action(label, vec![(system::method::OPEN_SETTINGS, params)]))
}

/// The menu of the background of `surface`: `Customize Top bar`, `Add a module`; what the core
/// would not accept is left out. `anchor` and `avoid` are in physical pixels of the virtual desktop.
pub fn entries(kind: Kind, surface: &str, anchor: (i32, i32), avoid: Avoid) -> Vec<MenuEntry> {
    let customize = format!("Customize {}", object_title(kind, surface));
    [
        entry(customize, request(kind, surface, anchor, avoid)),
        entry(
            "Add a module".to_owned(),
            add_module_request(kind, surface, anchor, avoid),
        ),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The menu of `module` of `surface`: `Customize Clock`, `Customize Top bar` (the object that
/// carries it), then apart `Remove Clock`, `Add a module`. What the core would not accept is left
/// out, and so is a separator with nothing on one side of it.
pub fn module_entries(
    kind: Kind,
    surface: &str,
    module: &ModuleAt,
    anchor: (i32, i32),
    avoid: Avoid,
) -> Vec<MenuEntry> {
    let name = module.label();
    let customize: Vec<MenuEntry> = [
        entry(
            format!("Customize {name}"),
            customize_module_request(kind, surface, module, anchor, avoid),
        ),
        entry(
            format!("Customize {}", object_title(kind, surface)),
            request(kind, surface, anchor, avoid),
        ),
    ]
    .into_iter()
    .flatten()
    .collect();
    let change: Vec<MenuEntry> = [
        entry(
            format!("Remove {name}"),
            remove_module_request(kind, surface, module, anchor, avoid),
        ),
        entry(
            "Add a module".to_owned(),
            add_module_request(kind, surface, anchor, avoid),
        ),
    ]
    .into_iter()
    .flatten()
    .collect();
    let mut entries = customize;
    if !entries.is_empty() && !change.is_empty() {
        entries.push(MenuEntry::Separator);
    }
    entries.extend(change);
    entries
}

/// The key held with a right-click on a Bar or a Dock to open gloof's menus (`customize_modifier`),
/// on a module and on the background. No `Alt`: Alt + right-click on an icon of the tray
/// inspects it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Modifier {
    #[default]
    Shift,
    Ctrl,
}

impl Modifier {
    /// The value of the configuration (`shift`, `ctrl`); `None` for any other.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "shift" => Some(Self::Shift),
            "ctrl" => Some(Self::Ctrl),
            _ => None,
        }
    }

    /// Whether `modifiers` hold this key. `Alt` or the Windows key held as well leave the click to
    /// what they mean elsewhere (Alt + right-click inspects an icon of the tray).
    pub fn held(self, modifiers: &gpui::Modifiers) -> bool {
        let key = match self {
            Self::Shift => modifiers.shift,
            Self::Ctrl => modifiers.control,
        };
        key && !modifiers.alt && !modifiers.platform
    }
}

thread_local! {
    /// The key of `customize_modifier`, given at launch and announced again when it changes.
    static MODIFIER: Cell<Modifier> = const { Cell::new(Modifier::Shift) };
}

/// The key of `customize_modifier` from now on.
pub fn set_modifier(modifier: Modifier) {
    MODIFIER.set(modifier);
}

/// The key of `customize_modifier`.
pub fn modifier() -> Modifier {
    MODIFIER.get()
}

/// What a right-click on a module opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// gloof's menu of the module: `Customize Clock`, `Customize Top bar`, `Remove Clock`,
    /// `Add a module`. The module hears nothing of the click.
    ModuleMenu,
    /// The module's own action: its Flyout, an application's menu, a tray icon's, Gloofy's.
    Own,
    /// Nothing: no menu of gloof's opens without the key ([`decide_background`] says so of the
    /// object behind the module).
    Nothing,
}

/// What a right-click with `modifiers` does on a module, `own` when the module has a right-click
/// action of its own, with `chosen` the key of `customize_modifier`.
pub fn decide(chosen: Modifier, modifiers: &gpui::Modifiers, own: bool) -> Outcome {
    if chosen.held(modifiers) {
        Outcome::ModuleMenu
    } else if own {
        Outcome::Own
    } else {
        Outcome::Nothing
    }
}

/// Whether a right-click with `modifiers` on the free background of a Bar or a Dock (or on a module
/// without a right-click of its own, which lets it through) opens the object's menu, `Customize Top
/// bar…`, `Add a module`: only with the key of `customize_modifier`, as on a module.
pub fn decide_background(chosen: Modifier, modifiers: &gpui::Modifiers) -> bool {
    chosen.held(modifiers)
}

/// The click and the window in physical pixels. `at` is the click in screen coordinates (logical),
/// `window` the surface window (logical); `headroom` is the transparent room a Dock keeps past its
/// capsule, away from its `edge`: the editor may sit in it, so it is not part of the rectangle to
/// avoid.
pub fn physical(
    scale: f32,
    at: Point<Pixels>,
    window: Bounds<Pixels>,
    edge: Edge,
    headroom: f32,
) -> ((i32, i32), Avoid) {
    let to_physical = |value: Pixels| (f32::from(value) * scale).round() as i32;
    // A window no thicker than the room it keeps (never a real Dock) is avoided whole.
    let thickness = if edge.lateral() {
        window.size.width
    } else {
        window.size.height
    };
    let room = if px(headroom) < thickness {
        px(headroom.max(0.))
    } else {
        px(0.)
    };
    let (mut left, mut top) = (window.origin.x, window.origin.y);
    let (mut right, mut bottom) = (left + window.size.width, top + window.size.height);
    match edge {
        Edge::Bottom => top += room,
        Edge::Top => bottom -= room,
        Edge::Right => left += room,
        Edge::Left => right -= room,
    }
    (
        (to_physical(at.x), to_physical(at.y)),
        [
            to_physical(left),
            to_physical(top),
            to_physical(right),
            to_physical(bottom),
        ],
    )
}

/// Where a right-click at `position` (in the window of the surface) is: its point on the screen
/// (logical), the screen, and the point and the rectangle to avoid in physical pixels.
pub struct Place {
    pub anchor: Point<Pixels>,
    pub screen: Bounds<Pixels>,
    pub at: (i32, i32),
    pub avoid: Avoid,
}

impl Place {
    pub fn of(
        position: Point<Pixels>,
        window: &Window,
        edge: Edge,
        headroom: f32,
        cx: &App,
    ) -> Self {
        let bounds = window.bounds();
        let anchor = bounds.origin + position;
        let screen = window
            .display(cx)
            .map(|display| display.bounds())
            .unwrap_or(bounds);
        let (at, avoid) = physical(
            crate::native::scale_at(anchor),
            anchor,
            bounds,
            edge,
            headroom,
        );
        Self {
            anchor,
            screen,
            at,
            avoid,
        }
    }
}

/// Shows the menu of the background at the right-click `position` (in the window of the surface),
/// on the side of `edge`, when `modifiers` hold the key of `customize_modifier`
/// ([`decide_background`]); nothing otherwise. Sends its action on `commands`, the connection of the
/// popup role made for the surface.
#[allow(clippy::too_many_arguments)]
pub fn open(
    cx: &mut App,
    kind: Kind,
    surface: &str,
    position: Point<Pixels>,
    modifiers: &gpui::Modifiers,
    window: &Window,
    edge: Edge,
    headroom: f32,
    commands: std::sync::mpsc::Sender<Command>,
) {
    if !decide_background(modifier(), modifiers) {
        return;
    }
    let place = Place::of(position, window, edge, headroom, cx);
    let entries = entries(kind, surface, place.at, place.avoid);
    show(cx, kind.owner(surface), place, edge, entries, commands);
}

/// Shows the menu of `module` of `surface` at the right-click `position`.
#[allow(clippy::too_many_arguments)]
pub fn open_module(
    cx: &mut App,
    kind: Kind,
    surface: &str,
    module: &ModuleAt,
    position: Point<Pixels>,
    window: &Window,
    edge: Edge,
    headroom: f32,
    commands: std::sync::mpsc::Sender<Command>,
) {
    let place = Place::of(position, window, edge, headroom, cx);
    let entries = module_entries(kind, surface, module, place.at, place.avoid);
    show(cx, kind.owner(surface), place, edge, entries, commands);
}

fn show(
    cx: &mut App,
    owner: String,
    place: Place,
    edge: Edge,
    entries: Vec<MenuEntry>,
    commands: std::sync::mpsc::Sender<Command>,
) {
    if entries.is_empty() {
        return;
    }
    cx.defer(move |cx| {
        #[cfg(test)]
        if spy::intercept(&owner, &entries) {
            return;
        }
        crate::popup::open_menu(
            cx,
            owner,
            place.anchor,
            edge,
            place.screen,
            entries,
            commands,
        );
    });
}

type RightHandler = Rc<dyn Fn(&MouseDownEvent, &mut Window, &mut App)>;

/// A module that answers the right button, the key of `customize_modifier` held, with its menu: it
/// lays out and paints as its child, and only registers its listener, which reads nothing until a
/// right button goes down on it. The listener hears the click in the capture phase, before any part
/// of the module, and stops it there: a Flyout, an application or an icon of the tray never sees it.
/// A right-click without the key goes on its way, to the module or to the object behind it.
pub struct RightClick {
    child: AnyElement,
    handler: RightHandler,
}

impl RightClick {
    pub fn new(
        child: AnyElement,
        handler: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            child,
            handler: Rc::new(handler),
        }
    }
}

impl IntoElement for RightClick {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl gpui::Element for RightClick {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let handler = self.handler.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture
                && event.button == MouseButton::Right
                && bounds.contains(&event.position)
                && decide(modifier(), &event.modifiers, true) == Outcome::ModuleMenu
            {
                cx.stop_propagation();
                handler(event, window, cx);
            }
        });
        self.child.paint(window, cx);
    }
}

/// Tests only: the menus asked for are recorded instead of opened, so that a test can drive the real
/// surface without a popup window showing on the desktop.
#[cfg(test)]
pub(crate) mod spy {
    use std::cell::RefCell;

    use crate::popup::MenuEntry;

    /// The owner and the entries of a menu asked for.
    pub(crate) type Opened = Vec<(String, Vec<MenuEntry>)>;

    thread_local! {
        static OPENED: RefCell<Option<Opened>> = const { RefCell::new(None) };
    }

    /// Starts recording; any menu asked for from now on is kept and not opened.
    pub(crate) fn start() {
        OPENED.with_borrow_mut(|opened| *opened = Some(Vec::new()));
    }

    /// The menus recorded since [`start`]: their owner and entries. Stops recording.
    pub(crate) fn stop() -> Opened {
        OPENED.with_borrow_mut(|opened| opened.take().unwrap_or_default())
    }

    /// Records a menu when recording; `true` when it did (the menu must not open).
    pub(crate) fn intercept(owner: &str, entries: &[MenuEntry]) -> bool {
        OPENED.with_borrow_mut(|opened| match opened {
            Some(opened) => {
                opened.push((owner.to_owned(), entries.to_vec()));
                true
            }
            None => false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size};

    const AVOID: Avoid = [0, 1010, 1920, 1080];

    fn labels(entries: &[MenuEntry]) -> Vec<String> {
        entries
            .iter()
            .map(|entry| match entry {
                MenuEntry::Action { label, .. } => label.clone(),
                MenuEntry::Separator => "—".to_owned(),
                other => format!("{other:?}"),
            })
            .collect()
    }

    fn params(entries: &[MenuEntry], at: usize) -> Value {
        match &entries[at] {
            MenuEntry::Action { commands, .. } => {
                assert_eq!(commands.len(), 1);
                assert_eq!(commands[0].0, "system.open_settings");
                commands[0].1.clone()
            }
            other => panic!("an action expected, got {other:?}"),
        }
    }

    fn objects() -> Vec<Declared> {
        [
            ("bar", "bar", "top"),
            ("dock", "dock", "left"),
            ("dock", "dock-2", "left"),
            ("dock", "main-dock", "bottom"),
        ]
        .into_iter()
        .map(|(a, b, c)| (a.to_owned(), b.to_owned(), c.to_owned(), Some(1)))
        .collect()
    }

    #[test]
    fn the_screen_joins_the_title_when_an_edge_is_taken_on_two_screens() {
        use crate::monitor::Candidate;
        let screens = [
            Candidate {
                device: r"\\.\DISPLAY2".into(),
                physical_id: Some("edid:SECOND".into()),
                primary: false,
            },
            Candidate {
                device: r"\\.\DISPLAY1".into(),
                physical_id: None,
                primary: true,
            },
        ];
        // The main screen is `Screen 1` whatever the order of the list.
        assert_eq!(screen_number("primary", &screens), Some(1));
        assert_eq!(screen_number("edid:SECOND", &screens), Some(2));
        assert_eq!(screen_number(r"\\.\DISPLAY9", &screens), None);
        let objects: Vec<Declared> = [("dock", Some(1)), ("dock-2", Some(2))]
            .into_iter()
            .map(|(name, screen)| ("dock".into(), name.into(), "bottom".into(), screen))
            .collect();
        assert_eq!(
            object_title_among(Kind::Dock, "dock-2", &objects),
            "Bottom dock \u{b7} Screen 2"
        );
    }

    #[test]
    fn an_object_is_called_as_settings_calls_it() {
        let objects = objects();
        assert_eq!(
            object_title_among(Kind::StatusBar, "bar", &objects),
            "Top bar"
        );
        assert_eq!(
            object_title_among(Kind::Dock, "dock", &objects),
            "Left dock"
        );
        assert_eq!(
            object_title_among(Kind::Dock, "dock-2", &objects),
            "Left dock 2"
        );
        assert_eq!(
            object_title_among(Kind::Dock, "main-dock", &objects),
            "main-dock"
        );
        // An object the core did not declare: its own name.
        assert_eq!(object_title_among(Kind::Dock, "dock-9", &objects), "dock-9");
        assert_eq!(object_title_among(Kind::Dock, "dock", &[]), "Dock");
    }

    #[test]
    fn the_routes_point_at_the_page_of_the_object() {
        assert_eq!(
            route(Kind::Dock, "main-dock").as_deref(),
            Some("objects/docks/main-dock/appearance")
        );
        assert_eq!(
            route(Kind::StatusBar, "main-bar_2").as_deref(),
            Some("objects/status-bars/main-bar_2/appearance")
        );
        // A name the route alphabet refuses gives no menu at all.
        for name in ["a b", "x\n", "", "É", "../x", "a;b"] {
            assert_eq!(route(Kind::Dock, name), None, "{name:?}");
            assert!(entries(Kind::Dock, name, (10, 10), AVOID).is_empty());
            let module = ModuleAt::new("cpu", 2, 0);
            assert!(module_entries(Kind::Dock, name, &module, (10, 10), AVOID).is_empty());
        }
        let long = "x".repeat(system::MAX_ROUTE_LEN);
        assert_eq!(route(Kind::StatusBar, &long), None);
    }

    #[test]
    fn the_background_offers_customize_and_add_a_module() {
        let entries = entries(Kind::Dock, "main-dock", (960, 1040), AVOID);
        assert_eq!(labels(&entries), ["Customize main-dock", "Add a module"]);
        assert_eq!(
            params(&entries, 0),
            json!({
                "route": "objects/docks/main-dock/appearance",
                "presentation": "carve",
                "anchor": { "x": 960, "y": 1040 },
                "avoid": [0, 1010, 1920, 1080],
            })
        );
        assert_eq!(
            params(&entries, 1),
            json!({
                "route": "objects/docks/main-dock/modules",
                "action": "add-module",
                "presentation": "carve",
                "anchor": { "x": 960, "y": 1040 },
                "avoid": [0, 1010, 1920, 1080],
            })
        );
    }

    #[test]
    fn a_module_offers_customize_it_and_its_object_then_remove_and_add_a_module() {
        let module = ModuleAt::new("cpu", 2, 1);
        let entries = module_entries(Kind::StatusBar, "bar", &module, (4, 4), [0, 0, 1920, 32]);
        let name = module.label();
        let object = object_title(Kind::StatusBar, "bar");
        assert_eq!(
            labels(&entries),
            [
                format!("Customize {name}"),
                format!("Customize {object}"),
                "—".to_owned(),
                format!("Remove {name}"),
                "Add a module".to_owned(),
            ]
        );
        assert_eq!(
            params(&entries, 0)["route"],
            "objects/status-bars/bar/modules#modules.cpu.end.1"
        );
        assert_eq!(params(&entries, 0).get("action"), None);
        assert_eq!(
            params(&entries, 1)["route"],
            "objects/status-bars/bar/appearance"
        );
        assert_eq!(params(&entries, 1).get("action"), None);
        assert_eq!(params(&entries, 3)["action"], "remove-module");
        assert_eq!(
            params(&entries, 3)["route"],
            "objects/status-bars/bar/modules#modules.cpu.end.1"
        );
        assert_eq!(params(&entries, 4)["action"], "add-module");
        // On a Dock, its own name.
        let docked = module_entries(Kind::Dock, "main-dock", &module, (4, 4), AVOID);
        assert_eq!(
            labels(&docked)[1],
            format!("Customize {}", object_title(Kind::Dock, "main-dock"))
        );
        // A zone that is not one gives only the entries of the object.
        let lost = ModuleAt::new("cpu", 7, 0);
        assert_eq!(
            labels(&module_entries(
                Kind::StatusBar,
                "bar",
                &lost,
                (4, 4),
                [0, 0, 1920, 32]
            )),
            [
                format!("Customize {object}"),
                "—".to_owned(),
                "Add a module".to_owned()
            ]
        );
    }

    #[test]
    fn a_module_is_named_by_its_slot_and_its_registry_label() {
        assert_eq!(
            ModuleAt::of_slot("tray", "1:3"),
            Some(ModuleAt::new("tray", 1, 3))
        );
        assert_eq!(ModuleAt::of_slot("tray", "main"), None);
        // A type the registry does not know is called by its type.
        assert_eq!(ModuleAt::new("my-thing", 0, 0).label(), "My thing");
        assert!(!ModuleAt::new("cpu", 0, 0).label().is_empty());
    }

    /// What the shell sends is what the core reads, whole: nothing is dropped on the way.
    #[test]
    fn the_requests_are_read_whole_by_the_core() {
        let module = ModuleAt::new("datetime", 0, 0);
        for kind in [Kind::Dock, Kind::StatusBar] {
            for params in [
                request(kind, "main", (-1920, 40), [-1920, 0, 0, 32]),
                customize_module_request(kind, "main", &module, (-1920, 40), [-1920, 0, 0, 32]),
                remove_module_request(kind, "main", &module, (-1920, 40), [-1920, 0, 0, 32]),
                add_module_request(kind, "main", (-1920, 40), [-1920, 0, 0, 32]),
            ] {
                let params = params.expect("valid");
                let (read, ignored) = system::OpenSettings::from_params(&params);
                assert!(ignored.is_empty(), "{ignored:?}");
                assert_eq!(read.presentation, Some(system::Presentation::Carve));
                assert_eq!(read.anchor, Some(system::Anchor { x: -1920, y: 40 }));
                assert_eq!(read.avoid, Some([-1920, 0, 0, 32]));
            }
        }
    }

    #[test]
    fn a_request_the_core_would_drop_is_not_sent() {
        // An empty rectangle, one off the virtual desktop, an anchor off it.
        for (anchor, avoid) in [
            ((0, 0), [10, 10, 10, 10]),
            ((0, 0), [20, 0, 10, 10]),
            ((0, 0), [0, 0, system::MAX_COORDINATE + 1, 10]),
            ((system::MAX_COORDINATE + 1, 0), [0, 0, 10, 10]),
            ((0, -system::MAX_COORDINATE - 1), [0, 0, 10, 10]),
        ] {
            assert!(
                request(Kind::Dock, "main", anchor, avoid).is_none(),
                "{anchor:?} {avoid:?}"
            );
            assert!(entries(Kind::Dock, "main", anchor, avoid).is_empty());
        }
    }

    #[test]
    fn the_click_and_the_window_are_told_in_physical_pixels() {
        // A 150 % screen: a bottom Dock window 1280 x 120 logical, at the foot of 1280 x 720.
        let window = Bounds::new(point(px(0.), px(600.)), size(px(1280.), px(120.)));
        let at = point(px(640.), px(690.));
        let (anchor, avoid) = physical(1.5, at, window, Edge::Bottom, 0.);
        assert_eq!(anchor, (960, 1035));
        assert_eq!(avoid, [0, 900, 1920, 1080]);
        // A secondary screen on the left, with a negative origin.
        let window = Bounds::new(point(px(-1280.), px(0.)), size(px(1280.), px(40.)));
        let (anchor, avoid) = physical(1.5, point(px(-1000.), px(10.)), window, Edge::Top, 0.);
        assert_eq!(anchor, (-1500, 15));
        assert_eq!(avoid, [-1920, 0, 0, 60]);
    }

    #[test]
    fn a_dock_does_not_claim_its_headroom() {
        // The window of a bottom Dock keeps 220 px of transparent room above its band of 80.
        let window = Bounds::new(point(px(0.), px(780.)), size(px(1920.), px(300.)));
        let (_, avoid) = physical(1., point(px(960.), px(1050.)), window, Edge::Bottom, 220.);
        assert_eq!(avoid, [0, 1000, 1920, 1080]);
        // The same on each edge: the room is on the side away from the edge.
        let (_, top) = physical(1., point(px(5.), px(5.)), window, Edge::Top, 220.);
        assert_eq!(top, [0, 780, 1920, 860]);
        let tall = Bounds::new(point(px(0.), px(0.)), size(px(300.), px(1080.)));
        let (_, left) = physical(1., point(px(5.), px(5.)), tall, Edge::Left, 220.);
        assert_eq!(left, [0, 0, 80, 1080]);
        let right = Bounds::new(point(px(1620.), px(0.)), size(px(300.), px(1080.)));
        let (_, right) = physical(1., point(px(1900.), px(5.)), right, Edge::Right, 220.);
        assert_eq!(right, [1840, 0, 1920, 1080]);
        // More room than window never turns the rectangle inside out: the window is avoided whole,
        // and the menu is still offered.
        let thin = Bounds::new(point(px(0.), px(0.)), size(px(100.), px(50.)));
        let (_, whole) = physical(1., point(px(5.), px(5.)), thin, Edge::Bottom, 220.);
        assert_eq!(whole, [0, 0, 100, 50]);
        assert_eq!(entries(Kind::Dock, "main", (0, 0), whole).len(), 2);
    }

    /// The key of `customize_modifier` with a right-click opens gloof's menu on every module,
    /// own right-click or not, and on the background; a right-click alone keeps the module's own
    /// action, or does nothing: no menu of gloof's opens without the key. Alt (the tray's inspection)
    /// and the Windows key are never taken for the key.
    #[test]
    fn the_modifier_opens_the_module_menu_on_every_module_and_nothing_else_does() {
        use gpui::Modifiers;
        let held = |shift: bool, control: bool, alt: bool, platform: bool| Modifiers {
            shift,
            control,
            alt,
            platform,
            ..Modifiers::default()
        };
        let none = Modifiers::default();
        let shift = held(true, false, false, false);
        let ctrl = held(false, true, false, false);
        let alt = held(false, false, true, false);
        let shift_alt = held(true, false, true, false);
        let shift_ctrl = held(true, true, false, false);
        let ctrl_win = held(false, true, false, true);
        // A module with a right-click of its own (a Flyout, an application, an icon of the tray, a
        // Gloofy with a right click), and one without (a Clock, a Separator).
        for own in [true, false] {
            let alone = if own { Outcome::Own } else { Outcome::Nothing };
            let cases = [
                (Modifier::Shift, none, alone),
                (Modifier::Shift, shift, Outcome::ModuleMenu),
                (Modifier::Shift, shift_ctrl, Outcome::ModuleMenu),
                (Modifier::Shift, ctrl, alone),
                (Modifier::Shift, alt, alone),
                (Modifier::Shift, shift_alt, alone),
                (Modifier::Ctrl, none, alone),
                (Modifier::Ctrl, ctrl, Outcome::ModuleMenu),
                (Modifier::Ctrl, shift_ctrl, Outcome::ModuleMenu),
                (Modifier::Ctrl, shift, alone),
                (Modifier::Ctrl, alt, alone),
                (Modifier::Ctrl, ctrl_win, alone),
            ];
            for (chosen, modifiers, outcome) in cases {
                assert_eq!(
                    decide(chosen, &modifiers, own),
                    outcome,
                    "{chosen:?} with {modifiers:?}, own {own}"
                );
                // The background, or a module that lets the click through, opens the object's
                // menu exactly when a module would open its own.
                assert_eq!(
                    decide_background(chosen, &modifiers),
                    outcome == Outcome::ModuleMenu,
                    "background: {chosen:?} with {modifiers:?}"
                );
            }
        }
        // The configuration's words; `alt` is not one.
        assert_eq!(Modifier::parse("shift"), Some(Modifier::Shift));
        assert_eq!(Modifier::parse("ctrl"), Some(Modifier::Ctrl));
        assert_eq!(Modifier::parse("alt"), None);
        assert_eq!(Modifier::default(), Modifier::Shift);
    }

    #[test]
    fn each_object_owns_its_own_menu() {
        assert_eq!(Kind::Dock.owner("main"), "dock-background:main");
        assert_eq!(Kind::StatusBar.owner("main"), "bar-background:main");
    }
}
