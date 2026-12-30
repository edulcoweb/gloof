//! What Home does to the objects of its map: it moves them, sets them apart, duplicates
//! and removes them, and it sets nothing (the fields live in Carve, which a click still opens).
//!
//! - *The menu of an object*: a right click on an object of the map, or on a chip of `In
//!   standby` and `Display not available`, opens the entries of its `⋯` at the point of the click
//!   ([`Shell::instance_entries`], [`InstanceMenu::Home`]): `Duplicate`, the standby, `Place`,
//!   `Remove …`, without `Rename`. The Menu key and `Shift+F10` open it under the object, the focus
//!   on its first entry; its keyboard is that of every menu of an object ([`menu_key`]). The guards
//!   are those of `⋯`: the last object on the desktop that can be seen is neither put in standby nor
//!   removed. A gesture writes the draft and nothing is saved: the object turns dotted, the foot
//!   counts the change, and a toast says it with `Undo` ([`SettingsModel::undo_instance_gesture`]).
//! - *The drag*: an object of the map or a chip, taken past [`DRAG_THRESHOLD`], follows the
//!   pointer as a pill and fades at its place; the free edges of the screens light in `info` at the
//!   footprint the object would take there ([`ScreenMap::drop_zones`]), and over a screen its edge
//!   nearest to the pointer is aimed at ([`ScreenMap::aim_at`]). An edge another object holds is
//!   refused as in Place ([`EdgePlace::aim_for`]); the edge the object holds already is not, but
//!   letting it go there changes nothing. Let go on a free edge, the draft takes the screen and the
//!   edge ([`SettingsModel::place_instance`]: `enabled` goes, `monitor` and `edge` are written when
//!   they change), the object plays its outline once and the toast offers `Undo`. Let go elsewhere,
//!   or `Esc`, and the pill goes back to where it was taken, without a word. A press that stays under
//!   the threshold is a click, which opens Carve.
//! - *`Place`*: the keyboard's drag, the Place of a new object on the map. The foot
//!   says `Placing side-dock · Click an edge · Cancel`, the arrows and `Tab` walk the free edges,
//!   `Enter` or a click on one puts the object there, `Esc` and `Cancel` give the focus back.
//! - *`Add`*: `Dock` and `Bar` over the map start a `Place` of an object that does not exist
//!   yet. The edge chosen, the new object is written in the draft there (dotted until Save), it plays
//!   its outline and the toast offers `Undo`; Home stays.
//!
//! While a Setup is tried on, none of these starts ([`Shell::refuse_while_trying_on`]).
//!
//! [`SettingsModel::undo_instance_gesture`]: loof_settings_model::SettingsModel::undo_instance_gesture
//! [`SettingsModel::place_instance`]: loof_settings_model::SettingsModel::place_instance

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnchoredPositionMode, Animation, AnimationExt, AnyElement, Bounds, Context, Corner,
    DispatchPhase, FocusHandle, FontWeight, IntoElement, KeyDownEvent, MouseButton, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, SharedString, Window, anchored, canvas, deferred, div, point,
    prelude::*, px, relative,
};
use loof_gpui_kit::ellipsis::Ellipsis;
use loof_gpui_kit::focus::{Cancel, FocusNext, FocusPrev};
use loof_gpui_kit::interaction::key;
use loof_gpui_kit::pose::Bezier;
use loof_gpui_kit::toast::ToastKind;
use loof_gpui_kit::tokens::{Tokens, alpha_hsla};
use loof_settings_model::nav::ObjectKind;
use loof_settings_model::options::{EdgeAim, EdgePlace};
use loof_settings_model::overview::{DropZone, Edge, MapObject, Rect, ScreenMap};
use loof_settings_model::state::{InstanceUndo, Placed};
use serde_json::Value;

use crate::app::Shell;
use crate::carve::options::{
    InstanceAct, InstanceMenu, MenuFocus, MenuKey, OBJECT_ENTRIES, confirms, menu_key, menu_panel,
};

/// A press that moves less than this is a click (the threshold of the drag of the modules).
pub(crate) const DRAG_THRESHOLD: f32 = 6.;
/// How long the pill takes to go back to where it was taken.
const RETURN_MS: u64 = 240;
/// How long the outline of an object just put on an edge plays.
const FRESH_MS: u64 = 560;
/// The pill follows the pointer at this distance, down and right.
const PILL_OFFSET: f32 = 10.;
/// What is left of an object while it is carried.
pub(crate) const CARRIED_OPACITY: f32 = 0.35;
/// How long the toast of a gesture offers `Undo`.
const UNDO_LIFETIME: Duration = Duration::from_secs(12);
/// The curve of what answers a gesture (`emphasized`).
const EMPHASIZED: Bezier = Bezier([0.2, 0., 0., 1.]);

/// What Home keeps of its gestures between two paints.
#[derive(Default)]
pub(crate) struct HomeUi {
    /// The focus of each object of the map, by name: the same on the map and on a chip, so that the
    /// focus follows an object put in standby into its strip.
    focus: HashMap<String, FocusHandle>,
    /// The focus of the map, where the keys of `Place` go.
    map_focus: Option<FocusHandle>,
    pub(crate) menu: Option<HomeMenu>,
    press: Option<Press>,
    pub(crate) carry: Option<Carry>,
    /// The pill going back to where it was taken, after a drag let go on nothing.
    returning: Option<Returning>,
    /// The object just put on an edge, whose outline plays once.
    fresh: Option<(String, u64)>,
    generation: u64,
    /// Where the area of the map was last painted, in the window: the pointer is read against it.
    area: Rc<Cell<Option<Bounds<Pixels>>>>,
}

