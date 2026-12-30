//! `Add a module` (the sheet in the editor chosen on 20 Nov
//! 2026): one popup over the window, whatever starts it (`Add a module` of the right-click menu of
//! the desktop, the `+` of the `Modules` of a Bar or a Dock, the `+` of `On desktop`). The page
//! under it is not touched: same object, same face, same scroll.
//!
//! - **The list**: `Add a module`, `Search modules`, the modules family by family
//!   ([`module_picker`]), each row its pictogram, its name, one line of help and a `›`. A module
//!   already on the object of the page says so (`On Top bar`) and stays addable; one that object
//!   refuses is greyed with its reason (`Only on a bar`) and does not open. The modules in standby
//!   of the object (of every object on the sheet of none) come first, under `Off`: a click opens
//!   their page, where `Back on the desktop` and `Place` are.
//! - **A click on a row opens the module's detail**: its description, whether it has a popup, then
//!   where it goes: `Where` (the object of the page first, the other Bars and Docks by their names),
//!   `Zone` on a Bar (`End` first; a Dock places after its applications), and `Place on Top bar`,
//!   which adds it at the end of that zone as an unsaved change (the toast and its `Undo`) and opens
//!   its page, for this object only. In the full window the list and the detail stand side by side;
//!   in the column the detail takes the list's place, `All modules` going back.
//! - **Dragging stays**: a row, or `Drag to place` in the detail, pressed and moved 6 px is carried
//!   onto a Bar or a Dock of the desktop ([`Shell::begin_tray_carry`]), the zone, the rank and the
//!   object read under the pointer; letting go places it and opens its page the same way. The full
//!   window folds to the column for the time of the carry, `Select on desktop` on, and comes back
//!   when it ends. A click never carries.
//!
//! The keyboard: the popup opens with the search focused; `Down` leaves it for the first row, the
//! arrows walk the rows (`Up` from the first goes back to the search), `Enter` opens the detail and
//! gives `Place on …` the keyboard, `Enter` there places; `Esc` goes from the detail to the list, then
//! closes; `Tab` stays in the popup. The model decides what is offered and where it lands; this file
//! paints the popup and relays the gestures.

use gpui::{
    AnyElement, Context, FocusHandle, FontWeight, IntoElement, SharedString, Window, deferred, div,
    prelude::*, px, relative, svg,
};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::choice_cards::Choice as KitChoice;
use loof_gpui_kit::ellipsis::Ellipsis;
use loof_gpui_kit::focus::{FocusNext, FocusPrev, focus_ring};
use loof_gpui_kit::icons::{Icon, icon};
use loof_gpui_kit::interaction::{Axis, Step, event_is_activation, step_for_key};
use loof_gpui_kit::roving;
use loof_gpui_kit::scroll_area::ScrollArea;
use loof_gpui_kit::segmented::Segmented;
use loof_gpui_kit::select::Select;
use loof_gpui_kit::text_input::{TextInput, TextInputEvent};
use loof_gpui_kit::tokens::{Tokens, mix_hsla};
use loof_settings_model::SettingsModel;
use loof_settings_model::carve::{Face, Object};
use loof_settings_model::config_schema::ConfigModule;
use loof_settings_model::module_picker::{
    self as module_picker, BAR_ZONE, Destination, Picker, PickerObject, PickerRow, zones_for,
};
use loof_settings_model::nav::{ObjectKind, object_instances};
use loof_settings_model::objects::{self, Zone};
use loof_settings_model::options::{
    AddModules, AddableModule, Scope, add_modules_plan, default_zone,
};

use crate::app::Shell;
use crate::objects::lines::first_sentence;
use crate::objects::modules::filter_catalog;
use crate::pick::PlaceFrom;

/// What the search field says when it is empty.
const SEARCH_PLACEHOLDER: &str = "Search modules";

/// How far the pointer moves with the button down before a row is carried, in logical pixels (the
/// 6 px of every drag of Pick).
const DRAG_THRESHOLD: f32 = 6.;

/// Above this many Bars and Docks, `Where` is a list that drops down rather than segments.
const WHERE_SEGMENTS: usize = 3;

/// Whether the pointer, pressed at `from`, has gone far enough at `at` for the row to be carried.
pub(crate) fn drag_started(from: (f32, f32), at: (f32, f32)) -> bool {
    (at.0 - from.0).hypot(at.1 - from.1) >= DRAG_THRESHOLD
}

/// `Drag to place`: a handle pressed and carried out of the window, what it holds going
/// where it is let go; a click does nothing. A module of `Add a module` and a new Bar or Dock share
/// it; the caller listens to the press and the release.
pub(crate) fn drag_to_place(id: &'static str) -> Button {
    Button::new(id, "Drag to place").icon(Icon::Grip).grab()
}

/// Whether the primary button of the mouse is down now, as the system says it (the window may not
/// have heard it go up while it changed its form).
fn primary_button_down() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SWAPBUTTON};
    // SAFETY: two reads of the system's state, without arguments to keep alive.
    let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
    let button = if swapped { VK_RBUTTON } else { VK_LBUTTON };
    // SAFETY: as above.
    (unsafe { GetAsyncKeyState(i32::from(button.0)) } as u16) & 0x8000 != 0
}

/// The `+ Add` of a head that opens the popup (`On desktop`, the `Modules` of an object): a
/// real button, what it adds in the tooltip.
pub(crate) fn plus(id: &'static str, tooltip: impl Into<SharedString>) -> Button {
    Button::new(id, "Add")
        .small()
        .icon(Icon::Plus)
        .tooltip(tooltip)
}

/// A Place asked of the desktop for something of the sheet (the self-tests drive it; the popup
/// places a new module with `Place on …` and the carry).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Choice {
    /// A module in standby (an [`Object::Module`]): the desktop is asked on which zone it comes back.
    Held(Object),
}

/// A module in standby that the sheet offers.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Held {
    /// The module, as Carve selects it.
    pub(crate) module: Object,
    pub(crate) module_type: String,
    pub(crate) label: String,
    pub(crate) description: Option<String>,
    /// The object it is declared in: `main-dock`.
    pub(crate) object: String,
}

/// What the sheet of an object, or of none, reaches: its modules in standby and, for an object, its
/// plan.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Sheet {
    /// `Add`, or `Add to Dock main`.
    pub(crate) title: String,
    /// The modules a Place can put somewhere, once each, in catalog order.
    pub(crate) modules: Vec<AddableModule>,
    /// The modules in standby of the objects the sheet reaches.
    pub(crate) held: Vec<Held>,
    /// The object's own plan, when the sheet is one object's.
    pub(crate) plan: Option<AddModules>,
}

