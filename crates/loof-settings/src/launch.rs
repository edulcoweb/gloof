//! Opening Settings or Carve from the shell (`system.open_settings`: a route, an action, a
//! presentation, an anchor and an object to keep clear).
//!
//! A request reaches this process in one of three ways, and all of them end here:
//!
//! - **at launch**, as the command-line arguments `--carve`, `--route=<route>`, `--action=<action>`,
//!   `--anchor=<x,y>` and `--avoid=<l,t,r,b>` of the process the core starts when no Settings
//!   runs. The window opens at once (full Settings on the page, or Carve hidden then shown next to
//!   the object); what needs the first snapshot (the Docks, the active Theme) waits for it;
//! - **from a second instance**: the process the core starts while Settings runs sends the same
//!   arguments to the running one in a `WM_COPYDATA` (`control`), which switches itself. Carve is
//!   reached this way only: the core does not relay it as an event;
//! - **while running**, as the core's `open_settings` event on the Settings connection (a request
//!   without a presentation). That one and the second instance's message both arrive for a single
//!   gesture; the second is dropped ([`is_repeat`]).
//!
//! The route is data, not a command line. The core has already bounded it and restricted its
//! characters (`loof_ipc::system`); Settings validates it again, on its own input, and reads it
//! with `Route::from_path`. A route, an action, an anchor or a presentation it does not know is
//! ignored with a log line, never an error dialog.
//!
//! What the route lands on is decided by the model's legacy resolver (`route::legacy`): the
//! Objects and Appearance routes are Carve's now (a selection), the others are pages. The
//! `manage-applications` action on a Dock opens that Dock's `Options` in Carve with the "Manage
//! applications" dialog over its column: no page of the Objects is involved.
//!
//! `--open=<path>` is the double click on a shared file: full Settings on the Library tab
//! of the file, which shows what it is and asks before adding it (`library::open_file`).
//!
//! [`entry`] is the pure part: what a request comes down to on the configuration being edited.

use std::cell::RefCell;
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::{Context, Window};
use loof_ipc::system::{Anchor, Avoid, OpenSettings, Presentation, SettingsAction};
use loof_settings_model::carve::{Object, Selection as CarveSelection, config_module_type};
use loof_settings_model::nav::ObjectKind;
use loof_settings_model::objects::{self, Occurrence, Zone};
use loof_settings_model::route::legacy::{self, Landing};
use loof_settings_model::route::{Element, InstanceTab, ObjectTarget, Route};
use serde_json::Value;

use crate::app::Shell;
use crate::frame::{Mode, Placement, Show};
use crate::objects::{instance_route, object_route};

/// The same request, arriving by two paths for one gesture, is run once within this time.
const REPEAT_WINDOW: Duration = Duration::from_millis(1_500);
/// A Carve launch that waits for the first snapshot shows itself anyway after this long (no core).
const REVEAL_FALLBACK: Duration = Duration::from_millis(2_000);

/// What was asked of Settings: how to show, where, and what to open there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Request {
    /// `Some(Carve)`: the compact editor. `None`: full Settings (or whatever the route lands on).
    pub presentation: Option<Presentation>,
    /// Where Carve opens (physical pixels); the pointer's screen without it.
    pub anchor: Option<Anchor>,
    /// A rectangle Carve must not cover.
    pub avoid: Option<Avoid>,
    /// The page (or, for an old one, the selection) to open. `None`: where the window was.
    pub route: Option<Route>,
    pub action: Option<SettingsAction>,
    /// A shared file to show and offer to the library (`--open=<path>`, the double click).
    pub open_file: Option<PathBuf>,
}

/// The argument of a double click on a shared file (`file_types` in the core writes it).
const OPEN_ARGUMENT_PREFIX: &str = "--open=";

/// The file of `--open=`, if it is one Settings opens: an absolute path to a shared file.
fn open_file_of(text: &str, ignored: &mut Vec<String>) -> Option<PathBuf> {
    let path = PathBuf::from(text.trim());
    let fits = path.is_absolute()
        && !text.contains('\n')
        && crate::library::files::opened_tab(&path).is_some();
    if !fits {
        ignored.push(
            "open ignored: it names no .gloof-theme, .gloof-effect or .gloof-setup file".to_owned(),
        );
    }
    fits.then_some(path)
}

impl Request {
    /// The request of a validated [`OpenSettings`]. `None` when nothing is left of it. Returns the
    /// reasons for anything ignored.
    fn of(open: OpenSettings, mut ignored: Vec<String>) -> (Option<Self>, Vec<String>) {
        let route = open.route.and_then(|path| match Route::from_path(&path) {
            Ok(route) => Some(route),
            Err(_) => {
                ignored.push("route ignored: it names no Settings page".to_owned());
                None
            }
        });
        let request = Self {
            presentation: open.presentation,
            anchor: open.anchor,
            avoid: open.avoid,
            // An action alone has no page to act on.
            action: open.action.filter(|_| route.is_some()),
            route,
            open_file: None,
        };
        ((!request.is_empty()).then_some(request), ignored)
    }

    /// The request in the command line of this process. Every argument it does not know is left
    /// to the others (`--uninstall`).
    pub fn from_arguments(arguments: &[OsString]) -> (Option<Self>, Vec<String>) {
        let mut ignored = Vec::new();
        let mut texts = Vec::new();
        for argument in arguments {
            match argument.to_str() {
                Some(text) => texts.push(text),
                None => ignored.push("an argument that is not Unicode was ignored".to_owned()),
            }
        }
        let mut open_file = None;
        texts.retain(|text| match text.strip_prefix(OPEN_ARGUMENT_PREFIX) {
            Some(path) => {
                if open_file.is_some() {
                    ignored.push("a repeated argument was ignored".to_owned());
                } else {
                    open_file = open_file_of(path, &mut ignored);
                }
                false
            }
            None => true,
        });
        let (open, mut dropped) = OpenSettings::from_arguments(texts);
        ignored.append(&mut dropped);
        let (request, ignored) = Self::of(open, ignored);
        let request = match open_file {
            // A file opens full Settings on the Library, whatever else was asked.
            Some(path) => Some(Self {
                open_file: Some(path),
                ..Self::default()
            }),
            None => request,
        };
        (request, ignored)
    }