/// The menu of an object of the map, or of a chip.
pub(crate) struct HomeMenu {
    kind: ObjectKind,
    name: String,
    /// Where the pointer opened it, in the window; `None` from the keyboard: under the object.
    at: Option<Point<Pixels>>,
    focus: MenuFocus,
    /// When `Remove` was armed.
    armed_at: Option<Instant>,
}

/// A left press on an object, until it moves past the threshold or is let go.
struct Press {
    kind: ObjectKind,
    name: String,
    at: Point<Pixels>,
}

/// An object carried onto an edge: by the pointer (a drag) or by the keyboard (`Place`).
pub(crate) struct Carry {
    kind: ObjectKind,
    name: String,
    /// The map when it was taken: the draft does not change while it is carried.
    map: ScreenMap,
    /// Every edge of every screen for its type, [`loof_settings_model::SettingsModel::edge_places`].
    places: Vec<EdgePlace>,
    /// The footprint the object would take on each edge, in the order of `places`.
    zones: Vec<Option<Rect>>,
    /// The place aimed at, an index of `places`.
    aim: Option<usize>,
    by: CarriedBy,
    /// An object that does not exist yet (`Add`): `name` is empty, the edge chosen creates it.
    new: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum CarriedBy {
    /// Where it was taken and where the pointer is, in the window.
    Pointer {
        from: Point<Pixels>,
        at: Point<Pixels>,
    },
    /// `Place`.
    Keyboard,
}

struct Returning {
    kind: ObjectKind,
    name: String,
    from: Point<Pixels>,
    to: Point<Pixels>,
    generation: u64,
}

impl Carry {
    fn place(&self, monitor: usize, edge: Edge) -> Option<usize> {
        let target = &self.map.monitors.get(monitor)?.target;
        self.places
            .iter()
            .position(|place| place.monitor == *target && place.edge == edge)
    }

    /// The free places, in the order the keyboard walks them.
    fn free(&self) -> Vec<usize> {
        self.places
            .iter()
            .enumerate()
            .filter(|(_, place)| place.aim_for(&self.name) == EdgeAim::Free)
            .map(|(index, _)| index)
            .collect()
    }

    fn aimed(&self) -> Option<(&EdgePlace, EdgeAim)> {
        let place = self.places.get(self.aim?)?;
        Some((place, place.aim_for(&self.name)))
    }
}

/// The footprint of each place among `zones`, in the order of `places`.
fn footprints(places: &[EdgePlace], map: &ScreenMap, zones: &[DropZone]) -> Vec<Option<Rect>> {
    places
        .iter()
        .map(|place| {
            let monitor = map
                .monitors
                .iter()
                .position(|monitor| monitor.target == place.monitor)?;
            zones
                .iter()
                .find(|zone| zone.monitor == monitor && zone.edge == place.edge)
                .map(|zone| zone.rect)
        })
        .collect()
}

/// What the foot says while an object is carried by the pointer: what, in bold, then what a release
/// does, the refusal of an edge in `danger`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CarryLine {
    pub what: String,
    pub refused: Option<String>,
    pub hint: &'static str,
}

/// The foot of a drag: `Carrying side-dock · release on a free edge · Esc cancels`, `side-dock to
/// Screen 2 · Bottom · release to place · Esc cancels`, `Screen 1 · Bottom already has main-dock ·
/// Esc cancels`. The edge the object holds already says nothing of its own: letting go there does
/// nothing.
pub(crate) fn carry_line(name: &str, aimed: Option<(&EdgePlace, EdgeAim)>) -> CarryLine {
    match aimed {
        Some((place, EdgeAim::Free)) => CarryLine {
            what: format!("{name} to {}", place.label),
            refused: None,
            hint: "release to place \u{b7} Esc cancels",
        },
        Some((place, EdgeAim::Taken)) => CarryLine {
            what: place.label.clone(),
            refused: Some(format!("already has {}", place.taken_by.join(", "))),
            hint: "\u{b7} Esc cancels",
        },
        _ => CarryLine {
            what: format!("Carrying {name}"),
            refused: None,
            hint: "release on a free edge \u{b7} Esc cancels",
        },
    }
}

/// The label over an edge aimed at: its place, and its occupants when it is refused.
pub(crate) fn aim_label(place: &EdgePlace, aim: EdgeAim) -> String {
    match aim {
        EdgeAim::Taken => format!("{} \u{b7} {}", place.label, place.taken_by.join(", ")),
        _ => place.label.clone(),
    }
}

/// What the toast of a drop says.
pub(crate) fn placed_line(name: &str, placed: Placed, place: &str) -> String {
    match placed {
        Placed::Back => format!("{name} back on {place}"),
        Placed::Moved => format!("{name} moved to {place}"),
    }
}

/// What the toast of an `Add` says.
pub(crate) fn added_line(name: &str, place: &str) -> String {
    format!("{name} added on {place}")
}

/// The word of a kind in a sentence: `dock`, `bar`.
pub(crate) fn kind_word(kind: ObjectKind) -> &'static str {
    match kind {
        ObjectKind::Dock => "dock",
        ObjectKind::StatusBar => "bar",
    }
}

/// Whether a press that went from `from` to `to` is a drag.
pub(crate) fn past_threshold(from: Point<Pixels>, to: Point<Pixels>) -> bool {
    let (dx, dy) = (f32::from(to.x - from.x), f32::from(to.y - from.y));
    dx.hypot(dy) >= DRAG_THRESHOLD
}

/// Whether a click on an object is one, and not the end of a drag: Carve opens on it then.
pub(crate) fn is_click(event: &gpui::ClickEvent) -> bool {
    match event {
        gpui::ClickEvent::Mouse(click) => !past_threshold(click.down.position, click.up.position),
        gpui::ClickEvent::Keyboard(_) => true,
    }
}