/// What the search keeps of a [`Sheet`].
pub(crate) struct Kept<'a> {
    pub(crate) modules: Vec<&'a AddableModule>,
    pub(crate) held: Vec<&'a Held>,
}

/// The plan of the object `object` is, or the one a module in it is in: what that object takes, a new
/// module going right after the selected one. `None` for anything else, which is the root's sheet.
pub(crate) fn plan_of(model: &SettingsModel, object: &Object) -> Option<AddModules> {
    let config = model.config().draft();
    let (kind, name, after) = match object {
        Object::Instance { kind, name } => (*kind, name, None),
        Object::Module {
            kind,
            instance,
            zone,
            index,
            ..
        } => (*kind, instance, Some((*zone, *index))),
        _ => return None,
    };
    objects::find_instance(config, kind, name)?;
    Some(add_modules_plan(
        model.config_schema(),
        model.modules(),
        config,
        kind,
        name,
        after,
    ))
}

/// The Bar or the Dock the sheet opened on `object` is about: the instance, or the one a module is in.
fn page_of(object: &Object) -> Option<(ObjectKind, &str)> {
    match object {
        Object::Instance { kind, name } => Some((*kind, name)),
        Object::Module { kind, instance, .. } => Some((*kind, instance)),
        _ => None,
    }
}

impl Sheet {
    /// The sheet opened on `object`.
    pub(crate) fn of(model: &SettingsModel, object: &Object) -> Self {
        let plan = plan_of(model, object);
        let scoped = plan
            .as_ref()
            .map(|plan| (plan.kind, plan.instance.as_str()));
        Self {
            title: plan
                .as_ref()
                .map_or_else(|| "Add".to_owned(), |plan| plan.title.clone()),
            modules: match &plan {
                Some(plan) => plan.entries.clone(),
                None => placeable_modules(model),
            },
            held: held_modules(model, scoped),
            plan,
        }
    }

    /// What the search keeps: the modules, and the modules in standby, whose name, type, help or
    /// object hold every word of `query`, in the order of the sheet.
    pub(crate) fn kept(&self, query: &str) -> Kept<'_> {
        Kept {
            modules: filter_entries(&self.modules, query),
            held: filter_held(&self.held, query),
        }
    }
}

/// The modules of the catalog that at least one object on the desktop takes ([`objects::addable_modules`]),
/// once each, in catalog order: the ones a Place has a zone for. An object the draft has just added is
/// not on the desktop before Save and has no zone to click: what only it takes is left out.
fn placeable_modules(model: &SettingsModel) -> Vec<AddableModule> {
    let config = model.config().draft();
    let new_ones: Vec<String> = model
        .config_changes()
        .into_iter()
        .map(|change| change.path)
        .collect();
    let mut offered: Vec<&str> = Vec::new();
    for kind in [ObjectKind::StatusBar, ObjectKind::Dock] {
        for name in object_instances(config, kind) {
            if new_ones.contains(&format!("surface[{name}]")) {
                continue;
            }
            for module in objects::addable_modules(
                model.config_schema(),
                model.modules(),
                config,
                kind,
                &name,
            ) {
                if !offered.contains(&module.type_name.as_str()) {
                    offered.push(&module.type_name);
                }
            }
        }
    }
    objects::module_types(model.config_schema(), None)
        .into_iter()
        .filter(|module| offered.contains(&module.type_name.as_str()))
        .map(|module| AddableModule {
            module_type: module.type_name.clone(),
            label: module.label.clone(),
            description: module.description.clone(),
            zone: default_zone(ObjectKind::Dock, &module.type_name),
        })
        .collect()
}

/// The modules in standby of `only` (a Dock or a Status bar), else of every object: Status bars first,
/// then Docks, each in configuration order, zone by zone.
fn held_modules(model: &SettingsModel, only: Option<(ObjectKind, &str)>) -> Vec<Held> {
    let config = model.config().draft();
    let mut held = Vec::new();
    for kind in [ObjectKind::StatusBar, ObjectKind::Dock] {
        for name in object_instances(config, kind) {
            if only.is_some_and(|only| only != (kind, name.as_str())) {
                continue;
            }
            for (zone, occurrence) in objects::standby_modules(config, kind, &name) {
                let definition = model
                    .config_schema()
                    .module_definition(&occurrence.module_type);
                held.push(Held {
                    module: Object::module(
                        kind,
                        name.clone(),
                        zone,
                        occurrence.index,
                        occurrence.module_type.clone(),
                    ),
                    label: definition.map_or_else(
                        || occurrence.module_type.clone(),
                        |module| module.label.clone(),
                    ),
                    description: definition.and_then(|module| module.description.clone()),
                    module_type: occurrence.module_type,
                    object: kind.title(&name),
                });
            }
        }
    }
    held
}

/// The addable modules whose name, type or help hold every word of `query`, in catalog order.
pub(crate) fn filter_entries<'a>(
    entries: &'a [AddableModule],
    query: &str,
) -> Vec<&'a AddableModule> {
    let catalog: Vec<ConfigModule> = entries
        .iter()
        .map(|entry| ConfigModule {
            type_name: entry.module_type.clone(),
            label: entry.label.clone(),
            applies_to: String::new(),
            description: entry.description.clone(),
        })
        .collect();
    let refs: Vec<&ConfigModule> = catalog.iter().collect();
    let kept: Vec<String> = filter_catalog(&refs, query)
        .into_iter()
        .map(|module| module.type_name.clone())
        .collect();
    entries
        .iter()
        .filter(|entry| kept.contains(&entry.module_type))
        .collect()
}

/// The modules in standby whose name, type, help or object hold every word of `query`.
pub(crate) fn filter_held<'a>(held: &'a [Held], query: &str) -> Vec<&'a Held> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    held.iter()
        .filter(|entry| {
            let haystack = format!(
                "{} {} {} {}",
                entry.label,
                entry.module_type.replace('_', " "),
                entry.description.as_deref().unwrap_or_default(),
                entry.object
            )
            .to_lowercase();
            words.iter().all(|word| haystack.contains(word.as_str()))
        })
        .collect()
}

/// The identifier of an object among the choices of `Where`.
fn object_id(kind: ObjectKind, name: &str) -> String {
    format!("{}:{name}", kind.type_key())
}

/// What a row of the list does.
#[derive(Clone)]
enum RowAction {
    /// Opens the detail of a new module of this type.
    Detail(String),
    /// Opens the page of a module in standby.
    Held(Object),
}

/// One row of the list, before it is painted.
struct Line {
    id: String,
    module_type: String,
    title: String,
    help: Option<String>,
    /// `On Top bar`, the object of a module in standby, or why it is refused.
    tag: Option<String>,
    /// `None`: refused, greyed, it does not open.
    action: Option<RowAction>,
    /// The detail open is this row's.
    open: bool,
}