    /// The request in the payload of the core's `open_settings` event.
    pub fn from_payload(payload: &Value) -> (Option<Self>, Vec<String>) {
        let (open, ignored) = OpenSettings::from_params(payload);
        Self::of(open, ignored)
    }

    /// The request that asks for a mode and nothing else: Carve, or Settings brought forward.
    pub fn for_mode(mode: Mode) -> Self {
        match mode {
            Mode::Compact => Self {
                presentation: Some(Presentation::Carve),
                ..Self::default()
            },
            Mode::Full => Self::default(),
        }
    }

    /// Nothing is asked: neither a presentation nor a page.
    pub fn is_empty(&self) -> bool {
        self.presentation.is_none() && self.route.is_none() && self.open_file.is_none()
    }

    fn to_open(&self) -> OpenSettings {
        OpenSettings {
            route: self.route.as_ref().map(Route::to_path),
            action: self.action,
            presentation: self.presentation,
            anchor: self.anchor,
            avoid: self.avoid,
        }
    }

    /// The request as a second instance sends it to the running one: its command-line arguments,
    /// one per line (no argument contains a line break: the route has a closed alphabet).
    pub fn to_wire(&self) -> String {
        let mut arguments = self.to_open().arguments();
        if let Some(path) = &self.open_file {
            arguments.push(format!("{OPEN_ARGUMENT_PREFIX}{}", path.display()));
        }
        arguments.join("\n")
    }

    /// Reads [`Request::to_wire`]. What is wrong is dropped like on a command line; nothing left is
    /// "bring Settings forward".
    pub fn from_wire(text: &str) -> Self {
        let arguments: Vec<OsString> = text
            .split('\n')
            .filter(|argument| !argument.is_empty())
            .map(OsString::from)
            .collect();
        let (request, ignored) = Self::from_arguments(&arguments);
        log_ignored(&ignored);
        request.unwrap_or_default()
    }

    /// Whether a launch with this request opens Carve rather than full Settings: it asks for it, or
    /// its route is one Carve took over (before any snapshot the active Theme is not known, so a
    /// Theme document route is a page). An action does not change that: "Manage applications" is a
    /// dialog over Carve's column.
    pub fn starts_in_carve(&self) -> bool {
        if self.presentation == Some(Presentation::Carve) {
            return true;
        }
        self.route
            .as_ref()
            .is_some_and(|route| matches!(legacy::resolve(route, None), Landing::Carve(_)))
    }

    /// Where Carve opens for this request.
    pub fn placement(&self) -> Placement {
        Placement {
            anchor: self.anchor,
            avoid: self.avoid,
        }
    }
}

/// The request was made on the desktop: it carries the point of the click.
fn plan_from_desktop(placement: &Placement) -> bool {
    placement.anchor.is_some()
}

/// Logs what a request left out, one line each. Nothing is shown to the user.
pub fn log_ignored(ignored: &[String]) {
    for reason in ignored {
        eprintln!("[loof-settings] open request: {reason}");
    }
}

thread_local! {
    /// The last request that came in while running, and when (UI thread).
    static RECENT: RefCell<Option<(Request, Instant)>> = const { RefCell::new(None) };
}

/// A gesture reaches the running Settings twice (the core's event, and the second instance's
/// message); this tells the second one. Records `request` as the latest.
fn is_repeat(request: &Request) -> bool {
    RECENT.with(|recent| {
        let mut recent = recent.borrow_mut();
        let repeat = recent
            .as_ref()
            .is_some_and(|(last, at)| last == request && at.elapsed() < REPEAT_WINDOW);
        if !repeat {
            *recent = Some((request.clone(), Instant::now()));
        }
        repeat
    })
}

/// An occurrence of a Dock page to select.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    pub name: String,
    pub zone: Zone,
    pub index: usize,
}

/// What a request comes down to on the configuration being edited, for a page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// The page to open.
    pub route: Route,
    /// The occurrence of the Dock's `applications` Module to select on that page.
    pub select: Option<Selection>,
    /// Open the "Manage applications" dialog of that Dock.
    pub manage: bool,
    /// Why part of the request was not done.
    pub notes: Vec<String>,
}

/// What a request does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    /// Full Settings comes forward where it was.
    Front,
    /// Full Settings on a page the editor does not cover.
    Page(Route),
    /// Carve on this selection (`None`: the one it has).
    Carve(Option<CarveSelection>),
    /// The dialog "Manage applications" of a Dock: that Dock's `Options` in Carve, with the dialog
    /// over it (`plan.select` names the Dock and its occurrence, `plan.manage` is true).
    Manage(Plan),
}

/// What `request` does on `config`, and why part of it was not done. `active_theme` is the Theme
/// document Carve's `Look` edits (it tells a Theme route that is Carve's from a Library sheet).
///
/// - no route: Carve asked for is Carve where it was; anything else brings Settings forward;
/// - a route lands where the legacy resolver says ([`legacy`]): Carve on a selection, or a page.
///   An object that does not exist falls back to the list of its kind;
/// - `manage-applications` is honoured only on a Dock whose composition holds an `applications`
///   Module that lists pinned items: it is [`Entry::Manage`] then. Anywhere else the action is
///   dropped and the route is resolved as if it were alone.
pub fn entry(
    request: &Request,
    config: &Value,
    active_theme: Option<&str>,
) -> (Entry, Vec<String>) {
    if request.route.is_none() {
        let entry = if request.presentation.is_some() {
            Entry::Carve(None)
        } else {
            Entry::Front
        };
        return (entry, Vec::new());
    }
    let mut plan = plan(request, config);
    let notes = std::mem::take(&mut plan.notes);
    if plan.select.is_some() && plan.manage {
        return (Entry::Manage(plan), notes);
    }
    let entry = match legacy::resolve(&plan.route, active_theme) {
        Landing::Carve(selection) => {
            let selection = module_of_route(selection, plan.route.node(), config);
            // An object designated on the desktop (`Customize …`: the request carries the point of
            // the click) opens for this object only; from anywhere else, for all of its kind.
            Entry::Carve(Some(if request.anchor.is_some() {
                selection.designated()
            } else {
                selection
            }))
        }
        Landing::Page(route) => Entry::Page(route),
    };
    (entry, notes)
}