/// The next of `count` stops from `at` (`delta` 1 or -1), wrapping; from nowhere, the first or the
/// last.
fn step(at: Option<usize>, count: usize, delta: isize) -> Option<usize> {
    if count == 0 {
        return None;
    }
    Some(match at {
        Some(at) => (at as isize + delta).rem_euclid(count as isize) as usize,
        None if delta > 0 => 0,
        None => count - 1,
    })
}

impl Shell {
    // -----------------------------------------------------------------------------------------
    // The objects
    // -----------------------------------------------------------------------------------------

    /// The focus of the object `name` of the map, kept from one frame to the next.
    pub(crate) fn home_focus(&mut self, name: &str, cx: &mut Context<Self>) -> FocusHandle {
        self.home
            .focus
            .entry(name.to_owned())
            .or_insert_with(|| loof_gpui_kit::focus::tab_stop_handle(cx))
            .clone()
    }

    /// The focus of the map, where `Place` walks the edges.
    pub(crate) fn home_map_focus(&mut self, cx: &mut Context<Self>) -> FocusHandle {
        self.home
            .map_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone()
    }

    /// The map the page draws: the one taken with the carried object while one is, the draft's
    /// otherwise.
    pub(crate) fn home_screen_map(&self) -> ScreenMap {
        match &self.home.carry {
            Some(carry) => carry.map.clone(),
            None => self.settings.screen_map(&self.objects.info),
        }
    }

    /// How an object of the map or a chip looks, beyond what it is: carried (faded), with its menu
    /// open (the outline of its hover).
    pub(crate) fn home_object_state(&self, name: &str) -> (bool, bool) {
        let carried = self
            .home
            .carry
            .as_ref()
            .is_some_and(|carry| carry.name == name)
            || self
                .home
                .returning
                .as_ref()
                .is_some_and(|back| back.name == name);
        let menu = self
            .home
            .menu
            .as_ref()
            .is_some_and(|menu| menu.name == name);
        (carried, menu)
    }

    /// The keys of an object of the map: the Menu key and `Shift+F10` open its menu. True when the
    /// key was taken.
    pub(crate) fn home_object_key(
        &mut self,
        kind: ObjectKind,
        name: &str,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let keys = &event.keystroke;
        if keys.key == "menu" || (keys.key == "f10" && keys.modifiers.shift) {
            self.home_open_menu(kind, name, None, window, cx);
            return true;
        }
        false
    }

    // -----------------------------------------------------------------------------------------
    // The menu
    // -----------------------------------------------------------------------------------------

    /// Opens the menu of `name`: at `at` (the pointer), or under the object with the focus on its
    /// first entry (the keyboard). Not during a drag or a Place, nor while a Setup is tried on.
    pub(crate) fn home_open_menu(
        &mut self,
        kind: ObjectKind,
        name: &str,
        at: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.home.carry.is_some() || self.refuse_while_trying_on(cx) {
            return;
        }
        self.home.press = None;
        let focus = MenuFocus::open(OBJECT_ENTRIES, at.is_none(), window, cx);
        self.home.menu = Some(HomeMenu {
            kind,
            name: name.to_owned(),
            at,
            focus,
            armed_at: None,
        });
        cx.notify();
    }

    /// Closes the menu; `refocus`: the focus goes back to its object.
    pub(crate) fn home_close_menu(
        &mut self,
        refocus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.home.menu.take() else {
            return;
        };
        if refocus && let Some(handle) = self.home.focus.get(&menu.name) {
            window.focus(handle);
        }
        cx.notify();
    }