/// The chosen place of a detail: the objects of `Where` with their refusals, the one chosen and
/// where on it the module lands.
struct Aim {
    destinations: Vec<(PickerObject, Option<String>)>,
    chosen: Option<(PickerObject, Destination)>,
}

impl Shell {
    /// Opens `Add a module` on `object`, the search emptied and focused, the list on its first row.
    pub(crate) fn opt_open_add(
        &mut self,
        object: Object,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let search = self.opt_search_field(window, cx);
        search.update(cx, |input, cx| input.set_value_at_start("", cx));
        let focus = search.clone();
        window.on_next_frame(move |window, cx| focus.read(cx).focus(window));
        self.opt_ui(cx, |ui| {
            ui.menu = false;
            ui.armed = None;
            ui.rename = None;
            ui.add = Some(object);
            ui.add_detail = None;
            ui.add_to = None;
            ui.add_zone = None;
            ui.add_focus = None;
            ui.add_press = None;
        });
    }

    /// Closes the sheet, and a carry it started.
    pub(crate) fn opt_close_add(&mut self, cx: &mut Context<Self>) {
        self.end_place(cx);
        self.opt_ui(cx, |ui| {
            ui.add = None;
            ui.add_detail = None;
            ui.add_focus = None;
            ui.add_press = None;
        });
    }

    /// `Esc` in the sheet: the detail goes back to the list, the list closes.
    pub(crate) fn add_escape(&mut self, cx: &mut Context<Self>) {
        // A module carried is let go first: the sheet stays as it was.
        if self.carries_from_tray() {
            self.end_place(cx);
            return;
        }
        match self.carve.options.add_detail.take() {
            Some(module_type) => {
                self.carve.options.add_focus = Some((module_type, false));
                cx.notify();
            }
            None => self.opt_close_add(cx),
        }
    }

    /// Opens the detail of `module_type`: the place it proposes, and the keyboard on `Place on …`.
    fn add_open_detail(&mut self, module_type: String, cx: &mut Context<Self>) {
        self.opt_ui(cx, |ui| {
            ui.add_focus = Some((module_type.clone(), true));
            ui.add_detail = Some(module_type);
            ui.add_to = None;
            ui.add_zone = None;
        });
    }

    /// A module in standby of the list: its page, where it is shown again or placed.
    fn add_open_held(&mut self, module: Object, cx: &mut Context<Self>) {
        self.carve_select(module, cx);
        let selection = self.carve.selection_mut();
        selection.set_face(Face::Options);
        selection.set_scope(Scope::Here);
        cx.notify();
    }

    /// What the list offers on the sheet opened on `object`.
    fn add_picker(&self, object: &Object) -> Picker {
        let config = self.settings.config().draft();
        let registry = self.settings.registry();
        let info = &self.objects.info;
        module_picker::picker(
            self.settings.config_schema(),
            self.settings.modules(),
            config,
            page_of(object),
            &|kind, name| objects::instance_title_on(registry, config, kind, name, info),
        )
    }

    /// Where the detail of `module_type` places it: the object chosen (else the page's, else the
    /// first that takes it) and the zone chosen on a Bar (else the end).
    fn add_aim(&self, picker: &Picker, module_type: &str) -> Aim {
        let config = self.settings.config().draft();
        let destinations = picker.destinations(self.settings.config_schema(), config, module_type);
        let takes = |object: &PickerObject| {
            destinations
                .iter()
                .any(|(other, refused)| other == object && refused.is_none())
        };
        let wanted = self.carve.options.add_to.as_ref();
        let chosen = destinations
            .iter()
            .map(|(object, _)| object)
            .find(|object| {
                wanted.is_some_and(|(kind, name)| object.kind == *kind && object.name == *name)
                    && takes(object)
            })
            .or_else(|| {
                destinations
                    .iter()
                    .find(|(_, refused)| refused.is_none())
                    .map(|(object, _)| object)
            })
            .cloned();
        let zone = self.carve.options.add_zone.unwrap_or(BAR_ZONE);
        let chosen = chosen.map(|object| {
            let destination =
                Destination::at_end(config, object.kind, &object.name, zone, &|module_type| {
                    self.obj_module_label(module_type)
                });
            (object, destination)
        });
        Aim {
            destinations,
            chosen,
        }
    }

    /// `Place on …`: the module of the detail goes to the end of the zone chosen, and its page opens.
    fn add_place(&mut self, cx: &mut Context<Self>) {
        let (Some(object), Some(module_type)) = (
            self.carve.options.add.clone(),
            self.carve.options.add_detail.clone(),
        ) else {
            return;
        };
        let picker = self.add_picker(&object);
        let Some((_, destination)) = self.add_aim(&picker, &module_type).chosen else {
            return;
        };
        self.add_place_at_end(&module_type, &destination, cx);
    }

    /// The button went down on a row, or on `Drag to place`: it is carried once the pointer has moved
    /// ([`DRAG_THRESHOLD`]).
    fn add_pressed(&mut self, module_type: String, at: (f32, f32)) {
        self.carve.options.add_press = Some((module_type, at));
    }

    /// The pointer moved over the sheet with a row pressed: past the threshold, the module is carried
    /// to the desktop. The full window folds to the column first ([`Shell::fold_for_carry`]).
    fn add_moved(&mut self, at: (f32, f32), window: &mut Window, cx: &mut Context<Self>) {
        let Some((module_type, from)) = self.carve.options.add_press.clone() else {
            return;
        };
        if self.carries_from_tray() || !drag_started(from, at) {
            return;
        }
        self.carve.options.add_press = None;
        if self.is_extended() && !self.picking.active {
            self.fold_for_carry(module_type, cx);
            return;
        }
        self.add_begin_carry(&module_type, window, cx);
    }

    /// Starts the carry of `module_type` from the sheet open now.
    fn add_begin_carry(
        &mut self,
        module_type: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(object) = self.carve.options.add.clone() else {
            return false;
        };
        let plan = plan_of(&self.settings, &object);
        self.begin_tray_carry(plan.as_ref(), module_type, window, cx)
    }

    /// The column the full window folded into for a carry is there: the carry starts, if the button
    /// is still held and the sheet still open; otherwise the full window comes back.
    pub(crate) fn add_carry_folded(
        &mut self,
        module_type: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.carve.options.add_folded = true;
        if !(primary_button_down() && self.add_begin_carry(module_type, window, cx)) {
            self.add_carry_ended(cx);
        }
    }