/// What the right-click menu of the desktop asks once the page of the object is open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FollowUp {
    /// `Remove Clock`: the module leaves its object, as the editor's own `Remove` does (live, with a
    /// toast that offers `Undo`). The page shown is its object's.
    Remove {
        object: CarveSelection,
        module: Object,
    },
    /// `Add a module`: the `Add a module` sheet of the object, over its page.
    Add(Object),
}

/// The [`FollowUp`] of `request`, whose entry is `entry`. `None` for any other request, for a
/// `remove-module` whose route does not name a module the object holds (it was removed meanwhile:
/// nothing is removed by guess), and for an entry that is not a page of an object.
pub fn follow_up(request: &Request, entry: &Entry) -> Option<FollowUp> {
    let Entry::Carve(Some(selection)) = entry else {
        return None;
    };
    let instance = match selection.object() {
        Object::Instance { kind, name }
        | Object::Module {
            kind,
            instance: name,
            ..
        } => Object::instance(*kind, name.clone()),
        _ => return None,
    };
    // The page of the object, under the scope the entry chose (this object, from the desktop).
    let page = CarveSelection::new(instance.clone())
        .with_face(selection.face())
        .with_scope(selection.scope());
    match request.action? {
        SettingsAction::RemoveModule => {
            let module @ Object::Module { zone, index, .. } = selection.object().clone() else {
                return None;
            };
            // Only the module at the place the click named: never another of its type by guess.
            let named = request
                .route
                .as_ref()
                .and_then(Route::node)
                .and_then(loof_ipc::system::parse_module_route_node)
                .and_then(|node| node.place);
            if named != Some((zone.key(), index)) {
                return None;
            }
            Some(FollowUp::Remove {
                object: page,
                module,
            })
        }
        SettingsAction::AddModule => Some(FollowUp::Add(instance)),
        SettingsAction::ManageApplications => None,
    }
}

/// An old page of an object that names a Module (`objects/status-bars/main/modules#modules.weather`,
/// what `Set location` of the Weather Flyout sends): Carve goes to that Module, its first place in the
/// object, not to the object. Without one, the selection stays.
fn module_of_route(
    selection: CarveSelection,
    node: Option<&str>,
    config: &Value,
) -> CarveSelection {
    let Object::Instance { kind, name } = selection.object() else {
        return selection;
    };
    let Some(module) = node.and_then(loof_ipc::system::parse_module_route_node) else {
        return selection;
    };
    let wanted = config_module_type(module.segment);
    // The place the right-click named, if the module is still there; otherwise the first
    // place of its type.
    let place = module.place.and_then(|(zone, index)| {
        let zone = Zone::ALL
            .into_iter()
            .find(|candidate| candidate.key() == zone)?;
        objects::occurrences(config, *kind, name, zone)
            .into_iter()
            .find(|occurrence| occurrence.index == index && occurrence.module_type == wanted)
            .map(|occurrence| (zone, occurrence))
    });
    if let Some((zone, occurrence)) = place {
        return CarveSelection::new(Object::module(
            *kind,
            name.clone(),
            zone,
            occurrence.index,
            occurrence.module_type,
        ))
        .with_face(selection.face());
    }
    for zone in Zone::ALL {
        for occurrence in objects::occurrences(config, *kind, name, zone) {
            if occurrence.module_type == wanted {
                return CarveSelection::new(Object::module(
                    *kind,
                    name.clone(),
                    zone,
                    occurrence.index,
                    occurrence.module_type,
                ))
                .with_face(selection.face());
            }
        }
    }
    selection
}

/// Whether the `applications` Module `occurrence` has pinned items to manage: it does unless it
/// lists running applications only (the inspector offers the dialog on the same condition). The
/// list falls back to the Module defaults, then to the registry default (`all`).
fn lists_pinned(config: &Value, occurrence: &Occurrence) -> bool {
    occurrence
        .options
        .get("show")
        .and_then(Value::as_str)
        .or_else(|| {
            config
                .pointer("/defaults/modules/applications/show")
                .and_then(Value::as_str)
        })
        .unwrap_or("all")
        != "running"
}

/// The occurrence of the Dock `name` to select for "Manage applications": the first
/// `applications` Module, in zone order, that lists pinned items; failing that, the first one.
/// `None` when the composition holds no `applications` Module. The flag tells whether the dialog
/// is offered for it.
fn applications_occurrence(config: &Value, name: &str) -> Option<(Selection, bool)> {
    let mut first = None;
    for zone in Zone::ALL {
        for occurrence in objects::occurrences(config, ObjectKind::Dock, name, zone) {
            if occurrence.module_type != "applications" {
                continue;
            }
            let selection = Selection {
                name: name.to_owned(),
                zone,
                index: occurrence.index,
            };
            if lists_pinned(config, &occurrence) {
                return Some((selection, true));
            }
            first.get_or_insert((selection, false));
        }
    }
    first
}