    fn home_menu_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.home.menu.as_ref() else {
            return;
        };
        let entries = menu.focus.live().to_vec();
        let current = entries.iter().position(|handle| handle.is_focused(window));
        match menu_key(&event.keystroke.key, current, entries.len()) {
            Some(MenuKey::To(next)) => window.focus(&entries[next]),
            Some(MenuKey::Close) => self.home_close_menu(true, window, cx),
            None => return,
        }
        cx.stop_propagation();
    }

    /// The menu of `name`, if it is open on it: painted above everything, its top left corner on the
    /// pointer, or under the object for the keyboard. Laid out where the object ends.
    pub(crate) fn home_menu(
        &mut self,
        t: &Tokens,
        name: &str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self.home.menu.as_ref().filter(|menu| menu.name == name)?;
        let (kind, at, armed) = (menu.kind, menu.at, menu.armed_at.is_some());
        let entries = menu.focus.entries.clone();
        let (items, count) =
            self.instance_entries(kind, name, InstanceMenu::Home, armed, &entries, cx);
        if let Some(open) = self.home.menu.as_mut() {
            open.focus.count = count;
        }
        let panel = menu_panel(t, "home-menu")
            .on_mouse_down_out(cx.listener(|shell, _, window, cx| {
                shell.home_close_menu(false, window, cx);
            }))
            .on_key_down(cx.listener(|shell, event: &KeyDownEvent, window, cx| {
                shell.home_menu_key(event, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &Cancel, window, cx| {
                shell.home_close_menu(true, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &FocusNext, window, cx| {
                shell.home_close_menu(true, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &FocusPrev, window, cx| {
                shell.home_close_menu(true, window, cx);
            }))
            .children(items);
        let placed = match at {
            Some(at) => anchored()
                .position(at)
                .position_mode(AnchoredPositionMode::Window),
            None => anchored().offset(point(px(0.), px(4.))),
        };
        Some(
            div()
                .absolute()
                .top_full()
                .left_0()
                .size_0()
                .child(
                    deferred(
                        placed
                            .anchor(Corner::TopLeft)
                            .snap_to_window_with_margin(px(8.))
                            .child(panel),
                    )
                    .with_priority(4),
                )
                .into_any_element(),
        )
    }

    /// An entry of the menu: the gesture, on the object the menu is open on. The focus that was in
    /// the menu follows the object: to its chip once in standby, to the copy, to the next object of
    /// the map once it is removed.
    pub(crate) fn home_menu_act(
        &mut self,
        act: InstanceAct,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.home.menu.as_ref() else {
            return;
        };
        let (kind, name) = (menu.kind, menu.name.clone());
        let keyboard = menu.at.is_none() || menu.focus.holds_focus(window);
        if act == InstanceAct::Remove
            && menu
                .armed_at
                .is_none_or(|at| !confirms(Some(at), Instant::now()))
        {
            // The first press arms; a second one within a double click is not a confirmation.
            if let Some(menu) = self.home.menu.as_mut()
                && menu.armed_at.is_none()
            {
                menu.armed_at = Some(Instant::now());
            }
            cx.notify();
            return;
        }
        if self.refuse_while_trying_on(cx) {
            self.home_close_menu(true, window, cx);
            return;
        }
        self.home.menu = None;
        let before = self.settings.config().draft().clone();
        let monitors = self.objects.info.clone();
        let (line, undo, focus) = match act {
            InstanceAct::Place => {
                self.home_begin_place(kind, &name, keyboard, window, cx);
                return;
            }
            InstanceAct::Duplicate => {
                let Some(copy) = self.settings.duplicate_instance(kind, &name) else {
                    return;
                };
                (
                    format!("{name} duplicated as {copy}"),
                    InstanceUndo::Duplicated(copy.clone()),
                    Some(copy),
                )
            }
            InstanceAct::Standby(standby) => {
                if !self
                    .settings
                    .set_instance_standby(kind, &name, standby, &monitors)
                {
                    cx.notify();
                    return;
                }
                let line = if standby {
                    format!("{name} turned off")
                } else {
                    format!("{name} turned on")
                };
                (line, InstanceUndo::Draft, Some(name.clone()))
            }
            InstanceAct::Remove => {
                let next = self.home_neighbour(&name);
                if !self.settings.delete_instance(kind, &name, &monitors) {
                    cx.notify();
                    return;
                }
                (
                    format!("{name} removed"),
                    InstanceUndo::Deleted(name.clone()),
                    next,
                )
            }
        };
        self.home_gesture_done(before, line, undo, cx);
        if keyboard {
            match focus.map(|name| self.home_focus(&name, cx)) {
                Some(handle) => window.focus(&handle),
                None => window.focus(&self.root_focus),
            }
        }
    }

    /// The object the focus goes to once `name` is removed: the next on the map, else the one before,
    /// else the first chip.
    fn home_neighbour(&self, name: &str) -> Option<String> {
        let map = self.settings.screen_map(&self.objects.info);
        let names: Vec<&str> = map
            .objects
            .iter()
            .chain(&map.offscreen)
            .chain(&map.standby)
            .map(|object| object.name.as_str())
            .collect();
        let at = names.iter().position(|other| *other == name)?;
        names
            .get(at + 1)
            .or_else(|| at.checked_sub(1).and_then(|before| names.get(before)))
            .map(|other| (*other).to_owned())
    }

    /// After a gesture that wrote the draft: the paint, the foot's count, and the toast that says it
    /// with `Undo`, which gives back the draft as it was `before` while nothing else changed it.
    pub(crate) fn home_gesture_done(
        &mut self,
        before: Value,
        line: String,
        undo: InstanceUndo,
        cx: &mut Context<Self>,
    ) {
        self.changed(cx);
        let after = self.settings.config().draft().clone();
        let weak = cx.weak_entity();
        self.toasts.update(cx, |toasts, cx| {
            toasts.push_with_action(
                ToastKind::Success,
                line,
                UNDO_LIFETIME,
                "Undo",
                move |_, cx| {
                    let (before, after, undo) = (before.clone(), after.clone(), undo.clone());
                    let _ = weak.update(cx, |shell, cx| {
                        if shell.settings.undo_instance_gesture(&before, &after, &undo) {
                            shell.changed(cx);
                        } else {
                            shell.toast(
                                ToastKind::Info,
                                "The configuration has changed since: that change can no longer \
                                 be undone.",
                                cx,
                            );
                        }
                    });
                },
                cx,
            );
        });
    }

    // -----------------------------------------------------------------------------------------
    // Carrying an object: the drag and `Place`
    // -----------------------------------------------------------------------------------------

    /// What is needed to carry `name`: the map as it is, the edges of its type and their footprints.
    fn home_carry(&self, kind: ObjectKind, name: &str, by: CarriedBy) -> Carry {
        let monitors = &self.objects.info;
        let map = self.settings.screen_map(monitors);
        let places = self.settings.edge_places(kind, monitors);
        let zones = footprints(&places, &map, &map.drop_zones(kind));
        Carry {
            kind,
            name: name.to_owned(),
            map,
            places,
            zones,
            aim: None,
            by,
            new: false,
        }
    }

    /// A left press on an object or a chip: a drag if it moves past the threshold, a click if not.
    pub(crate) fn home_press(
        &mut self,
        kind: ObjectKind,
        name: &str,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self.home.carry.is_some() || self.home.menu.is_some() {
            return;
        }
        self.home.press = Some(Press {
            kind,
            name: name.to_owned(),
            at,
        });
        // The next frame listens to the pointer wherever it goes.
        cx.notify();
    }

    /// The pointer moved while a press or a drag is going on.
    fn home_pointer_moved(
        &mut self,
        at: Point<Pixels>,
        pressed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !pressed {
            // The button was let go out of the window: the release never came.
            self.home_pointer_released(at, window, cx);
            return;
        }
        if let Some(press) = self.home.press.as_ref() {
            if !past_threshold(press.at, at) {
                return;
            }
            let press = self.home.press.take().expect("a press");
            if self.refuse_while_trying_on(cx) {
                return;
            }
            self.home.returning = None;
            let carry = self.home_carry(
                press.kind,
                &press.name,
                CarriedBy::Pointer { from: press.at, at },
            );
            self.home.carry = Some(carry);
        }
        let aim = self.home_aim_at(at);
        let Some(carry) = self.home.carry.as_mut() else {
            return;
        };
        if let CarriedBy::Pointer { at: pointer, .. } = &mut carry.by {
            *pointer = at;
            carry.aim = aim;
            cx.notify();
        }
    }

    /// The place aimed at from the pointer `at`: over a screen of the map, its nearest edge.
    fn home_aim_at(&self, at: Point<Pixels>) -> Option<usize> {
        let carry = self.home.carry.as_ref()?;
        let area = self.home.area.get()?;
        let (width, height) = (f32::from(area.size.width), f32::from(area.size.height));
        if width <= 0. || height <= 0. {
            return None;
        }
        let x = f32::from(at.x - area.origin.x) / width;
        let y = f32::from(at.y - area.origin.y) / height;
        let (monitor, edge) = carry.map.aim_at((x, y), carry.kind)?;
        carry.place(monitor, edge)
    }

    /// The button let go: on a free edge, the object goes there; anywhere else, the pill goes back.
    fn home_pointer_released(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.home.press = None;
        let Some(carry) = self.home.carry.as_ref() else {
            cx.notify();
            return;
        };
        if !matches!(carry.by, CarriedBy::Pointer { .. }) {
            return;
        }
        let free = self.home_aim_at(at).or(carry.aim).filter(|aim| {
            carry
                .places
                .get(*aim)
                .is_some_and(|place| place.aim_for(&carry.name) == EdgeAim::Free)
        });
        match free {
            Some(aim) => self.home_put(aim, false, window, cx),
            None => self.home_cancel_carry(window, cx),
        }
    }

    /// `Esc`, or a release on nothing: nothing is written, nothing is said. The pill of a drag goes
    /// back to where it was taken; `Place` gives the focus back to the object.
    pub(crate) fn home_cancel_carry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(carry) = self.home.carry.take() else {
            return;
        };
        match carry.by {
            CarriedBy::Pointer { from, at } if !crate::motion::reduced_motion() => {
                self.home.generation += 1;
                let generation = self.home.generation;
                self.home.returning = Some(Returning {
                    kind: carry.kind,
                    name: carry.name,
                    from: at,
                    to: from,
                    generation,
                });
                cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(RETURN_MS + 20))
                        .await;
                    let _ = this.update(cx, |shell, cx| {
                        if shell
                            .home
                            .returning
                            .as_ref()
                            .is_some_and(|back| back.generation == generation)
                        {
                            shell.home.returning = None;
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
            CarriedBy::Pointer { .. } => {}
            CarriedBy::Keyboard => {
                if let Some(handle) = self.home.focus.get(&carry.name) {
                    window.focus(handle);
                }
            }
        }
        cx.notify();
    }

    /// Writes the carried object on the place `aim` (a free edge), then says it: the object plays its
    /// outline once, the toast offers `Undo`. `keyboard`: the focus goes to the object.
    fn home_put(
        &mut self,
        aim: usize,
        keyboard: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(carry) = self.home.carry.take() else {
            return;
        };
        let Some(place) = carry.places.get(aim) else {
            return;
        };
        if carry.new {
            self.home_put_new(carry.kind, place, keyboard, window, cx);
            return;
        }
        let before = self.settings.config().draft().clone();
        let monitors = self.objects.info.clone();
        let placed = self.settings.place_instance(
            carry.kind,
            &carry.name,
            &monitors,
            &place.monitor,
            place.edge,
        );
        let Some(placed) = placed else {
            cx.notify();
            return;
        };
        let line = placed_line(&carry.name, placed, &place.label);
        self.home_gesture_done(before, line, InstanceUndo::Draft, cx);
        self.home_show_put(&carry.name, keyboard, window, cx);
    }

    /// `Add`: writes a new object of `kind` on the free edge `place`, in the draft, then says it as a
    /// move is said: its outline plays once, the toast offers `Undo`.
    fn home_put_new(
        &mut self,
        kind: ObjectKind,
        place: &EdgePlace,
        keyboard: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self.settings.config().draft().clone();
        let plan = self
            .settings
            .add_objects_plan(Some(kind), &self.objects.info);
        let mut added = None;
        self.settings
            .config_mut()
            .edit(|config| added = plan.add(config, kind, &place.monitor, place.edge));
        let Some(loof_settings_model::Object::Instance { name, .. }) = added else {
            cx.notify();
            return;
        };
        let line = added_line(&name, &place.label);
        self.home_gesture_done(before, line, InstanceUndo::Draft, cx);
        self.home_show_put(&name, keyboard, window, cx);
    }

    /// An object just put on an edge plays its outline once; from the keyboard it takes the focus.
    fn home_show_put(
        &mut self,
        name: &str,
        keyboard: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !crate::motion::reduced_motion() {
            self.home.generation += 1;
            let generation = self.home.generation;
            self.home.fresh = Some((name.to_owned(), generation));
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(FRESH_MS + 40))
                    .await;
                let _ = this.update(cx, |shell, cx| {
                    if shell
                        .home
                        .fresh
                        .as_ref()
                        .is_some_and(|(_, fresh)| *fresh == generation)
                    {
                        shell.home.fresh = None;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        if keyboard {
            let handle = self.home_focus(name, cx);
            window.focus(&handle);
        }
    }

    /// `Add` over the map: the free edges of the map light for a new object of `kind`, the
    /// first one aimed at; the keyboard and a click choose, as for `Place`.
    pub(crate) fn home_begin_add(
        &mut self,
        kind: ObjectKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.refuse_while_trying_on(cx) {
            return;
        }
        self.home.menu = None;
        self.home.press = None;
        let mut carry = self.home_carry(kind, "", CarriedBy::Keyboard);
        carry.new = true;
        carry.aim = carry.free().first().copied();
        self.home.carry = Some(carry);
        let map = self.home_map_focus(cx);
        window.focus(&map);
        cx.notify();
    }

    /// `Place`: the keyboard walks the free edges of the map; the first one is aimed at when the
    /// keyboard opened the menu.
    fn home_begin_place(
        &mut self,
        kind: ObjectKind,
        name: &str,
        keyboard: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut carry = self.home_carry(kind, name, CarriedBy::Keyboard);
        if keyboard {
            carry.aim = carry.free().first().copied();
        }
        self.home.carry = Some(carry);
        let map = self.home_map_focus(cx);
        window.focus(&map);
        cx.notify();
    }

    /// An arrow or `Tab` during `Place`: the next free edge, wrapping. True when the key was taken.
    pub(crate) fn home_place_step(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        let Some(carry) = self.home.carry.as_mut() else {
            return false;
        };
        if carry.by != CarriedBy::Keyboard {
            return false;
        }
        let free = carry.free();
        let at = carry
            .aim
            .and_then(|aim| free.iter().position(|place| *place == aim));
        if let Some(next) = step(at, free.len(), delta) {
            carry.aim = Some(free[next]);
            cx.notify();
        }
        true
    }

    /// The keys of the map during `Place`: the arrows walk, `Enter` puts. True when taken.
    pub(crate) fn home_place_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(carry) = self.home.carry.as_ref() else {
            return false;
        };
        if carry.by != CarriedBy::Keyboard || event.keystroke.modifiers.modified() {
            return false;
        }
        match event.keystroke.key.as_str() {
            key::DOWN | key::RIGHT => self.home_place_step(1, cx),
            key::UP | key::LEFT => self.home_place_step(-1, cx),
            key::ENTER => {
                if let Some(aim) = carry.aim.filter(|aim| {
                    carry
                        .places
                        .get(*aim)
                        .is_some_and(|place| place.aim_for(&carry.name) == EdgeAim::Free)
                }) {
                    self.home_put(aim, true, window, cx);
                }
                true
            }
            _ => false,
        }
    }

    /// A click on a free edge during `Place`.
    fn home_place_click(&mut self, aim: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .home
            .carry
            .as_ref()
            .is_some_and(|carry| carry.by == CarriedBy::Keyboard)
        {
            self.home_put(aim, true, window, cx);
        }
    }

    /// `Esc` on Home: a drag or a Place ends, then the menu closes. True when there was one.
    pub(crate) fn home_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.home.carry.is_some() {
            self.home_cancel_carry(window, cx);
            return true;
        }
        if self.home.menu.is_some() {
            self.home_close_menu(true, window, cx);
            return true;
        }
        false
    }

    /// The page shown is Home.
    pub(crate) fn on_home_page(&self) -> bool {
        !self.on_carve_page()
            && matches!(
                self.settings.router().current().element(),
                loof_settings_model::route::Element::Overview
            )
    }

    /// Everything of the gestures of Home ends: the page is left.
    pub(crate) fn home_left(&mut self) {
        self.home.menu = None;
        self.home.press = None;
        self.home.carry = None;
        self.home.returning = None;
    }

    /// The line of `Place`, for the foot of the window: `Placing side-dock` and `Click an edge`.
    pub(crate) fn home_place_line(&self) -> Option<(String, &'static str)> {
        let carry = self.home.carry.as_ref()?;
        (carry.by == CarriedBy::Keyboard).then(|| {
            let what = if carry.new {
                format!("Adding a {}", kind_word(carry.kind))
            } else {
                format!("Placing {}", carry.name)
            };
            (what, "Click an edge")
        })
    }

    /// The line of a drag, for the foot of the window, in place of the count.
    pub(crate) fn home_carry_status(&self, t: &Tokens) -> Option<AnyElement> {
        let carry = self.home.carry.as_ref()?;
        if carry.by == CarriedBy::Keyboard {
            return None;
        }
        let line = carry_line(&carry.name, carry.aimed());
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(px(t.typography.small))
                .child(
                    div()
                        .flex_none()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.colors.text_strong)
                        .child(SharedString::from(line.what)),
                )
                .children(line.refused.map(|refused| {
                    div()
                        .flex_none()
                        .text_color(t.colors.danger)
                        .child(SharedString::from(refused))
                }))
                .child(
                    div()
                        .min_w_0()
                        .ellipsis()
                        .text_color(t.colors.text_muted)
                        .child(line.hint),
                )
                .into_any_element(),
        )
    }

    // -----------------------------------------------------------------------------------------
    // What the map draws for the gestures
    // -----------------------------------------------------------------------------------------

    /// Under the objects: the free edges at their footprint, in `info` dotted, the one aimed at
    /// filled at 30 % with a full outline. During `Place` a free edge takes a click.
    pub(crate) fn home_zones(&mut self, t: &Tokens, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(carry) = self.home.carry.as_ref() else {
            return Vec::new();
        };
        let info = t.colors.info;
        let keyboard = carry.by == CarriedBy::Keyboard;
        let mut zones = Vec::new();
        for (index, (place, rect)) in carry.places.iter().zip(&carry.zones).enumerate() {
            let Some(rect) = rect else {
                continue;
            };
            if place.aim_for(&carry.name) != EdgeAim::Free {
                continue;
            }
            let aimed = carry.aim == Some(index);
            let mut zone = div()
                .id(SharedString::from(format!(
                    "home-zone-{}-{}",
                    place.monitor,
                    place.edge.key()
                )))
                .absolute()
                .left(relative(rect.x))
                .top(relative(rect.y))
                .w(relative(rect.width))
                .h(relative(rect.height));
            zone = match carry.kind {
                ObjectKind::Dock => zone.rounded_full(),
                ObjectKind::StatusBar => zone.rounded(px(4.)),
            };
            zone = if aimed {
                zone.border_2().border_color(info).bg(alpha_hsla(info, 0.3))
            } else {
                zone.border_1().border_dashed().border_color(info)
            };
            if keyboard {
                zone = zone
                    .cursor_pointer()
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.home_place_click(index, window, cx);
                    }));
            }
            zones.push(zone.into_any_element());
        }
        zones
    }

    /// Over the objects: the refused occupants outlined in `danger`, the outline of an object just
    /// put that plays once, and the label of the edge aimed at, on the side of the inside of its
    /// screen.
    pub(crate) fn home_marks(&self, t: &Tokens, map: &ScreenMap) -> Vec<AnyElement> {
        let mut marks = Vec::new();
        let ring = |object: &MapObject| {
            let rect = object.rect;
            let inner = div()
                .absolute()
                .top(px(-4.))
                .left(px(-4.))
                .right(px(-4.))
                .bottom(px(-4.))
                .border_2();
            let inner = match object.kind {
                ObjectKind::Dock => inner.rounded_full(),
                ObjectKind::StatusBar => inner.rounded(px(7.)),
            };
            (
                div()
                    .absolute()
                    .left(relative(rect.x))
                    .top(relative(rect.y))
                    .w(relative(rect.width))
                    .h(relative(rect.height)),
                inner,
            )
        };
        if let Some((name, generation)) = &self.home.fresh
            && let Some(object) = map.objects.iter().find(|object| object.name == *name)
        {
            let (frame, inner) = ring(object);
            let info = t.colors.info;
            marks.push(
                frame
                    .child(
                        inner.border_color(info).with_animation(
                            SharedString::from(format!("home-fresh-{generation}")),
                            Animation::new(Duration::from_millis(FRESH_MS))
                                .with_easing(|delta| EMPHASIZED.at(delta)),
                            // Up to its full outline at a third, then gone.
                            |ring, delta| {
                                let shown = if delta < 0.35 {
                                    delta / 0.35
                                } else {
                                    (1. - delta) / 0.65
                                };
                                ring.opacity(shown.clamp(0., 1.))
                            },
                        ),
                    )
                    .into_any_element(),
            );
        }
        let Some(carry) = self.home.carry.as_ref() else {
            return marks;
        };
        let Some((place, aim)) = carry.aimed() else {
            return marks;
        };
        if aim == EdgeAim::Taken {
            for object in map
                .objects
                .iter()
                .filter(|object| place.taken_by.contains(&object.name))
            {
                let (frame, inner) = ring(object);
                marks.push(
                    frame
                        .child(inner.border_color(t.colors.danger))
                        .into_any_element(),
                );
            }
        }
        if aim == EdgeAim::Own {
            return marks;
        }
        let Some(Some(rect)) = carry.aim.and_then(|aim| carry.zones.get(aim)) else {
            return marks;
        };
        let fill = if aim == EdgeAim::Taken {
            t.colors.danger
        } else {
            t.colors.info
        };
        let tag = div()
            .flex_none()
            .px(px(8.))
            .py(px(1.))
            .rounded_full()
            .bg(fill)
            .text_color(t.colors.bg)
            .text_size(px(t.typography.small))
            .font_weight(FontWeight::SEMIBOLD)
            .whitespace_nowrap()
            .child(SharedString::from(aim_label(place, aim)));
        // A line or a column of no thickness beside the footprint, toward the inside of the screen,
        // in which the label centers itself.
        let along = match place.edge {
            Edge::Top | Edge::Bottom => div()
                .absolute()
                .left(relative(rect.x))
                .w(relative(rect.width))
                .h_0()
                .flex()
                .justify_center()
                .items_center(),
            Edge::Left | Edge::Right => div()
                .absolute()
                .top(relative(rect.y))
                .h(relative(rect.height))
                .w_0()
                .flex()
                .items_center(),
        };
        let along = match place.edge {
            Edge::Top => along.top(relative(rect.y + rect.height)).mt(px(11.)),
            Edge::Bottom => along.top(relative(rect.y)).mt(px(-11.)),
            Edge::Left => along
                .left(relative(rect.x + rect.width))
                .justify_start()
                .child(div().flex_none().w(px(4.))),
            Edge::Right => along.left(relative(rect.x)).justify_end(),
        };
        let along = if place.edge == Edge::Right {
            along.child(tag).child(div().flex_none().w(px(4.)))
        } else {
            along.child(tag)
        };
        marks.push(along.into_any_element());
        marks
    }

    /// The pill that follows the pointer during a drag, or goes back to where it was taken, above
    /// everything: the glyph and the name, in `info`.
    pub(crate) fn home_pill(&self, t: &Tokens) -> Option<AnyElement> {
        let (kind, name, at, back) = match (&self.home.carry, &self.home.returning) {
            (
                Some(Carry {
                    kind,
                    name,
                    by: CarriedBy::Pointer { at, .. },
                    ..
                }),
                _,
            ) => (*kind, name, *at, None),
            (None, Some(back)) => (
                back.kind,
                &back.name,
                back.from,
                Some((back.to - back.from, back.generation)),
            ),
            _ => return None,
        };
        let pill = div()
            .flex()
            .items_center()
            .gap(px(5.))
            .pl(px(6.))
            .pr(px(8.))
            .py(px(1.))
            .rounded_full()
            .bg(t.colors.info)
            .text_color(t.colors.bg)
            .text_size(px(t.typography.small))
            .whitespace_nowrap()
            .child(crate::home::glyph(kind, 13., t.colors.bg, t.colors.bg))
            .child(SharedString::from(name.clone()));
        let pill: AnyElement = match back {
            None => pill.into_any_element(),
            Some((by, generation)) => {
                let (dx, dy) = (f32::from(by.x), f32::from(by.y));
                pill.with_animation(
                    SharedString::from(format!("home-pill-back-{generation}")),
                    Animation::new(Duration::from_millis(RETURN_MS))
                        .with_easing(|delta| EMPHASIZED.at(delta)),
                    move |pill, delta| pill.ml(px(dx * delta)).mt(px(dy * delta)),
                )
                .into_any_element()
            }
        };
        Some(
            deferred(
                anchored()
                    .position(at + point(px(PILL_OFFSET), px(PILL_OFFSET)))
                    .position_mode(AnchoredPositionMode::Window)
                    .child(pill),
            )
            .with_priority(5)
            .into_any_element(),
        )
    }

    /// While a press or a drag goes on, the window's moves and releases are Home's, wherever the
    /// pointer is: a paint-only element listens to them. Nothing listens otherwise.
    pub(crate) fn home_pointer_listener(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let listening = self.home.press.is_some()
            || self
                .home
                .carry
                .as_ref()
                .is_some_and(|carry| carry.by != CarriedBy::Keyboard);
        if !listening {
            return None;
        }
        let entity = cx.entity();
        Some(
            canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    let moved = entity.clone();
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                        if phase != DispatchPhase::Bubble {
                            return;
                        }
                        let pressed = event.pressed_button == Some(MouseButton::Left);
                        moved.update(cx, |shell, cx| {
                            shell.home_pointer_moved(event.position, pressed, window, cx);
                        });
                    });
                    let released = entity.clone();
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                        if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
                            return;
                        }
                        released.update(cx, |shell, cx| {
                            shell.home_pointer_released(event.position, window, cx);
                        });
                    });
                },
            )
            .absolute()
            .size_0()
            .into_any_element(),
        )
    }

    /// The area of the map writes where it is painted, for the pointer to be read against it.
    pub(crate) fn home_area_probe(&self) -> AnyElement {
        let cell = self.home.area.clone();
        canvas(move |bounds, _, _| cell.set(Some(bounds)), |_, _, _, _| {})
            .absolute()
            .size_full()
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(label: &str, taken_by: &[&str]) -> EdgePlace {
        EdgePlace {
            kind: ObjectKind::Dock,
            monitor: "edid-side".to_owned(),
            edge: Edge::Bottom,
            thickness: 60.,
            insets: (0., 0.),
            label: label.to_owned(),
            taken_by: taken_by.iter().map(|name| (*name).to_owned()).collect(),
        }
    }

    #[test]
    fn the_foot_of_a_drag_says_what_a_release_does() {
        let line = carry_line("side-dock", None);
        assert_eq!(line.what, "Carrying side-dock");
        assert_eq!(line.hint, "release on a free edge \u{b7} Esc cancels");
        let free = place("Screen 2 \u{b7} Bottom", &[]);
        let line = carry_line("side-dock", Some((&free, EdgeAim::Free)));
        assert_eq!(line.what, "side-dock to Screen 2 \u{b7} Bottom");
        assert_eq!(line.refused, None);
        assert_eq!(line.hint, "release to place \u{b7} Esc cancels");
    }

    #[test]
    fn a_refused_edge_names_its_occupant_and_the_own_edge_refuses_nothing() {
        let taken = place("Screen 1 \u{b7} Bottom", &["main-dock"]);
        let line = carry_line("side-dock", Some((&taken, EdgeAim::Taken)));
        assert_eq!(line.what, "Screen 1 \u{b7} Bottom");
        assert_eq!(line.refused.as_deref(), Some("already has main-dock"));
        assert_eq!(line.hint, "\u{b7} Esc cancels");
        assert_eq!(
            aim_label(&taken, EdgeAim::Taken),
            "Screen 1 \u{b7} Bottom \u{b7} main-dock"
        );
        // Its own edge, to `main-dock`: carried, as if over nothing.
        let line = carry_line("main-dock", Some((&taken, EdgeAim::Own)));
        assert_eq!(line.what, "Carrying main-dock");
        assert_eq!(line.refused, None);
    }

    #[test]
    fn add_says_what_it_adds_and_where() {
        assert_eq!(kind_word(ObjectKind::Dock), "dock");
        assert_eq!(kind_word(ObjectKind::StatusBar), "bar");
        assert_eq!(
            added_line("left-dock", "Screen 2 · Left"),
            "left-dock added on Screen 2 · Left"
        );
    }

    #[test]
    fn the_toast_of_a_drop_says_back_or_moved() {
        assert_eq!(
            placed_line("side-dock", Placed::Back, "Screen 2 \u{b7} Bottom"),
            "side-dock back on Screen 2 \u{b7} Bottom"
        );
        assert_eq!(
            placed_line("tv-dock", Placed::Moved, "Screen 2 \u{b7} Right"),
            "tv-dock moved to Screen 2 \u{b7} Right"
        );
    }

    #[test]
    fn a_press_is_a_drag_from_6_px() {
        let from = point(px(100.), px(100.));
        assert!(!past_threshold(from, point(px(105.), px(100.))));
        assert!(!past_threshold(from, point(px(104.), px(104.))));
        assert!(past_threshold(from, point(px(106.), px(100.))));
        assert!(past_threshold(from, point(px(100.), px(94.))));
    }

    #[test]
    fn the_keyboard_walks_the_free_edges_round() {
        assert_eq!(step(None, 3, 1), Some(0));
        assert_eq!(step(None, 3, -1), Some(2));
        assert_eq!(step(Some(2), 3, 1), Some(0));
        assert_eq!(step(Some(0), 3, -1), Some(2));
        assert_eq!(step(Some(1), 3, 1), Some(2));
        assert_eq!(step(None, 0, 1), None);
    }
}