    /// A carry from the sheet ended, placed or not: the full window it folded comes back.
    pub(crate) fn add_carry_ended(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.carve.options.add_folded) {
            self.end_select(cx);
        }
    }

    /// The button was let go, wherever: a carried module lands where the pointer stands (the
    /// desktop says where), a row only pressed was a click.
    fn add_let_go(&mut self, cx: &mut Context<Self>) {
        self.carve.options.add_press = None;
        self.release_tray_carry(cx);
    }

    /// The search field of the sheet, created with the first one: `Enter` opens the first row kept
    /// that opens, `Esc` goes back one step.
    fn opt_search_field(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Entity<TextInput> {
        if let Some(search) = self.carve.options.search.clone() {
            return search;
        }
        let search = cx.new(|cx| TextInput::new(cx).with_placeholder(SEARCH_PLACEHOLDER));
        cx.subscribe_in(
            &search,
            window,
            |this, input, event: &TextInputEvent, _, cx| match event {
                TextInputEvent::Changed => cx.notify(),
                TextInputEvent::Submitted => {
                    let query = input.read(cx).value().to_owned();
                    this.add_open_first(&query, cx);
                }
                TextInputEvent::Cancelled => this.add_escape(cx),
            },
        )
        .detach();
        self.carve.options.search = Some(search.clone());
        search
    }

    /// `Enter` in the search: the detail of the first module kept that the object takes.
    fn add_open_first(&mut self, query: &str, cx: &mut Context<Self>) {
        let Some(object) = self.carve.options.add.clone() else {
            return;
        };
        let picker = self.add_picker(&object);
        let first = picker
            .kept(query)
            .into_iter()
            .find(|row| row.refusal.is_none())
            .map(|row| row.module_type.clone());
        if let Some(module_type) = first {
            self.add_open_detail(module_type, cx);
        }
    }

    /// A Place asked of the desktop for a choice of the sheet opened on `from`, or, where it cannot
    /// answer, a module added straight away (a module in standby comes back where it was).
    pub(crate) fn opt_add_choose(
        &mut self,
        from: &Object,
        choice: Choice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Choice::Held(module) = choice;
        let place_from = if plan_of(&self.settings, from).is_some() {
            PlaceFrom::Sheet
        } else {
            PlaceFrom::Everywhere
        };
        if !self.begin_standby_place(&module, place_from, window, cx) {
            self.opt_standby(module, false, cx);
        }
    }

    /// The Place of a module on the zones of the object of `plan` (the demos and the self-tests drive
    /// it), or, where the desktop cannot answer, the module added straight away.
    pub(crate) fn opt_place_module(
        &mut self,
        plan: &AddModules,
        module_type: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.begin_place(plan, module_type, window, cx) {
            self.opt_add_module(plan, module_type, cx);
        }
    }

    /// Adds the module in the draft and selects it, on its `Options`.
    pub(crate) fn opt_add_module(
        &mut self,
        plan: &AddModules,
        module_type: &str,
        cx: &mut Context<Self>,
    ) {
        let mut added = None;
        self.obj_edit_config(|config, _| added = plan.add(config, module_type, None), cx);
        if let Some(object) = added {
            self.carve_select(object, cx);
            self.flash_module(cx);
        }
    }

    /// Puts a new object on an edge of a screen and selects it.
    pub(crate) fn opt_add_object(
        &mut self,
        choices: &loof_settings_model::options::AddObjects,
        kind: ObjectKind,
        monitor: &str,
        edge: loof_settings_model::overview::Edge,
        cx: &mut Context<Self>,
    ) {
        let mut added = None;
        self.obj_edit_config(
            |config, _| added = choices.add(config, kind, monitor, edge),
            cx,
        );
        if let Some(object) = added {
            self.carve_select(object, cx);
        }
    }

    /// The popup, over the whole window: a veil, and on it the head with its `×`, the search, the list
    /// and the detail. `None` unless `Add a module` is open on the selected object.
    pub(crate) fn opt_add_popup(
        &mut self,
        t: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let object = self.carve.options.add.clone()?;
        if object != *self.carve.selection().object() {
            return None;
        }
        let c = &t.colors;
        let compact = !self.is_extended();
        let picker = self.add_picker(&object);
        let search = self.opt_search_field(window, cx);
        let query = search.read(cx).value().to_owned();
        // A detail whose module is gone from the catalog (or refused since) closes.
        let detail = self.carve.options.add_detail.clone().filter(|module_type| {
            picker
                .row(module_type)
                .is_some_and(|row| row.refusal.is_none())
        });
        let held = Sheet::of(&self.settings, &object).held;
        let held = filter_held(&held, &query);
        let kept = picker.kept(&query);

        // The rows, in the order the arrows walk them: the standby first, then family by family.
        let on_no_object = picker.page.is_none();
        let mut lines: Vec<(Option<String>, Line)> = held
            .iter()
            .enumerate()
            .map(|(at, held)| {
                (
                    Some("Off".to_owned()),
                    Line {
                        id: format!("opt-add-standby-{at}"),
                        module_type: held.module_type.clone(),
                        title: held.label.clone(),
                        help: held.description.as_deref().map(first_sentence),
                        tag: on_no_object.then(|| held.object.clone()),
                        action: Some(RowAction::Held(held.module.clone())),
                        open: false,
                    },
                )
            })
            .collect();
        lines.extend(kept.iter().map(|row| {
            (
                Some(row.family.label().to_owned()),
                line_of(row, detail.as_deref()),
            )
        }));

        let modules: Vec<Option<String>> = lines
            .iter()
            .map(|(_, line)| match &line.action {
                Some(RowAction::Detail(module_type)) => Some(module_type.clone()),
                _ => None,
            })
            .collect();
        let enabled: Vec<bool> = lines
            .iter()
            .map(|(_, line)| line.action.is_some())
            .collect();
        let handles = self.opt_row_handles(&enabled, cx);
        let place_focus = self
            .carve
            .options
            .add_place
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        // The keyboard goes where the last gesture sent it, once the frame is drawn.
        if let Some((module_type, to_place)) = self.carve.options.add_focus.take() {
            let target = if to_place {
                Some(place_focus.clone())
            } else {
                modules
                    .iter()
                    .position(|row| row.as_deref() == Some(module_type.as_str()))
                    .and_then(|at| handles.get(at).cloned())
            };
            if let Some(target) = target {
                window.on_next_frame(move |window, _| window.focus(&target));
            }
        }

        let first_enabled = enabled.iter().position(|on| *on);
        let mut body: Vec<AnyElement> = Vec::new();
        let mut caption_now: Option<String> = None;
        for (at, (caption, line)) in lines.into_iter().enumerate() {
            if caption != caption_now {
                if let Some(text) = &caption {
                    body.push(caption_of(t, text));
                }
                caption_now = caption;
            }
            body.push(self.add_row(
                t,
                line,
                RowWalk {
                    at,
                    under_search: Some(at) == first_enabled,
                    handles: &handles,
                    enabled: &enabled,
                    search: &search,
                },
                cx,
            ));
        }
        if kept.is_empty() && held.is_empty() {
            let query = query.trim();
            let text = if query.is_empty() {
                "No module to add.".to_owned()
            } else {
                format!("No module matches \u{201c}{query}\u{201d}.")
            };
            body.push(super::muted_note(t, &text));
        }

        let entity = cx.entity();
        let close = {
            let entity = entity.clone();
            Button::icon_button("opt-add-close", Icon::Close)
                .small()
                .ghost()
                .tooltip("Close")
                .on_click(move |_, cx| entity.update(cx, |shell, cx| shell.opt_close_add(cx)))
        };
        // In the column the detail takes the list's place: `All modules` goes back.
        let detail_alone = compact && detail.is_some();
        let lead: AnyElement = if detail_alone {
            let entity = entity.clone();
            Button::new("opt-add-back", "All modules")
                .small()
                .ghost()
                .icon(Icon::Back)
                .on_click(move |_, cx| entity.update(cx, |shell, cx| shell.add_escape(cx)))
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_w_0()
                .ellipsis()
                .text_size(px(t.typography.label + 2.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c.text_strong)
                .child("Add a module")
                .into_any_element()
        };
        let head = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(px(t.spacing.sm))
            .px(px(t.spacing.lg))
            .pt(px(t.spacing.lg))
            .pb(px(t.spacing.sm))
            .child(lead)
            .child(close);
        let search_box = (!detail_alone).then(|| {
            let handles = handles.clone();
            div()
                .flex_none()
                .px(px(t.spacing.lg))
                .pb(px(t.spacing.sm))
                .on_key_down(move |event, window, cx| {
                    // `Down` leaves the search for the first row under it.
                    if step_for_key(&event.keystroke, Axis::Vertical) == Some(Step::Next)
                        && let Some(first) = first_enabled.and_then(|at| handles.get(at))
                    {
                        window.focus(first);
                        cx.stop_propagation();
                    }
                })
                .child(search.clone())
        });
        let list = ScrollArea::new("opt-add-scroll").flex_1().min_h_0().child(
            div()
                .flex()
                .flex_col()
                .gap(px(t.spacing.xxs))
                .px(px(t.spacing.md))
                .pb(px(t.spacing.md))
                .children(body),
        );
        let detail_view = detail
            .as_deref()
            .and_then(|module_type| picker.row(module_type))
            .map(|row| {
                let aim = self.add_aim(&picker, &row.module_type);
                self.add_detail_view(t, row, aim, &place_focus, cx)
            });
        let content: AnyElement = if compact {
            match detail_view {
                Some(detail) => ScrollArea::new("opt-add-detail-scroll")
                    .flex_1()
                    .min_h_0()
                    .child(detail)
                    .into_any_element(),
                None => list.into_any_element(),
            }
        } else {
            // The full window: the list and the detail side by side.
            let right = match detail_view {
                Some(detail) => detail,
                None => div()
                    .p(px(t.spacing.lg))
                    .text_size(px(t.typography.body))
                    .text_color(c.text_muted)
                    .child("Click a module to see what it shows and where it can go.")
                    .into_any_element(),
            };
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .border_t_1()
                .border_color(c.border_subtle)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .w(relative(0.42))
                        .flex_none()
                        .min_h_0()
                        .pt(px(t.spacing.sm))
                        .border_r_1()
                        .border_color(c.border_subtle)
                        .child(list),
                )
                .child(
                    ScrollArea::new("opt-add-detail-scroll")
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .child(right),
                )
                .into_any_element()
        };

        // `Tab` stays in the popup: a stop that would leave it goes back to the search.
        let panel_focus = self
            .carve
            .options
            .panel
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let (next_in, prev_in) = (panel_focus.clone(), panel_focus.clone());
        let (next_search, prev_search) = (search.clone(), search.clone());
        let (moved, up, up_out) = (entity.clone(), entity.clone(), entity.clone());
        // The panel fills the window, a margin from its edges: the column's whole height, or the page
        // of the full window where the list and the detail stand side by side.
        let panel = div()
            .id("opt-add-panel")
            .track_focus(&panel_focus)
            .occlude()
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .overflow_hidden()
            .border_1()
            .border_color(c.border)
            .rounded(px(t.radii.md))
            .bg(c.overlay)
            .shadow(vec![t.shadows.overlay.clone()])
            .on_action(move |_: &FocusNext, window, cx| {
                window.focus_next();
                if !next_in.contains_focused(window, cx) {
                    next_search.read(cx).focus(window);
                }
                cx.stop_propagation();
            })
            .on_action(move |_: &FocusPrev, window, cx| {
                window.focus_prev();
                if !prev_in.contains_focused(window, cx) {
                    prev_search.read(cx).focus(window);
                }
                cx.stop_propagation();
            })
            // A press in the panel is not one on the veil.
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            // A row pressed and moved is carried to the desktop; letting go lands it.
            .on_mouse_move(move |event, window, cx| {
                if event.pressed_button != Some(gpui::MouseButton::Left) {
                    return;
                }
                let at = (f32::from(event.position.x), f32::from(event.position.y));
                moved.update(cx, |shell, cx| shell.add_moved(at, window, cx));
            })
            .on_mouse_up(gpui::MouseButton::Left, move |_, _, cx| {
                up.update(cx, |shell, cx| shell.add_let_go(cx));
            })
            .on_mouse_up_out(gpui::MouseButton::Left, move |_, _, cx| {
                up_out.update(cx, |shell, cx| shell.add_let_go(cx));
            })
            .child(head)
            .children(search_box)
            .child(content);
        Some(
            deferred(
                div()
                    .id("opt-add-scrim")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .flex()
                    .p(px(if compact { t.spacing.lg } else { t.spacing.xl }))
                    .bg(c.scrim)
                    // A press on the veil closes the popup; the page stays as it was.
                    .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
                        entity.update(cx, |shell, cx| shell.opt_close_add(cx));
                    })
                    .child(panel),
            )
            .with_priority(5)
            .into_any_element(),
        )
    }

    /// The focus handles of the rows of the list, kept from one frame to the next: one stop of `Tab`
    /// (the first row that opens), the others reached with the arrows ([`roving`]).
    fn opt_row_handles(&mut self, enabled: &[bool], cx: &mut Context<Self>) -> Vec<FocusHandle> {
        let rows = &mut self.carve.options.rows;
        while rows.len() < enabled.len() {
            rows.push(cx.focus_handle());
        }
        let first = enabled.iter().position(|on| *on);
        rows.iter()
            .take(enabled.len())
            .enumerate()
            .map(|(at, handle)| handle.clone().tab_index(0).tab_stop(Some(at) == first))
            .collect()
    }

    /// One row of the list: the pictogram, the name and one line of help, what it says of the object
    /// and the `›` that opens it. A refused row is greyed and does nothing.
    fn add_row(&self, t: &Tokens, line: Line, walk: RowWalk, cx: &mut Context<Self>) -> AnyElement {
        let c = &t.colors;
        let entity = cx.entity();
        let RowWalk {
            at,
            under_search,
            handles,
            enabled,
            search,
        } = walk;
        let live = line.action.is_some();
        let pictogram = svg()
            .path(crate::module_art::path(&line.module_type))
            .size(px(t.spacing.xl))
            .flex_none()
            .text_color(mix_hsla(c.accent_text, 72., c.text_muted));
        let texts = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(t.spacing.xxs))
            .child(
                div()
                    .w_full()
                    .ellipsis()
                    .text_size(px(t.typography.small))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.text_strong)
                    .child(SharedString::from(line.title)),
            )
            .children(line.help.map(|help| {
                div()
                    .w_full()
                    .ellipsis()
                    .text_size(px(t.typography.caption))
                    .text_color(c.text_muted)
                    .child(SharedString::from(help))
            }));
        let tag = line.tag.map(|tag| {
            div()
                .flex_none()
                .max_w(relative(0.4))
                .ellipsis()
                .text_size(px(t.typography.caption))
                .text_color(c.text_muted)
                .child(SharedString::from(tag))
        });
        let row = div()
            .id(SharedString::from(line.id))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(t.spacing.md))
            .px(px(t.spacing.sm))
            .py(px(t.spacing.sm))
            .rounded(px(t.radii.md))
            .when(line.open, |row| row.bg(c.control_bg_selected))
            .child(div().when(!live, |art| art.opacity(0.5)).child(pictogram))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when(!live, |texts_box| texts_box.opacity(0.5))
                    .child(texts),
            )
            .children(tag)
            .when(live, |row| {
                row.child(icon(Icon::ChevronRight, px(t.spacing.lg)).text_color(c.text_muted))
            });
        let Some(action) = line.action else {
            return row.into_any_element();
        };
        let act = {
            let (entity, action) = (entity.clone(), action.clone());
            move |cx: &mut gpui::App| {
                let action = action.clone();
                entity.update(cx, |shell, cx| {
                    // The button let go at the end of a carry is not a click on the row.
                    if shell.carries_from_tray() {
                        return;
                    }
                    match action {
                        RowAction::Detail(module_type) => shell.add_open_detail(module_type, cx),
                        RowAction::Held(module) => shell.add_open_held(module, cx),
                    }
                });
            }
        };
        let on_key = act.clone();
        let (handles_here, enabled_here, search) =
            (handles.to_vec(), enabled.to_vec(), search.clone());
        let pressed = match &action {
            RowAction::Detail(module_type) => Some(module_type.clone()),
            RowAction::Held(_) => None,
        };
        focus_ring(
            row.track_focus(&handles[at])
                .cursor_pointer()
                .hover(|row| row.bg(c.raised)),
            t,
        )
        // A row of a new module is carried once pressed and moved; a click opens it.
        .when_some(pressed, |row, module_type| {
            let press = entity.clone();
            row.on_mouse_down(gpui::MouseButton::Left, move |event, _, cx| {
                let at = (f32::from(event.position.x), f32::from(event.position.y));
                let module_type = module_type.clone();
                press.update(cx, |shell, _| shell.add_pressed(module_type, at));
            })
        })
        .on_click(move |event, _, cx| {
            if !event.is_keyboard() {
                act(cx);
            }
        })
        .on_key_down(move |event, window, cx| {
            if event_is_activation(event) {
                on_key(cx);
                cx.stop_propagation();
            } else if under_search
                && step_for_key(&event.keystroke, Axis::Vertical) == Some(Step::Prev)
            {
                search.read(cx).focus(window);
                cx.stop_propagation();
            } else if roving::navigate(
                event,
                Axis::Vertical,
                Some(at),
                &enabled_here,
                &handles_here,
                window,
            )
            .is_some()
            {
                cx.stop_propagation();
            }
        })
        .into_any_element()
    }

    /// The detail of a module: its pictogram and name, what it says of the object, its description,
    /// whether it has a popup, then where it goes and `Place on …`, and `Drag to place`.
    fn add_detail_view(
        &self,
        t: &Tokens,
        row: &PickerRow,
        aim: Aim,
        place_focus: &FocusHandle,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = &t.colors;
        let entity = cx.entity();
        let module_type = row.module_type.clone();
        let head = div()
            .flex()
            .items_center()
            .gap(px(t.spacing.md))
            .child(
                svg()
                    .path(crate::module_art::path(&module_type))
                    .size(px(t.spacing.xxl))
                    .flex_none()
                    .text_color(mix_hsla(c.accent_text, 72., c.text_muted)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(t.typography.title))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.text_strong)
                    .child(SharedString::from(row.label.clone())),
            )
            .children(row.on_text().map(|on| {
                div()
                    .flex_none()
                    .text_size(px(t.typography.caption))
                    .text_color(c.text_muted)
                    .child(SharedString::from(on))
            }));
        let description = row.description.clone().map(|text| {
            div()
                .text_size(px(t.typography.body))
                .text_color(c.text)
                .child(SharedString::from(text))
        });
        let label = |text: &'static str| {
            div()
                .flex_none()
                .text_size(px(t.typography.small))
                .text_color(c.text_muted)
                .child(text)
        };
        let popup = module_picker::popup_text(&module_type).map(|text| {
            div()
                .flex()
                .items_center()
                .gap(px(t.spacing.md))
                .py(px(t.spacing.sm))
                .border_t_1()
                .border_b_1()
                .border_color(c.border_subtle)
                .child(label("Popup"))
                .child(
                    div()
                        .text_size(px(t.typography.body))
                        .text_color(c.text)
                        .child(text),
                )
        });

        // Where: the object of the page first, the others by their names; a refusal greys one.
        let Aim {
            destinations,
            chosen,
        } = aim;
        let chosen_id = chosen
            .as_ref()
            .map(|(object, _)| object_id(object.kind, &object.name));
        let choices: Vec<KitChoice> = destinations
            .iter()
            .map(|(object, refused)| {
                let choice =
                    KitChoice::new(object_id(object.kind, &object.name), object.title.clone());
                match refused {
                    Some(reason) => choice.disabled(true).description(reason.clone()),
                    None => choice,
                }
            })
            .collect();
        let targets: Vec<(String, (ObjectKind, String))> = destinations
            .iter()
            .map(|(object, _)| {
                (
                    object_id(object.kind, &object.name),
                    (object.kind, object.name.clone()),
                )
            })
            .collect();
        let pick_where = {
            let entity = entity.clone();
            move |id: &SharedString, _: &mut Window, cx: &mut gpui::App| {
                let Some((_, target)) = targets.iter().find(|(key, _)| key == id.as_ref()) else {
                    return;
                };
                let target = target.clone();
                entity.update(cx, |shell, cx| {
                    shell.opt_ui(cx, |ui| ui.add_to = Some(target));
                });
            }
        };
        let where_control: AnyElement = if destinations.len() <= WHERE_SEGMENTS {
            let mut control = Segmented::new("opt-add-where")
                .choices(choices)
                .on_select(pick_where);
            if let Some(id) = &chosen_id {
                control = control.selected(id.clone());
            }
            control.into_any_element()
        } else {
            let mut control = Select::new("opt-add-where")
                .fill()
                .choices(choices)
                .on_select(pick_where);
            if let Some(id) = &chosen_id {
                control = control.selected(id.clone());
            }
            div().flex_1().min_w_0().child(control).into_any_element()
        };
        let field = |name: &'static str, control: AnyElement| {
            div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(px(t.spacing.md))
                .child(label(name))
                .child(control)
        };
        let zone_row = chosen.as_ref().and_then(|(object, destination)| {
            let zones = zones_for(object.kind);
            (!zones.is_empty()).then(|| {
                let entity = entity.clone();
                let control = Segmented::new("opt-add-zone")
                    .choices(
                        zones
                            .iter()
                            .map(|zone| KitChoice::new(zone.key(), zone.label())),
                    )
                    .selected(destination.zone.key())
                    .on_select(move |id, _, cx| {
                        let zone = Zone::ALL.into_iter().find(|zone| zone.key() == id.as_ref());
                        entity.update(cx, |shell, cx| shell.opt_ui(cx, |ui| ui.add_zone = zone));
                    });
                field("Zone", control.into_any_element())
            })
        });
        let line = chosen.as_ref().map(|(_, destination)| {
            div()
                .text_size(px(t.typography.small))
                .text_color(c.text_muted)
                .child(SharedString::from(destination.line()))
        });
        let place = {
            let entity = entity.clone();
            let title = chosen
                .as_ref()
                .map_or_else(String::new, |(object, _)| object.title.clone());
            Button::new("opt-add-place", format!("Place on {title}"))
                .primary()
                .disabled(chosen.is_none())
                .focus_handle(place_focus.clone())
                .on_click(move |_, cx| entity.update(cx, |shell, cx| shell.add_place(cx)))
        };
        // `Drag to place`: pressed and moved, the module is carried as a row is; a click does nothing.
        let drag = {
            let press = entity.clone();
            let module_type = module_type.clone();
            div()
                .flex_none()
                .on_mouse_down(gpui::MouseButton::Left, move |event, _, cx| {
                    let at = (f32::from(event.position.x), f32::from(event.position.y));
                    let module_type = module_type.clone();
                    press.update(cx, |shell, _| shell.add_pressed(module_type, at));
                })
                .child(drag_to_place("opt-add-drag"))
        };
        let placing = div()
            .flex()
            .flex_col()
            .gap(px(t.spacing.sm))
            .p(px(t.spacing.md))
            .border_1()
            .border_color(c.border_subtle)
            .rounded(px(t.radii.md))
            .bg(c.raised)
            .child(field("Where", where_control))
            .children(zone_row)
            .children(line)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(t.spacing.sm))
                    .child(place)
                    .child(drag),
            );
        div()
            .flex()
            .flex_col()
            .gap(px(t.spacing.md))
            .p(px(t.spacing.lg))
            .child(head)
            .children(description)
            .children(popup)
            .child(placing)
            .into_any_element()
    }
}