/// The page of `request` on `config`, before the legacy resolver ([`entry`] applies it):
///
/// - the page is opened; an object that does not exist falls back to the list of its kind;
/// - `manage-applications` is honoured only on a Dock whose composition holds an `applications`
///   Module. The page is then the Modules view of that Dock, the occurrence is selected, and the
///   dialog opens (unless that Module lists running applications only, which has nothing to
///   manage: it is selected all the same). Anywhere else the action is dropped and the page is
///   still opened.
pub fn plan(request: &Request, config: &Value) -> Plan {
    let route = request
        .route
        .clone()
        .unwrap_or_else(|| Route::new(Element::Overview));
    let mut plan = Plan {
        route,
        select: None,
        manage: false,
        notes: Vec::new(),
    };
    let instance = match plan.route.element() {
        Element::StatusBars(Some(ObjectTarget::Instance { name, .. })) => {
            Some((ObjectKind::StatusBar, name.clone()))
        }
        Element::Docks(Some(ObjectTarget::Instance { name, .. })) => {
            Some((ObjectKind::Dock, name.clone()))
        }
        _ => None,
    };
    if let Some((kind, name)) = &instance
        && objects::find_instance(config, *kind, name).is_none()
    {
        plan.notes.push(format!(
            "there is no {} named \"{name}\": the list is opened",
            kind.singular()
        ));
        plan.route = object_route(*kind, None);
        return plan;
    }
    match (request.action, instance) {
        (None, _) => {}
        (Some(SettingsAction::ManageApplications), Some((ObjectKind::Dock, name))) => {
            match applications_occurrence(config, &name) {
                Some((selection, offered)) => {
                    plan.route = instance_route(ObjectKind::Dock, &name, InstanceTab::Modules);
                    plan.select = Some(selection);
                    plan.manage = offered;
                    if !offered {
                        plan.notes.push(
                            "the applications Module lists running applications only: nothing to manage"
                                .to_owned(),
                        );
                    }
                }
                None => plan
                    .notes
                    .push("this Dock has no applications Module: no dialog to open".to_owned()),
            }
        }
        // The right-click menu of the desktop: what to do is the [`follow_up`] of the entry.
        (Some(SettingsAction::RemoveModule | SettingsAction::AddModule), Some(_)) => {}
        (Some(SettingsAction::ManageApplications), _) => plan
            .notes
            .push("manage-applications needs the page of a Dock: it was ignored".to_owned()),
        (Some(action), None) => plan.notes.push(format!(
            "{} needs the page of a Bar or a Dock: it was ignored",
            action.slug()
        )),
    }
    plan
}

impl Shell {
    /// The launch of this process: what it was asked, and the mode its window starts in. A route
    /// waits for the first snapshot (the Docks and the active Theme are not known before). Carve
    /// starts hidden and shows itself next to the object it was asked from; with a route it shows
    /// itself when the route is resolved, so the first thing it draws is the selection.
    pub(crate) fn begin_launch(
        &mut self,
        launch: Option<Request>,
        start_mode: Mode,
        cx: &mut Context<Self>,
    ) {
        if let Some(path) = launch
            .as_ref()
            .and_then(|request| request.open_file.clone())
        {
            self.library_offer_file(path, cx);
            return;
        }
        let placement = launch.as_ref().map(Request::placement);
        let waits = launch
            .as_ref()
            .is_some_and(|request| request.route.is_some());
        if let Some(request) = launch {
            // Started on a page: the window opens on it at once, without a "back" to Overview.
            if let Some(route) = request
                .route
                .as_ref()
                .filter(|_| !request.starts_in_carve())
            {
                self.settings.router_mut().replace(route.clone());
            }
            if waits {
                self.pending_request = Some(request);
            }
        }
        if start_mode != Mode::Compact {
            return;
        }
        if !waits {
            self.request_mode_placed(Mode::Compact, Show::Reveal, false, placement, cx);
            return;
        }
        // No core, no snapshot: Carve shows itself all the same.
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REVEAL_FALLBACK).await;
            let _ = this.update(cx, |shell, cx| {
                if shell.pending_request.is_some() && !shell.frame.is_visible() {
                    shell.request_mode_placed(Mode::Compact, Show::Reveal, false, placement, cx);
                }
            });
        })
        .detach();
    }

    /// The core's `open_settings` event (a request without a presentation).
    pub(crate) fn receive_request(&mut self, payload: &Value, cx: &mut Context<Self>) {
        let (request, ignored) = Request::from_payload(payload);
        log_ignored(&ignored);
        if let Some(request) = request {
            self.receive_open(request, cx);
        }
    }

    /// A request that comes in while running (the core's event, or a second instance). Before the
    /// first snapshot a route waits for it; after, it runs at once.
    pub(crate) fn receive_open(&mut self, request: Request, cx: &mut Context<Self>) {
        if is_repeat(&request) {
            return;
        }
        if request.route.is_some() && self.settings.registry().params().is_empty() {
            self.pending_request = Some(request);
        } else {
            self.run_request_soon(request, cx);
        }
    }

    /// Runs `request` once the current update is over: the dialog it may open needs the window,
    /// which a notice handler does not hold.
    pub(crate) fn run_request_soon(&mut self, request: Request, cx: &mut Context<Self>) {
        let handle = self.window;
        cx.spawn(async move |this, cx| {
            let _ = cx.update(|cx| {
                let _ = handle.update(cx, |_, window, cx| {
                    let _ = this.update(cx, |shell, cx| shell.run_request(request, window, cx));
                });
            });
        })
        .detach();
    }

    /// Does `request`: opens Carve on its selection next to the object, or the page in full
    /// Settings, and does the action. The drafts, the history and what is saved stay as they are. A
    /// dialog that wants an answer (closing with unsaved changes) keeps the window:
    /// the request is dropped, the window is already in front.
    pub(crate) fn run_request(
        &mut self,
        request: Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.close_prompt.is_some() {
            eprintln!("[loof-settings] open request: ignored, a dialog is waiting for an answer");
            return;
        }
        // What was open over the previous page goes, like Escape would; a label being typed in
        // the dialog is sent first (`obj_close_manage`).
        self.close_goto(window, cx);
        self.close_changes(window, cx);
        if self.objects.manage.is_some() {
            self.obj_close_manage(window, cx);
        }
        if let Some(path) = request.open_file {
            self.library_offer_file(path, cx);
            self.request_mode(Mode::Full, self.reveal(), true, cx);
            cx.notify();
            return;
        }
        let (entry, notes) = entry(
            &request,
            self.settings.config().draft(),
            self.settings.active_theme_id(),
        );
        log_ignored(&notes);
        let follow = follow_up(&request, &entry);
        match entry {
            Entry::Front => self.request_mode(Mode::Full, self.reveal(), true, cx),
            Entry::Carve(selection) => {
                // `Remove Clock` shows the page of the object the module leaves.
                let selection = match &follow {
                    Some(FollowUp::Remove { object, .. }) => Some(object.clone()),
                    _ => selection,
                };
                self.enter_carve(selection, request.placement(), window, cx);
                match follow {
                    Some(FollowUp::Remove { module, .. }) => self.opt_remove_now(module, cx),
                    Some(FollowUp::Add(object)) => self.open_add_on_entry(object, window, cx),
                    None => {}
                }
                // An old Theme route to a setting no object holds: the whole Theme, at the root.
                let active = self.settings.active_theme_id().map(str::to_owned);
                if let Some(node) = request
                    .route
                    .as_ref()
                    .and_then(|route| legacy::every_node(route, active.as_deref()))
                {
                    self.look_open_node(node, cx);
                }
            }
            Entry::Page(route) => {
                self.navigate(route, cx);
                self.request_mode(Mode::Full, self.reveal(), true, cx);
            }
            Entry::Manage(plan) => self.manage_in_carve(plan, request.placement(), window, cx),
        }
        cx.notify();
    }

    /// "Manage applications": Carve on the `Options` of the Dock with the dialog over its column,
    /// next to the object the request names. The dialog is the one of `Manage applications` in
    /// Carve (`opt_manage`); the occurrence of the plan is only what made it offered. From full
    /// Settings the dialog waits for the switch ([`crate::mode`]): it does not outlive one.
    fn manage_in_carve(
        &mut self,
        plan: Plan,
        placement: Placement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Selection { name, .. }) = plan.select else {
            return;
        };
        let dock = Object::instance(ObjectKind::Dock, name.clone());
        // Asked from the Dock on the desktop: its page, for this Dock only.
        let selection = CarveSelection::new(dock);
        self.carve.select(if plan_from_desktop(&placement) {
            selection.designated()
        } else {
            selection
        });
        if self.on_carve_page() {
            window.focus(&self.root_focus);
            self.obj_open_manage(&name, window, cx);
        } else {
            self.objects.manage_pending = Some(name);
        }
        self.request_mode_placed(Mode::Compact, self.reveal(), false, Some(placement), cx);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use loof_settings_model::carve::Face;
    use loof_settings_model::options::Scope;

    const ROUTE: &str = "objects/docks/main-dock/modules";

    fn route(path: &str) -> Route {
        Route::from_path(path).expect("a route")
    }

    fn config() -> Value {
        json!({
            "defaults": { "modules": { "applications": { "show": "all" } } },
            "surface": [
                { "type": "bar", "name": "top", "start": ["applications"] },
                { "type": "dock", "name": "main-dock",
                  "start": ["start"],
                  "center": ["applications", "separator"],
                  "end": [{ "type": "applications", "show": "pinned" }] },
                { "type": "dock", "name": "running-dock",
                  "center": [{ "type": "applications", "show": "running" }, "systray"] },
                { "type": "dock", "name": "bare-dock", "center": ["start", "systray"] },
                { "type": "dock", "name": "empty-dock" }
            ]
        })
    }

    #[test]
    fn a_route_that_names_a_module_lands_on_that_module() {
        let request = open("objects/status-bars/top/modules#modules.applications", None);
        let (landing, _) = entry(&request, &config(), None);
        let Entry::Carve(Some(selection)) = landing else {
            panic!("the route lands in Carve");
        };
        assert_eq!(
            selection.object(),
            &Object::module(ObjectKind::StatusBar, "top", Zone::Start, 0, "applications")
        );
        // The page of the module, in its Bar: a placed module is the module in its object.
        assert_eq!(selection.face(), Face::Look);
        assert_eq!(selection.scope(), Scope::Here);
        // A Module the object does not hold: the object itself.
        let request = open("objects/status-bars/top/modules#modules.weather", None);
        let (landing, _) = entry(&request, &config(), None);
        let Entry::Carve(Some(selection)) = landing else {
            panic!("the route lands in Carve");
        };
        assert_eq!(
            selection.object(),
            &Object::instance(ObjectKind::StatusBar, "top")
        );
    }

    fn open(route: &str, action: Option<SettingsAction>) -> Request {
        Request {
            route: Some(self::route(route)),
            action,
            ..Request::default()
        }
    }

    const MANAGE: Option<SettingsAction> = Some(SettingsAction::ManageApplications);

    // -- Reading a request ----------------------------------------------------------------

    #[test]
    fn the_command_line_gives_a_route_and_an_action() {
        let arguments = [
            OsString::from(format!("--route={ROUTE}")),
            OsString::from("--action=manage-applications"),
        ];
        let (request, ignored) = Request::from_arguments(&arguments);
        assert!(ignored.is_empty(), "{ignored:?}");
        let request = request.expect("a request");
        assert_eq!(
            request.route,
            Some(instance_route(
                ObjectKind::Dock,
                "main-dock",
                InstanceTab::Modules
            ))
        );
        assert_eq!(request.action, MANAGE);
    }

    #[test]
    fn no_argument_is_no_request() {
        assert_eq!(Request::from_arguments(&[]), (None, Vec::new()));
        // Another mode's arguments are not Settings'.
        let (request, ignored) = Request::from_arguments(&[OsString::from("--uninstall")]);
        assert_eq!((request, ignored), (None, Vec::new()));
    }

    #[test]
    fn a_route_that_names_no_page_is_ignored_with_its_action() {
        for path in [
            "nowhere",
            "objects/docks/a/b/c",
            "library/files",
            "objects//docks",
        ] {
            let (request, ignored) = Request::from_arguments(&[
                OsString::from(format!("--route={path}")),
                OsString::from("--action=manage-applications"),
            ]);
            assert_eq!(request, None, "{path}");
            assert!(!ignored.is_empty(), "{path}");
        }
    }

    #[test]
    fn a_route_outside_the_alphabet_is_ignored() {
        for path in [
            "overview&calc",
            "objects/docks/x y",
            "-overview",
            "Overview",
        ] {
            let (request, ignored) =
                Request::from_arguments(&[OsString::from(format!("--route={path}"))]);
            assert_eq!(request, None, "{path}");
            assert_eq!(ignored.len(), 1, "{path}");
        }
        let long = format!("--route={}", "a".repeat(500));
        assert_eq!(Request::from_arguments(&[OsString::from(long)]).0, None);
    }

    #[test]
    fn an_unknown_action_leaves_the_page() {
        let (request, ignored) = Request::from_arguments(&[
            OsString::from(format!("--route={ROUTE}")),
            OsString::from("--action=format-disk"),
        ]);
        let request = request.expect("the page is kept");
        assert_eq!(request.action, None);
        assert_eq!(ignored.len(), 1);
    }

    #[test]
    fn the_event_payload_reads_like_the_command_line() {
        let (request, ignored) =
            Request::from_payload(&json!({ "route": ROUTE, "action": "manage-applications" }));
        assert!(ignored.is_empty());
        assert_eq!(request, Some(open(ROUTE, MANAGE)));
        // The payload is the core's, but it is checked all the same.
        let (request, ignored) = Request::from_payload(&json!({ "route": "../../x" }));
        assert_eq!((request, ignored.len()), (None, 1));
        assert_eq!(Request::from_payload(&json!({})).0, None);
    }

    // -- What a request comes down to -----------------------------------------------------

    #[test]
    fn a_route_alone_only_navigates() {
        let plan = plan(&open("objects/docks/main-dock", None), &config());
        assert_eq!(plan.route, route("objects/docks/main-dock"));
        assert_eq!(plan.select, None);
        assert!(!plan.manage);
        assert!(plan.notes.is_empty());
        // Pages that are not objects do not look at the configuration.
        let plan = super::plan(&open("appearance/theme", None), &config());
        assert_eq!(plan.route, route("appearance/theme"));
    }

    #[test]
    fn manage_applications_selects_the_module_and_opens_the_dialog() {
        let plan = plan(&open(ROUTE, MANAGE), &config());
        assert_eq!(plan.route, route(ROUTE));
        assert_eq!(
            plan.select,
            Some(Selection {
                name: "main-dock".to_owned(),
                zone: Zone::Center,
                index: 0
            })
        );
        assert!(plan.manage);
        assert!(plan.notes.is_empty());
    }

    #[test]
    fn manage_applications_lands_on_the_modules_view_whatever_the_route_says() {
        for path in [
            "objects/docks/main-dock",
            "objects/docks/main-dock/appearance",
            "objects/docks/main-dock/modules",
        ] {
            assert_eq!(plan(&open(path, MANAGE), &config()).route, route(ROUTE));
        }
    }

    #[test]
    fn the_first_applications_module_that_lists_pinned_items_is_chosen() {
        let mut config = config();
        config["surface"][1]["start"] = json!([{ "type": "applications", "show": "running" }]);
        let plan = plan(&open(ROUTE, MANAGE), &config);
        // Left lists running ones only: the next one in zone order has pinned items.
        assert_eq!(
            plan.select.map(|s| (s.zone, s.index)),
            Some((Zone::Center, 0))
        );
        assert!(plan.manage);
    }

    #[test]
    fn module_defaults_decide_when_the_occurrence_is_silent() {
        let mut config = config();
        config["defaults"]["modules"]["applications"]["show"] = json!("running");
        let plan = plan(&open("objects/docks/main-dock/modules", MANAGE), &config);
        // The centre one inherits "running"; the end one says "pinned".
        assert_eq!(plan.select.map(|s| (s.zone, s.index)), Some((Zone::End, 0)));
        assert!(plan.manage);
    }

    #[test]
    fn a_dock_that_lists_running_applications_only_selects_without_the_dialog() {
        let plan = plan(
            &open("objects/docks/running-dock/modules", MANAGE),
            &config(),
        );
        assert_eq!(
            plan.select.map(|s| (s.zone, s.index)),
            Some((Zone::Center, 0))
        );
        assert!(!plan.manage);
        assert_eq!(plan.notes.len(), 1);
    }

    #[test]
    fn a_dock_without_an_applications_module_just_navigates() {
        for name in ["bare-dock", "empty-dock"] {
            let path = format!("objects/docks/{name}/modules");
            let plan = plan(&open(&path, MANAGE), &config());
            assert_eq!(plan.route, route(&path), "{name}");
            assert_eq!(plan.select, None, "{name}");
            assert!(!plan.manage, "{name}");
            assert_eq!(plan.notes.len(), 1, "{name}");
        }
    }

    #[test]
    fn the_action_is_for_a_dock_page_only() {
        // A Status bar holds an applications Module too, but the dialog is a Dock's.
        for path in [
            "objects/status-bars/top/modules",
            "objects/docks",
            "objects/docks/*",
            "advanced",
            "updates",
            "overview",
        ] {
            let plan = plan(&open(path, MANAGE), &config());
            assert_eq!(plan.route, route(path), "{path}");
            assert_eq!(plan.select, None, "{path}");
            assert!(!plan.manage, "{path}");
            assert_eq!(plan.notes.len(), 1, "{path}");
        }
    }

    #[test]
    fn an_object_that_does_not_exist_falls_back_to_its_list() {
        let plan = plan(&open("objects/docks/ghost/modules", MANAGE), &config());
        assert_eq!(plan.route, route("objects/docks"));
        assert_eq!(plan.select, None);
        assert!(!plan.manage);
        assert_eq!(plan.notes.len(), 1);
        let plan = super::plan(&open("objects/status-bars/ghost", None), &config());
        assert_eq!(plan.route, route("objects/status-bars"));
        // A Status bar of the same name as a Dock is not that Dock.
        let plan = super::plan(&open("objects/docks/top/modules", MANAGE), &config());
        assert_eq!(plan.route, route("objects/docks"));
    }

    #[test]
    fn the_plan_reads_the_draft_it_is_given() {
        // Without any configuration (before a snapshot) an object page falls back to the list.
        let plan = plan(&open(ROUTE, MANAGE), &json!({}));
        assert_eq!(plan.route, route("objects/docks"));
    }

    // -- Carve: presentation, anchor, avoid ------------------------------------------------

    fn arguments(texts: &[&str]) -> Vec<OsString> {
        texts.iter().map(OsString::from).collect()
    }

    #[test]
    fn the_command_line_gives_carve_its_place() {
        let (request, ignored) = Request::from_arguments(&arguments(&[
            "--carve",
            "--route=objects/docks/main-dock/appearance",
            "--anchor=960,1010",
            "--avoid=560,960,1360,1040",
        ]));
        assert!(ignored.is_empty(), "{ignored:?}");
        let request = request.expect("a request");
        assert_eq!(request.presentation, Some(Presentation::Carve));
        assert_eq!(request.anchor, Some(Anchor { x: 960, y: 1_010 }));
        assert_eq!(request.avoid, Some([560, 960, 1_360, 1_040]));
        assert_eq!(
            request.route,
            Some(route("objects/docks/main-dock/appearance"))
        );
        assert_eq!(
            request.placement(),
            Placement {
                anchor: request.anchor,
                avoid: request.avoid
            }
        );
        assert!(request.starts_in_carve());
    }

    #[test]
    fn carve_alone_is_a_request_and_a_bad_anchor_only_loses_the_anchor() {
        let (request, ignored) = Request::from_arguments(&arguments(&["--carve"]));
        assert!(ignored.is_empty());
        assert_eq!(request, Some(Request::for_mode(Mode::Compact)));
        let (request, ignored) =
            Request::from_arguments(&arguments(&["--carve", "--anchor=1;2", "--avoid=5,5,1,1"]));
        let request = request.expect("Carve is kept");
        assert_eq!(request.presentation, Some(Presentation::Carve));
        assert_eq!((request.anchor, request.avoid), (None, None));
        assert_eq!(ignored.len(), 2);
        // Without Carve there is nowhere to keep an anchor.
        let (request, ignored) = Request::from_arguments(&arguments(&["--anchor=1,2"]));
        assert_eq!((request, ignored.len()), (None, 1));
    }

    #[test]
    fn a_double_clicked_file_opens_settings_on_it_and_crosses_to_the_running_one() {
        let path = r"C:\Users\a\Downloads\Nord copy.gloof-theme";
        let (request, ignored) =
            Request::from_arguments(&arguments(&[&format!("--open={path}"), "--carve"]));
        assert!(ignored.is_empty(), "{ignored:?}");
        let request = request.expect("a file is a request");
        assert_eq!(
            request.open_file.as_deref(),
            Some(std::path::Path::new(path))
        );
        // A file opens full Settings, whatever else came with it.
        assert_eq!(request.presentation, None);
        assert!(!request.starts_in_carve());
        assert_eq!(Request::from_wire(&request.to_wire()), request);
        // A relative path, a Module or a bare name is not opened.
        for refused in [
            "--open=Nord.gloof-theme",
            r"--open=C:\a\ticker.gloof-module",
            "--open=",
        ] {
            let (request, ignored) = Request::from_arguments(&arguments(&[refused]));
            assert_eq!((request, ignored.len()), (None, 1), "{refused}");
        }
    }

    #[test]
    fn a_bad_route_leaves_carve_in_place() {
        let (request, ignored) =
            Request::from_arguments(&arguments(&["--carve", "--route=nowhere"]));
        assert_eq!(request, Some(Request::for_mode(Mode::Compact)));
        assert_eq!(ignored.len(), 1);
    }

    #[test]
    fn the_request_a_second_instance_sends_reads_back_the_same() {
        for request in [
            Request::default(),
            Request::for_mode(Mode::Compact),
            Request {
                presentation: Some(Presentation::Carve),
                anchor: Some(Anchor { x: -1_900, y: 40 }),
                avoid: Some([-1_920, 0, 0, 48]),
                route: Some(route("objects/docks/main-dock/appearance")),
                action: None,
                open_file: None,
            },
            open(ROUTE, MANAGE),
        ] {
            assert_eq!(Request::from_wire(&request.to_wire()), request);
        }
        // What is not a request is "bring Settings forward".
        assert_eq!(Request::from_wire("--route=../x"), Request::default());
        assert_eq!(Request::from_wire(""), Request::default());
    }

    #[test]
    fn a_launch_opens_carve_for_what_carve_took_over() {
        for path in [
            "objects/docks",
            "objects/docks/main-dock/appearance",
            "objects/launcher",
        ] {
            assert!(open(path, None).starts_in_carve(), "{path}");
        }
        for path in [
            "overview",
            "library/themes",
            "advanced",
            "appearance/theme/gloof",
        ] {
            assert!(!open(path, None).starts_in_carve(), "{path}");
        }
        // The dialog is over Carve's column: the action does not keep the window in Settings.
        assert!(open(ROUTE, MANAGE).starts_in_carve());
        assert!(!open("library/themes", MANAGE).starts_in_carve());
        assert!(!Request::default().starts_in_carve());
    }

    // -- What a request does ----------------------------------------------------------------

    fn does(request: &Request) -> Entry {
        entry(request, &config(), Some("gloof")).0
    }

    fn landing(path: &str) -> CarveSelection {
        match legacy::resolve_path(path, Some("gloof")) {
            Landing::Carve(selection) => selection,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn carve_this_dock_opens_carve_on_its_look() {
        let request = Request {
            presentation: Some(Presentation::Carve),
            anchor: Some(Anchor { x: 900, y: 1_000 }),
            ..open("objects/docks/main-dock/appearance", None)
        };
        let selection = landing("objects/docks/main-dock/appearance");
        assert_eq!(selection.face(), Face::Look);
        // Designated on the desktop: its page writes for this Dock only.
        assert_eq!(
            does(&request),
            Entry::Carve(Some(selection.clone().designated()))
        );
        let Entry::Carve(Some(opened)) = does(&request) else {
            panic!("Carve");
        };
        assert_eq!(opened.scope(), Scope::Here);
        // The same route with no point of a click (a Launcher command, a saved link): all the Docks.
        assert_eq!(
            does(&open("objects/docks/main-dock/appearance", None)),
            Entry::Carve(Some(selection))
        );
    }

    #[test]
    fn an_old_route_opens_carve_without_being_asked_to() {
        // The routes the Launcher commands, the tray and saved links still write.
        assert_eq!(
            does(&open("objects/docks/main-dock/appearance", None)),
            Entry::Carve(Some(landing("objects/docks/main-dock/appearance")))
        );
        assert!(matches!(
            does(&open("objects/docks", None)),
            Entry::Carve(Some(_))
        ));
        // The Modules tab is the page of the Dock.
        assert!(matches!(
            does(&open("objects/docks/main-dock/modules", None)),
            Entry::Carve(Some(selection))
                if selection.object() == &Object::instance(ObjectKind::Dock, "main-dock")
                    && selection.part().is_none()
        ));
        // A page Carve does not edit opens in full Settings.
        assert_eq!(
            does(&open("library/themes", None)),
            Entry::Page(route("library/themes"))
        );
        // A Theme document that is not the active one has its Library sheet.
        assert!(matches!(
            does(&open("appearance/theme/violet", None)),
            Entry::Page(_)
        ));
    }

    #[test]
    fn an_object_that_does_not_exist_opens_the_list_in_carve() {
        let (entry, notes) = entry(
            &open("objects/docks/ghost/appearance", None),
            &config(),
            Some("gloof"),
        );
        assert_eq!(notes.len(), 1);
        assert_eq!(entry, Entry::Carve(Some(landing("objects/docks"))));
    }

    #[test]
    fn no_route_is_carve_where_it_was_or_settings_brought_forward() {
        assert_eq!(does(&Request::for_mode(Mode::Compact)), Entry::Carve(None));
        assert_eq!(does(&Request::default()), Entry::Front);
    }

    #[test]
    fn manage_applications_on_a_dock_is_the_dialog_over_carve() {
        let Entry::Manage(plan) = does(&open(ROUTE, MANAGE)) else {
            panic!("the dialog");
        };
        assert!(plan.manage);
        assert_eq!(
            plan.select.map(|s| (s.name, s.zone, s.index)),
            Some(("main-dock".to_owned(), Zone::Center, 0))
        );
        // A Dock with nothing to manage opens Carve on its page instead.
        for path in [
            "objects/docks/bare-dock/modules",
            "objects/docks/running-dock/modules",
        ] {
            assert!(
                matches!(does(&open(path, MANAGE)), Entry::Carve(Some(s)) if s.object().has_object_page()),
                "{path}"
            );
        }
        // On a Status bar the action is dropped; the route is Carve's.
        let (entry, notes) = entry(
            &open("objects/status-bars/top/modules", MANAGE),
            &config(),
            Some("gloof"),
        );
        assert!(matches!(entry, Entry::Carve(Some(_))));
        assert_eq!(notes.len(), 1);
    }

    /// What the right-click menu of the desktop sends: the route of the object, the place of
    /// the module in its node, the point of the click.
    fn from_desktop(route: &str, action: Option<SettingsAction>) -> Request {
        Request {
            presentation: Some(Presentation::Carve),
            anchor: Some(Anchor { x: 10, y: 1_000 }),
            avoid: Some([0, 980, 1_920, 1_080]),
            ..open(route, action)
        }
    }

    #[test]
    fn customize_a_module_opens_its_page_where_it_stands_for_this_object() {
        // `main-dock` has `applications` twice: the place in the node picks the second one.
        let request = from_desktop(
            "objects/docks/main-dock/modules#modules.applications.end.0",
            None,
        );
        let Entry::Carve(Some(selection)) = does(&request) else {
            panic!("Carve");
        };
        assert_eq!(
            selection.object(),
            &Object::module(ObjectKind::Dock, "main-dock", Zone::End, 0, "applications")
        );
        assert_eq!(selection.scope(), Scope::Here);
        assert_eq!(follow_up(&request, &does(&request)), None);
        // A place that no longer holds the type: its first place.
        let moved = from_desktop(
            "objects/docks/main-dock/modules#modules.applications.start.0",
            None,
        );
        let Entry::Carve(Some(selection)) = does(&moved) else {
            panic!("Carve");
        };
        assert_eq!(
            selection.object(),
            &Object::module(
                ObjectKind::Dock,
                "main-dock",
                Zone::Center,
                0,
                "applications"
            )
        );
    }

    #[test]
    fn remove_a_module_shows_its_object_and_removes_that_module() {
        let request = from_desktop(
            "objects/docks/main-dock/modules#modules.separator.center.1",
            Some(SettingsAction::RemoveModule),
        );
        let (landing, notes) = entry(&request, &config(), Some("gloof"));
        assert!(notes.is_empty(), "{notes:?}");
        let Some(FollowUp::Remove { object, module }) = follow_up(&request, &landing) else {
            panic!("a removal");
        };
        assert_eq!(
            module,
            Object::module(ObjectKind::Dock, "main-dock", Zone::Center, 1, "separator")
        );
        // The page shown is the Dock's, for this Dock only.
        assert_eq!(
            object.object(),
            &Object::instance(ObjectKind::Dock, "main-dock")
        );
        assert_eq!(object.scope(), Scope::Here);
        // A route that names no module the object holds removes nothing.
        let gone = from_desktop(
            "objects/docks/main-dock/modules#modules.weather.end.4",
            Some(SettingsAction::RemoveModule),
        );
        assert_eq!(follow_up(&gone, &does(&gone)), None);
        // Nor another module of the same type than the one at the place named (moved meanwhile).
        let moved = from_desktop(
            "objects/docks/main-dock/modules#modules.applications.end.5",
            Some(SettingsAction::RemoveModule),
        );
        assert!(matches!(does(&moved), Entry::Carve(Some(_))));
        assert_eq!(follow_up(&moved, &does(&moved)), None);
    }

    #[test]
    fn add_a_module_opens_the_sheet_of_the_object() {
        let request = from_desktop(
            "objects/status-bars/top/modules",
            Some(SettingsAction::AddModule),
        );
        let (landing, notes) = entry(&request, &config(), Some("gloof"));
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(
            follow_up(&request, &landing),
            Some(FollowUp::Add(Object::instance(
                ObjectKind::StatusBar,
                "top"
            )))
        );
        // From a module, the sheet of the object it is in.
        let request = from_desktop(
            "objects/status-bars/top/modules#modules.applications.start.0",
            Some(SettingsAction::AddModule),
        );
        assert_eq!(
            follow_up(&request, &does(&request)),
            Some(FollowUp::Add(Object::instance(
                ObjectKind::StatusBar,
                "top"
            )))
        );
        // Without the page of an object the action is dropped.
        let (_, notes) = entry(
            &open("library/themes", Some(SettingsAction::AddModule)),
            &config(),
            None,
        );
        assert_eq!(notes.len(), 1);
    }

    #[test]
    fn the_same_gesture_arriving_twice_runs_once() {
        let request = open(ROUTE, MANAGE);
        assert!(!is_repeat(&request));
        assert!(is_repeat(&request), "the second path of the same gesture");
        assert!(!is_repeat(&open("objects/docks", None)), "another request");
    }
}