/// The caption of a family of the list (or `Off`).
fn caption_of(t: &Tokens, text: &str) -> AnyElement {
    div()
        .pt(px(t.spacing.sm))
        .pb(px(t.spacing.xxs))
        .px(px(t.spacing.sm))
        .text_size(px(t.typography.small))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.colors.text_muted)
        .child(SharedString::from(text.to_owned()))
        .into_any_element()
}

/// The line of a module of the list: its tag says it is on the object, or why it is refused.
fn line_of(row: &PickerRow, detail: Option<&str>) -> Line {
    Line {
        id: format!("opt-add-{}", row.module_type),
        module_type: row.module_type.clone(),
        title: row.label.clone(),
        help: row.description.as_deref().map(first_sentence),
        tag: row.refusal.clone().or_else(|| row.on_text()),
        action: row
            .refusal
            .is_none()
            .then(|| RowAction::Detail(row.module_type.clone())),
        open: detail == Some(row.module_type.as_str()),
    }
}

/// Where a row stands in the tour of the arrows.
struct RowWalk<'a> {
    at: usize,
    /// The first row under the search field: `Up` goes back to it.
    under_search: bool,
    handles: &'a [FocusHandle],
    enabled: &'a [bool],
    search: &'a gpui::Entity<TextInput>,
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn entry(module_type: &str, label: &str, help: &str) -> AddableModule {
        AddableModule {
            module_type: module_type.to_owned(),
            label: label.to_owned(),
            description: Some(help.to_owned()),
            zone: Zone::Center,
        }
    }

    fn model_with(config: Value) -> SettingsModel {
        let mut model = SettingsModel::new();
        model
            .adopt_snapshot(&loof_settings_model::Snapshot {
                revision: "r".into(),
                config,
                registry: loof_registry::Registry.to_json(),
                appearance: json!({ "available": false }),
                effects: json!({ "available": false }),
            })
            .expect("the snapshot");
        model
    }

    /// A Status bar with a module in standby, a Dock with its applications and another in standby.
    fn desktop() -> Value {
        json!({ "surface": [
            { "type": "bar", "name": "top", "monitor": "1",
              "start": [{ "type": "cpu", "enabled": false }], "center": ["active_window"], "end": [] },
            { "type": "dock", "name": "main-dock", "monitor": "1",
              "start": [], "center": ["applications", { "type": "weather", "enabled": false }],
              "end": [] },
            { "type": "dock", "name": "second", "monitor": "2", "start": [], "center": [], "end": [] }
        ]})
    }

    fn types(entries: &[&AddableModule]) -> Vec<String> {
        entries
            .iter()
            .map(|entry| entry.module_type.clone())
            .collect()
    }

    #[test]
    fn the_search_filters_the_offered_modules_by_name_type_and_help() {
        let entries = [
            entry(
                "system_menu",
                "System menu",
                "Popup for lock and power actions.",
            ),
            entry("systray", "Tray", "Native notification-area icons."),
            entry("datetime", "Date & time", "Local date and time."),
        ];
        let names = |query: &str| -> Vec<&str> {
            filter_entries(&entries, query)
                .into_iter()
                .map(|entry| entry.module_type.as_str())
                .collect()
        };
        assert_eq!(names(""), ["system_menu", "systray", "datetime"]);
        assert_eq!(names("sys"), ["system_menu", "systray"]);
        assert_eq!(names("date local"), ["datetime"]);
        assert!(names("weather").is_empty());
    }

    #[test]
    fn the_modules_page_offers_the_modules_once_and_the_standby_of_every_object() {
        // A Bar or a Dock is added from the `+` of its section of the column, never here.
        let model = model_with(desktop());
        let sheet = Sheet::of(&model, &Object::Modules);
        assert_eq!(sheet.title, "Add");
        assert!(sheet.plan.is_none());
        // Each module once, however many objects take it.
        let all = types(&sheet.kept("").modules);
        let mut once = all.clone();
        once.sort();
        once.dedup();
        assert_eq!(all.len(), once.len());
        assert!(all.contains(&"separator".to_owned()));
        // The first Dock has its applications already; the second one takes them: offered.
        assert!(all.contains(&"applications".to_owned()));
        // The standby of every object, the object's name with it, Status bars first.
        let held: Vec<(&str, &str)> = sheet
            .held
            .iter()
            .map(|held| (held.module_type.as_str(), held.object.as_str()))
            .collect();
        assert_eq!(held, [("cpu", "Bar top"), ("weather", "main-dock")]);
        assert_eq!(
            sheet.held[0].module,
            Object::module(ObjectKind::StatusBar, "top", Zone::Start, 0, "cpu")
        );
    }

    #[test]
    fn an_objects_sheet_offers_what_it_takes_and_its_own_standby_and_no_object() {
        let model = model_with(desktop());
        let dock = Object::instance(ObjectKind::Dock, "main-dock");
        let sheet = Sheet::of(&model, &dock);
        assert_eq!(sheet.title, "Add to main-dock");
        let plan = sheet.plan.as_ref().expect("its plan");
        assert_eq!(
            (plan.kind, plan.instance.as_str()),
            (ObjectKind::Dock, "main-dock")
        );
        // The applications are once-only and already there: not offered again.
        let offered = types(&sheet.kept("").modules);
        assert!(!offered.contains(&"applications".to_owned()));
        assert!(offered.contains(&"separator".to_owned()));
        // Only its own standby, not the Status bar's.
        let held: Vec<&str> = sheet
            .held
            .iter()
            .map(|held| held.module_type.as_str())
            .collect();
        assert_eq!(held, ["weather"]);
        // A module in it selects the same sheet, a new one going after it.
        let module = Object::module(
            ObjectKind::Dock,
            "main-dock",
            Zone::Center,
            0,
            "applications",
        );
        let sheet = Sheet::of(&model, &module);
        assert_eq!(
            sheet.plan.as_ref().and_then(|plan| plan.after),
            Some((Zone::Center, 0))
        );
    }

    #[test]
    fn the_search_narrows_the_modules_and_the_standby_alike() {
        let model = model_with(desktop());
        let sheet = Sheet::of(&model, &Object::Root);
        let kept = sheet.kept("cpu");
        assert!(types(&kept.modules).contains(&"cpu".to_owned()));
        assert_eq!(kept.held.len(), 1);
        assert_eq!(kept.held[0].module_type, "cpu");
        // The name of the object counts: the words find a standby by where it is.
        let kept = sheet.kept("main-dock");
        assert!(kept.modules.is_empty());
        assert_eq!(kept.held.len(), 1);
        assert_eq!(kept.held[0].module_type, "weather");
        let kept = sheet.kept("nothing of the kind");
        assert!(kept.modules.is_empty() && kept.held.is_empty());
    }

    /// A row is carried past the 6 px of every drag of Pick, never on a click.
    #[test]
    fn a_row_is_carried_once_the_pointer_has_moved_six_pixels() {
        assert!(
            !drag_started((10., 10.), (10., 10.)),
            "a click carries nothing"
        );
        assert!(!drag_started((10., 10.), (13., 14.)), "5 px");
        assert!(drag_started((10., 10.), (16., 10.)));
        assert!(drag_started((10., 10.), (10., 2.)), "any direction");
    }

    #[test]
    fn a_row_opens_unless_refused_and_its_tag_says_why_or_where() {
        let model = model_with(desktop());
        let config = model.config().draft();
        let picker = module_picker::picker(
            model.config_schema(),
            model.modules(),
            config,
            Some((ObjectKind::Dock, "main-dock")),
            &|kind, name| kind.title(name),
        );
        let cpu = line_of(picker.row("cpu").expect("the CPU"), None);
        assert!(cpu.action.is_none());
        assert_eq!(cpu.tag.as_deref(), Some("Only on a bar"));
        let weather = line_of(picker.row("weather").expect("the weather"), Some("weather"));
        assert!(matches!(weather.action, Some(RowAction::Detail(ref m)) if m == "weather"));
        assert_eq!(weather.tag.as_deref(), Some("On main-dock"));
        assert!(weather.open);
        assert_eq!(object_id(ObjectKind::Dock, "main-dock"), "dock:main-dock");
    }

    #[test]
    fn a_module_no_object_can_take_is_not_offered() {
        // The only Status bar has the active window: no object takes it any more.
        let model = model_with(json!({ "surface": [
            { "type": "bar", "name": "top", "start": [], "center": ["active_window"], "end": [] }
        ]}));
        let sheet = Sheet::of(&model, &Object::Root);
        assert!(!types(&sheet.kept("").modules).contains(&"active_window".to_owned()));
        assert!(types(&sheet.kept("").modules).contains(&"cpu".to_owned()));
    }

    #[test]
    fn with_no_object_the_sheet_offers_nothing() {
        let model = model_with(json!({ "surface": [] }));
        let sheet = Sheet::of(&model, &Object::Modules);
        assert!(sheet.modules.is_empty());
        assert!(sheet.held.is_empty());
    }

    #[test]
    fn a_module_only_a_new_object_takes_has_no_zone_to_click_and_is_left_out() {
        let mut model = model_with(json!({ "surface": [
            { "type": "bar", "name": "top", "start": [], "center": ["active_window"], "end": [] }
        ]}));
        // A new Status bar takes the active window, but the desktop has nothing to show for it.
        model
            .config_mut()
            .edit(|config| _ = objects::add_instance(config, ObjectKind::StatusBar));
        let sheet = Sheet::of(&model, &Object::Root);
        assert!(!types(&sheet.kept("").modules).contains(&"active_window".to_owned()));
    }
}
