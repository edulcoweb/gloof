//! `⋯`: what can be done to an object itself.
//!
//! | Object | Actions |
//! | --- | --- |
//! | Dock, Status bar | `Rename`, `Duplicate`, `Put in standby` or `Back on the desktop`, `Remove dock-main` (arm, then confirm) |
//! | a placed module | `Put in standby` or `Back on the bar`, `Remove Battery`; the applications of a Dock add `Manage applications` first |
//! | an Effect | `Reset to all docks` (an instance) or `Reset to defaults` (the Theme) |
//!
//! Where it is: the `⋯` of a Bar, a Dock or a placed module stands on the title line of
//! its page, after the name ([`Shell::opt_more`]); an Effect has it at the end of its fixed line. The `⋯` is bordered, at the height of the faces,
//! and its tooltip names its target (`Actions for main-dock`, `Actions for Applications` on the page
//! of a module). The menu hangs under it, right edge on right edge, and moves nothing. The root, the
//! list of the Modules and the Composition have no `⋯`: on the root, the row of a Status bar or a
//! Dock opens the same entries by a right click, the Menu key or `Shift+F10`
//! ([`super::chip_menu`]), as a chip of the band does for a module. The keyboard of every one of
//! these menus is [`super::chip_menu::menu_key`]'s. On Home's map, a right click on an object
//! or on its chip opens the same entries ([`Shell::instance_entries`]), without `Rename` and with
//! `Place` ([`crate::home_gestures`]).
//!
//! A Status bar or a Dock in standby stays declared with everything it holds, but has no
//! window until `Back on the desktop`; the last one on the desktop is neither put in standby nor
//! removed, Settings being reached from it. Unlike a module's, the gesture is not live: the
//! core declares the windows at start, so Save restarts, as for adding or removing an object.
//!
//! `Remove` names what it removes, and a second press counts only when it is a second press, not the
//! other half of a double click ([`DOUBLE_CLICK`]). Once something is removed the menu is shut and
//! nothing stays armed, and so it is whenever the selection changes: a `Remove` under the
//! pointer never lands on another object than the one it names.
//!
//! They are the gestures of the Objects pages, addressed by the selection instead of the route.
//! `Manage applications` belongs to the `applications` module of a Dock, the thing it manages: it
//! opens its dialog over Carve's column ([`crate::objects`], hosted by the shell like the recap
//! sheet), keyed by the Dock, and there is no page to go to.

use std::time::{Duration, Instant};

use gpui::{AnyElement, Context, FocusHandle, IntoElement, SharedString, div, prelude::*, px};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::focus::{Cancel, FocusNext, FocusPrev};
use loof_gpui_kit::icons::Icon;
use loof_gpui_kit::text_input::{TextInput, TextInputEvent};
use loof_gpui_kit::tokens::Tokens;
use loof_settings_model::carve::Object;
use loof_settings_model::carve_pick::{DropRequest, Fate, PlaceRequest};
use loof_settings_model::nav::ObjectKind;
use loof_settings_model::objects::{self, NAME_MAX};

use super::chip_menu::menu_panel;

use super::{Rename, Ui};
use crate::app::Shell;

/// `Turn on`: the way back of a Bar, a Dock or a Module that is off, in the menu and the banner.
pub(super) const BACK_ON_THE_DESKTOP: &str = "Turn on";

/// Why the last Bar or Dock on the desktop is neither turned off nor removed.
const LAST_ON_THE_DESKTOP: &str = "At least one Bar or Dock stays on the desktop";

/// The icon of `Duplicate`, wherever the entry is: a copy, two squares.
pub(crate) const DUPLICATE_ICON: Icon = Icon::Duplicate;

/// Two presses of `Remove` closer than this are one: the first arms it, the second is the rest of a
/// double click and removes nothing.
pub(crate) const DOUBLE_CLICK: Duration = Duration::from_millis(300);

/// Whether a press at `now` is the second press that removes, for a `Remove` armed at `armed_at`.
pub(crate) fn confirms(armed_at: Option<Instant>, now: Instant) -> bool {
    armed_at.is_some_and(|at| now.saturating_duration_since(at) >= DOUBLE_CLICK)
}

/// Whether the object has any action: an instance, a placed module and an Effect do. The types,
/// the Launcher, the Popups and the pages (the root, the list of the Modules, the Composition) do
/// not.
pub(crate) fn has_actions(object: &Object) -> bool {
    matches!(
        object,
        Object::Instance { .. } | Object::Module { .. } | Object::Effect { .. }
    )
}

/// The tooltip of the `⋯`: the target it acts on, by its name.
pub(crate) fn more_tooltip(name: &str) -> String {
    format!("Actions for {name}")
}

/// `Reset this module on Top bar`: the tooltip of the module's reset.
pub(crate) fn reset_module_words(object: &str) -> String {
    format!("Reset this module on {object}")
}

/// `Place`: the keyboard's way to put an object on an edge of Home's map.
pub(crate) const PLACE: &str = "Place";

/// `Move` of the `Position` of a Bar or a Dock: the place gesture of the desktop, for this object.
pub(crate) const MOVE: &str = "Move";
/// What `Move` reads while its gesture is going: a press leaves it, as `Esc` does.
pub(crate) const CANCEL_MOVE: &str = "Cancel";

/// `Rename` of the title of a Bar or a Dock: the name becomes its field, in place.
pub(crate) const RENAME: &str = "Rename";

/// Where the entries of a Status bar or a Dock are drawn, and so where their gestures go
/// ([`Shell::instance_entries`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InstanceMenu {
    /// Carve: the `⋯` of the object, or its row on the root.
    Carve,
    /// Home: the object on the map, or its chip under it.
    Home,
}

/// A gesture of the menu of a Status bar or a Dock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InstanceAct {
    Duplicate,
    /// `Put in standby` (`true`) or `Back on the desktop`.
    Standby(bool),
    /// `Place`, on Home only.
    Place,
    /// `Remove …`: arms, then removes.
    Remove,
}

/// Where a menu of an object was opened from: its `⋯`, or its row on the root, where the
/// object is not selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuFrom {
    More,
    Row,
}

/// An entry of a menu of an object; `focus`: its handle, for the arrows.
fn entry(id: &'static str, label: &str, icon: Icon, focus: Option<FocusHandle>) -> Button {
    let button = Button::new(id, SharedString::from(label.to_owned()))
        .ghost()
        .small()
        .icon(icon);
    match focus {
        Some(handle) => button.focus_handle(handle),
        None => button,
    }
}

impl Shell {
    /// The name the tooltip of the `⋯` gives its target: the object, the module on the page of a
    /// module, the Effect.
    pub(super) fn opt_more_name(&self, object: &Object) -> String {
        match object {
            Object::Instance { name, .. } => name.clone(),
            Object::Module { module_type, .. } => self.obj_module_label(module_type),
            _ => self
                .carve_selection_title(&loof_settings_model::carve::Selection::new(object.clone())),
        }
    }

    /// The `⋯` menu: a popup that hangs under the `⋯`, which moves nothing. Its keyboard is that of
    /// the menus of an object: the arrows, Home and End; Escape and Tab give the focus back to the
    /// `⋯`.
    pub(super) fn opt_menu(
        &mut self,
        t: &Tokens,
        state: &Ui,
        object: &Object,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (items, count) =
            self.opt_object_entries(object, MenuFrom::More, &state.menu_focus.entries, cx);
        if items.is_empty() {
            return None;
        }
        self.carve.options.menu_focus.count = count;
        Some(
            menu_panel(t, "opt-menu")
                .on_mouse_down_out(cx.listener(|shell, _, _, cx| {
                    if !shell.carve.options.more_hovered {
                        shell.opt_ui(cx, |ui| {
                            ui.menu = false;
                            ui.armed = None;
                        });
                    }
                }))
                .on_key_down(
                    cx.listener(|shell, event: &gpui::KeyDownEvent, window, cx| {
                        shell.opt_more_menu_key(event, window, cx);
                    }),
                )
                .on_action(cx.listener(|shell, _: &Cancel, window, cx| {
                    shell.opt_close_more(true, window, cx);
                }))
                .on_action(cx.listener(|shell, _: &FocusNext, window, cx| {
                    shell.opt_close_more(true, window, cx);
                }))
                .on_action(cx.listener(|shell, _: &FocusPrev, window, cx| {
                    shell.opt_close_more(true, window, cx);
                }))
                .children(items)
                .into_any_element(),
        )
    }

    /// What can be done to the Bar, the Dock or the placed module of the page, at the right of its
    /// title (owner's second review of 20 Nov): its main actions as words, then a `⋯` for the rest.
    /// A Bar or a Dock: `Rename`, `Turn off` / `Turn on`, `Remove`, and `Duplicate` under `⋯`. A
    /// placed module: `Turn off` / `Turn on`, `Remove`, and under `⋯` `Manage applications` (the
    /// applications of a Dock) and `Reset this module on Top bar`. `Remove` asks for a second press.
    /// No `Place`: the object is placed, and `Position` moves it (`Move`).
    pub(crate) fn opt_title_actions(
        &mut self,
        t: &Tokens,
        object: &Object,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let entity = cx.entity();
        let armed = self.carve.options.armed.as_ref() == Some(object);
        let word = |id: &'static str, words: &'static str| Button::new(id, words).small().ghost();
        let mut tools: Vec<AnyElement> = Vec::new();
        match object {
            // The page of the Docks, of the Bars: the one action of all of them, where a Dock has
            // its own.
            Object::Type { kind } => {
                let kind = *kind;
                tools.push(
                    Button::new(
                        "opt-add-object",
                        loof_settings_model::column::add_label(kind),
                    )
                    .icon(Icon::Plus)
                    .small()
                    .on_click(move |_, cx| {
                        entity.update(cx, |shell, cx| shell.open_add_object(kind, cx));
                    })
                    .into_any_element(),
                );
            }
            Object::Instance { kind, name } => {
                let (kind, name) = (*kind, name.clone());
                let title = self.carve_selection_title(
                    &loof_settings_model::carve::Selection::new(object.clone()),
                );
                let unseen = self.settings.unseen_instances(&self.objects.info);
                let draft = self.settings.config().draft();
                let can_remove = objects::can_delete_this_instance(draft, kind, &name, &unseen);
                let remove_reason = if objects::can_delete_instance(draft) {
                    LAST_ON_THE_DESKTOP
                } else {
                    "At least one Bar or Dock is required"
                };
                let held = objects::instance_in_standby(draft, kind, &name);
                let can_standby = held || objects::can_put_in_standby(draft, kind, &name, &unseen);
                tools.push({
                    let (entity, name) = (entity.clone(), name.clone());
                    word("opt-rename", RENAME)
                        .on_click(move |window, cx| {
                            let name = name.clone();
                            entity.update(cx, |shell, cx| {
                                shell.opt_start_rename(kind, name, cx);
                                shell.opt_focus_rename(window, cx);
                            });
                        })
                        .into_any_element()
                });
                tools.push({
                    let (entity, name) = (entity.clone(), name.clone());
                    let button = word(
                        "opt-standby",
                        if held {
                            BACK_ON_THE_DESKTOP
                        } else {
                            "Turn off"
                        },
                    )
                    .disabled(!can_standby);
                    // Only the refusal has something to add to the word.
                    let button = if can_standby {
                        button
                    } else {
                        button.tooltip(LAST_ON_THE_DESKTOP)
                    };
                    button
                        .on_click(move |_, cx| {
                            entity.update(cx, |shell, cx| {
                                shell.opt_instance_standby(kind, &name, !held, cx)
                            });
                        })
                        .into_any_element()
                });
                tools.push(self.remove_tool(
                    object,
                    armed,
                    (can_remove, remove_reason),
                    &title,
                    cx,
                ));
            }
            Object::Module {
                kind,
                instance,
                zone,
                index,
                module_type,
            } => {
                let label = self.obj_module_label(module_type);
                let held = objects::occurrence_at(
                    self.settings.config().draft(),
                    *kind,
                    instance,
                    *zone,
                    *index,
                )
                .is_some_and(|occurrence| occurrence.standby());
                tools.push({
                    let (entity, object) = (entity.clone(), object.clone());
                    word(
                        "opt-standby",
                        if held {
                            BACK_ON_THE_DESKTOP
                        } else {
                            "Turn off"
                        },
                    )
                    .on_click(move |_, cx| {
                        let object = object.clone();
                        entity.update(cx, |shell, cx| shell.opt_standby(object, !held, cx));
                    })
                    .into_any_element()
                });
                tools.push(self.remove_tool(object, armed, (true, ""), &label, cx));
            }
            // An Effect has its `⋯` alone, at the same place as an object's: turning it on
            // is a row of its page, not an action of its header.
            Object::Effect { .. } => {}
            _ => return None,
        }
        tools.extend(self.opt_more(t, object, None, cx));
        Some(
            div()
                .id("opt-title-actions")
                .flex()
                .flex_none()
                .items_center()
                .gap(px(t.spacing.xxs))
                .children(tools)
                .into_any_element(),
        )
    }

    /// `Remove` of the title: the first press arms it (red, its tooltip says to press again), the
    /// second removes.
    fn remove_tool(
        &self,
        object: &Object,
        armed: bool,
        (usable, reason): (bool, &str),
        name: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = cx.entity();
        let object = object.clone();
        let button = Button::new("opt-remove", "Remove")
            .small()
            .disabled(!usable)
            .on_click(move |_, cx| {
                let object = object.clone();
                entity.update(cx, |shell, cx| shell.opt_press_remove(object, cx));
            });
        // The word says the gesture; only the refusal and the second press add to it.
        if !usable {
            button.ghost().tooltip(reason.to_owned()).into_any_element()
        } else if armed {
            button
                .danger()
                .tooltip(format!("Press again to remove {name}"))
                .into_any_element()
        } else {
            button.ghost().into_any_element()
        }
    }

    /// What the `⋯` of the title of a Bar, a Dock or a placed module holds: what its words leave.
    /// A Bar or a Dock: `Duplicate`, `Add a new dock`. A placed module: `Manage applications` for the applications of
    /// a Dock, then `Reset this module on Top bar`. Each entry takes the next of the `focus` handles.
    fn opt_title_more_entries(
        &mut self,
        object: &Object,
        focus: &[FocusHandle],
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let entity = cx.entity();
        let mut handles = focus.iter().cloned();
        let mut items: Vec<AnyElement> = Vec::new();
        match object {
            Object::Instance { kind, name } => {
                let (kind, name) = (*kind, name.clone());
                items.push(
                    entry("opt-duplicate", "Duplicate", DUPLICATE_ICON, handles.next())
                        .on_click(move |window, cx| {
                            let name = name.clone();
                            entity.update(cx, |shell, cx| {
                                shell.opt_menu_gesture(window, cx, |shell, _, cx| {
                                    shell.opt_duplicate(kind, &name, cx)
                                })
                            });
                        })
                        .into_any_element(),
                );
                // Another Dock is the business of the page of the Docks; from a Dock it is under
                // `⋯`.
                let entity = cx.entity();
                items.push(
                    entry(
                        "opt-add-object",
                        loof_settings_model::column::add_label(kind),
                        Icon::Plus,
                        handles.next(),
                    )
                    .on_click(move |window, cx| {
                        entity.update(cx, |shell, cx| {
                            shell.opt_menu_gesture(window, cx, |shell, _, cx| {
                                shell.opt_ui(cx, |ui| ui.menu = false);
                                shell.open_add_object(kind, cx)
                            })
                        });
                    })
                    .into_any_element(),
                );
            }
            Object::Module {
                kind,
                instance,
                module_type,
                ..
            } => {
                if *kind == ObjectKind::Dock && module_type == "applications" {
                    let (entity, name) = (entity.clone(), instance.clone());
                    items.push(
                        entry(
                            "opt-manage",
                            "Manage applications",
                            Icon::NavDocks,
                            handles.next(),
                        )
                        .on_click(move |window, cx| {
                            entity.update(cx, |shell, cx| shell.opt_manage(&name, window, cx));
                        })
                        .into_any_element(),
                    );
                }
                let on = self.carve_selection_title(&loof_settings_model::carve::Selection::new(
                    Object::instance(*kind, instance.clone()),
                ));
                let object = object.clone();
                items.push(
                    entry(
                        "opt-reset-module",
                        &reset_module_words(&on),
                        Icon::Undo,
                        handles.next(),
                    )
                    .on_click(move |window, cx| {
                        let object = object.clone();
                        entity.update(cx, |shell, cx| {
                            shell.opt_menu_gesture(window, cx, |shell, _, cx| {
                                shell.carve.options.menu = false;
                                shell.opt_reset_module(&object, cx)
                            })
                        });
                    })
                    .into_any_element(),
                );
            }
            _ => {}
        }
        items
    }

    /// `Reset this module on Top bar`: its options there and its own appearance go, as unsaved
    /// changes.
    pub(crate) fn opt_reset_module(&mut self, object: &Object, cx: &mut Context<Self>) {
        if self.refuse_while_trying_on(cx) {
            return;
        }
        if self.settings.reset_module_here(object) {
            self.changed(cx);
        }
        cx.notify();
    }
    /// The entries of the menu of `object`, opened `from` its `⋯` or its row on the root, and how many
    /// of the `focus` handles they took: one per entry that can be used, in order.
    pub(super) fn opt_object_entries(
        &mut self,
        object: &Object,
        from: MenuFrom,
        focus: &[FocusHandle],
        cx: &mut Context<Self>,
    ) -> (Vec<AnyElement>, usize) {
        let armed = self.carve.options.armed.as_ref() == Some(object);
        match object {
            // The `⋯` of the title holds what its words leave (owner's review of 20 Nov).
            Object::Instance { .. } | Object::Module { .. } if from == MenuFrom::More => {
                let entries = self.opt_title_more_entries(object, focus, cx);
                let taken = entries.len().min(focus.len());
                (entries, taken)
            }
            Object::Instance { kind, name } => {
                self.instance_entries(*kind, name, InstanceMenu::Carve, armed, focus, cx)
            }
            Object::Effect { id } if from == MenuFrom::More => {
                let entries = self.opt_effect_menu(id, focus, cx);
                let taken = entries.len().min(focus.len());
                (entries, taken)
            }
            _ => (Vec::new(), 0),
        }
    }

    /// The entries of a Status bar or a Dock, the same wherever its menu opens: its `⋯` and its row
    /// on the root of Carve, its place on Home's map and its chip under it. Carve has
    /// `Rename` first; Home has none (a name is a field, and the fields live in Carve) but has
    /// `Place` after the standby. `armed`: its `Remove` waits for the second press. How many
    /// of the `focus` handles they took: one per entry that can be used, in order.
    ///
    /// The guards are those of the object: the last one on the desktop that can be seen is
    /// neither put in standby nor removed, and an object whose screen is missing does not count
    /// ([`loof_settings_model::SettingsModel::unseen_instances`]).
    pub(crate) fn instance_entries(
        &mut self,
        kind: ObjectKind,
        name: &str,
        menu: InstanceMenu,
        armed: bool,
        focus: &[FocusHandle],
        cx: &mut Context<Self>,
    ) -> (Vec<AnyElement>, usize) {
        let entity = cx.entity();
        let name = name.to_owned();
        let mut handles = focus.iter().cloned();
        let mut taken = 0;
        let mut next_focus = |usable: bool| {
            let handle = usable.then(|| handles.next()).flatten();
            taken += usize::from(handle.is_some());
            handle
        };
        let mut items: Vec<AnyElement> = Vec::new();
        let unseen = self.settings.unseen_instances(&self.objects.info);
        let draft = self.settings.config().draft();
        let can_remove = objects::can_delete_this_instance(draft, kind, &name, &unseen);
        // Not removable for want of another surface, or because it is the last one on the desktop
        // that can be seen while the others are in standby or without their screen.
        let remove_reason = if objects::can_delete_instance(draft) {
            LAST_ON_THE_DESKTOP
        } else {
            "At least one Bar or Dock is required"
        };
        let held = objects::instance_in_standby(draft, kind, &name);
        let can_standby = held || objects::can_put_in_standby(draft, kind, &name, &unseen);
        // A gesture of the menu, where the menu is.
        let act = |act: InstanceAct| {
            let (entity, name) = (entity.clone(), name.clone());
            move |window: &mut gpui::Window, cx: &mut gpui::App| {
                let name = name.clone();
                entity.update(cx, |shell, cx| match menu {
                    InstanceMenu::Carve => {
                        shell.opt_menu_gesture(window, cx, |shell, _, cx| match act {
                            InstanceAct::Duplicate => shell.opt_duplicate(kind, &name, cx),
                            InstanceAct::Standby(standby) => {
                                shell.opt_instance_standby(kind, &name, standby, cx)
                            }
                            InstanceAct::Remove => {
                                shell.opt_press_remove(Object::instance(kind, name.clone()), cx)
                            }
                            InstanceAct::Place => {}
                        })
                    }
                    InstanceMenu::Home => shell.home_menu_act(act, window, cx),
                });
            }
        };
        if menu == InstanceMenu::Carve {
            items.push(
                entry("opt-rename", "Rename", Icon::Edit, next_focus(true))
                    .on_click({
                        let (entity, name) = (entity.clone(), name.clone());
                        move |window, cx| {
                            let name = name.clone();
                            entity.update(cx, |shell, cx| {
                                shell.opt_start_rename(kind, name, cx);
                                shell.opt_focus_rename(window, cx);
                            });
                        }
                    })
                    .into_any_element(),
            );
        }
        items.push(
            entry(
                "opt-duplicate",
                "Duplicate",
                DUPLICATE_ICON,
                next_focus(true),
            )
            .tooltip(format!("Duplicate {name}"))
            .on_click(act(InstanceAct::Duplicate))
            .into_any_element(),
        );
        // The gesture of a module in standby, for the object itself.
        let (word, icon, tooltip) = if held {
            (
                BACK_ON_THE_DESKTOP,
                Icon::Back,
                format!("Show {name} on the desktop again, where it was"),
            )
        } else if can_standby {
            (
                "Turn off",
                Icon::Moon,
                format!("Keep {name} declared, but off the desktop"),
            )
        } else {
            ("Turn off", Icon::Moon, LAST_ON_THE_DESKTOP.to_owned())
        };
        items.push(
            entry("opt-standby", word, icon, next_focus(can_standby))
                .disabled(!can_standby)
                .tooltip(tooltip)
                .on_click(act(InstanceAct::Standby(!held)))
                .into_any_element(),
        );
        // Home's own: the keyboard's way to the drag of an object onto an edge.
        if menu == InstanceMenu::Home {
            items.push(
                entry("opt-place", PLACE, Icon::Inspect, next_focus(true))
                    .tooltip(format!("Choose a screen and an edge for {name}"))
                    .on_click(act(InstanceAct::Place))
                    .into_any_element(),
            );
        }
        let focus = next_focus(can_remove);
        items.push(self.remove_item(
            armed,
            (can_remove, remove_reason),
            &name,
            focus,
            act(InstanceAct::Remove),
        ));
        (items, taken)
    }
    /// The entries of the menu of a placed module: `Manage applications` first for the applications
    /// of a Dock, then `Put in standby` or `Back on the bar`, then `Remove …`. The same in `⋯` and on
    /// a chip of the band (`on_chip`), where a gesture leaves the page of the object as it is.
    /// Each entry takes the next of the `focus` handles, for the arrows.
    pub(super) fn opt_module_entries(
        &mut self,
        object: &Object,
        armed: bool,
        on_chip: bool,
        focus: &[FocusHandle],
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Object::Module {
            kind,
            instance,
            zone,
            index,
            module_type,
        } = object
        else {
            return Vec::new();
        };
        let entity = cx.entity();
        let mut handles = focus.iter().cloned();
        let mut next_focus = move || handles.next();
        let mut items: Vec<AnyElement> = Vec::new();
        let label = self.obj_module_label(module_type);
        let held = objects::occurrence_at(
            self.settings.config().draft(),
            *kind,
            instance,
            *zone,
            *index,
        )
        .is_some_and(|occurrence| occurrence.standby());
        // The pins of a Dock are those of its applications: the dialog is theirs.
        if *kind == ObjectKind::Dock && module_type == "applications" {
            items.push(
                entry(
                    "opt-manage",
                    "Manage applications",
                    Icon::NavDocks,
                    next_focus(),
                )
                .tooltip("Pin, group and order the applications of this Dock")
                .on_click({
                    let (entity, name) = (entity.clone(), instance.clone());
                    move |window, cx| {
                        let name = name.clone();
                        entity.update(cx, |shell, cx| {
                            if on_chip {
                                shell.opt_close_chip_menu(false, window, cx);
                            }
                            shell.opt_manage(&name, window, cx)
                        });
                    }
                })
                .into_any_element(),
            );
        }
        let (word, icon) = if held {
            (BACK_ON_THE_DESKTOP.to_owned(), Icon::Back)
        } else {
            ("Turn off".to_owned(), Icon::Moon)
        };
        items.push(
            entry("opt-standby", &word, icon, next_focus())
                .tooltip(if held {
                    format!("Show {label} on the desktop again, where it was")
                } else {
                    format!("Keep {label} declared, but off the desktop")
                })
                .on_click({
                    let (entity, object) = (entity.clone(), object.clone());
                    move |window, cx| {
                        let object = object.clone();
                        entity.update(cx, |shell, cx| {
                            if on_chip {
                                shell.opt_chip_standby(object, !held, window, cx);
                            } else {
                                shell.opt_menu_gesture(window, cx, |shell, _, cx| {
                                    shell.opt_standby(object, !held, cx)
                                });
                            }
                        });
                    }
                })
                .into_any_element(),
        );
        let remove_focus = next_focus();
        let press = {
            let object = object.clone();
            move |window: &mut gpui::Window, cx: &mut gpui::App| {
                let object = object.clone();
                entity.update(cx, |shell, cx| {
                    if on_chip {
                        shell.opt_chip_press_remove(object, window, cx);
                    } else {
                        shell.opt_menu_gesture(window, cx, |shell, _, cx| {
                            shell.opt_press_remove(object, cx)
                        });
                    }
                });
            }
        };
        items.push(self.remove_item(armed, (true, ""), &label, remove_focus, press));
        items
    }

    /// `Remove`: the first press arms it, the second removes (`press` is told of both). `usable`:
    /// whether it may, and if not the reason its tooltip gives; `focus`: the handle of the entry.
    fn remove_item(
        &self,
        armed: bool,
        (usable, reason): (bool, &str),
        name: &str,
        focus: Option<FocusHandle>,
        press: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
    ) -> AnyElement {
        // It names what it removes: a module and the object around it never share a label.
        let label = if armed {
            format!("Press again to remove {name}")
        } else {
            format!("Remove {name}")
        };
        let tooltip = if !usable {
            reason.to_owned()
        } else {
            label.clone()
        };
        let mut button = Button::new("opt-remove", label)
            .small()
            .icon(Icon::Trash)
            .disabled(!usable)
            .tooltip(tooltip)
            .on_click(press);
        if let Some(handle) = focus {
            button = button.focus_handle(handle);
        }
        if armed {
            button.danger().into_any_element()
        } else {
            button.ghost().into_any_element()
        }
    }

    // -----------------------------------------------------------------------------------------
    // Gestures
    // -----------------------------------------------------------------------------------------

    /// A press on `Remove` of the menu: the second press of a double click is not a confirmation.
    pub(crate) fn opt_press_remove(&mut self, object: Object, cx: &mut Context<Self>) {
        let options = &self.carve.options;
        if options.armed.as_ref() == Some(&object) && !confirms(options.armed_at, Instant::now()) {
            return;
        }
        self.opt_remove(object, cx);
    }

    /// `Remove`: arms the object, or removes it when it is armed. An instance leaves the draft
    /// with its references in the Effects draft; a module leaves its zone (live). Either way
    /// the removal ends with the menu shut and nothing armed: the object it leaves selected has a
    /// `Remove` of its own, which is not this one.
    pub(crate) fn opt_remove(&mut self, object: Object, cx: &mut Context<Self>) {
        self.opt_remove_from(object, false, cx);
    }

    /// [`Self::opt_remove`]; `stay`: the page of the object stays as it is (a chip of the band).
    pub(crate) fn opt_remove_from(&mut self, object: Object, stay: bool, cx: &mut Context<Self>) {
        if self.carve.options.armed.as_ref() != Some(&object) {
            self.carve.options.armed = Some(object);
            self.carve.options.armed_at = Some(Instant::now());
            self.opt_disarm_later(cx);
            cx.notify();
            return;
        }
        self.carve.options.menu = false;
        self.carve.options.row_menu = None;
        self.carve.options.armed = None;
        self.carve.options.armed_at = None;
        match object {
            Object::Instance { kind, name } => {
                if self
                    .settings
                    .delete_instance(kind, &name, &self.objects.info)
                {
                    self.changed(cx);
                    self.carve_select(Object::Root, cx);
                }
            }
            module @ Object::Module { .. } => self.remove_module(module, stay, cx),
            _ => {}
        }
    }

    /// `Remove Clock` of the right-click menu of the desktop: the module leaves its object at
    /// once, by the path of the editor's own `Remove` (live, a toast that offers `Undo`). The
    /// gesture on the desktop was the confirmation: nothing is armed. Anything but a module: nothing.
    pub(crate) fn opt_remove_now(&mut self, module: Object, cx: &mut Context<Self>) {
        if matches!(module, Object::Module { .. }) {
            self.carve.options.armed = None;
            self.carve.options.armed_at = None;
            self.remove_module(module, false, cx);
        }
    }

    /// `Add a module` of the right-click menu of the desktop: the Add popup of `object`
    /// opens with the next frame of the editor (`render_carve`), once the window shows its page.
    pub(crate) fn open_add_on_entry(
        &mut self,
        object: Object,
        _window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        self.carve.options.add_pending = Some(object);
        cx.notify();
    }

    /// A module leaves its zone (live), with the toast and its `Undo`.
    fn remove_module(&mut self, module: Object, stay: bool, cx: &mut Context<Self>) {
        let Object::Module {
            instance,
            zone,
            index,
            module_type,
            ..
        } = module
        else {
            return;
        };
        let request = DropRequest {
            surface: instance,
            module_type,
            from: (zone, index),
            to: None,
            to_surface: None,
            fate: Fate::Remove,
        };
        self.module_gesture_from(
            |settings| settings.apply_drop(&request).map(Into::into),
            stay,
            cx,
        );
    }

    /// `Put in standby` (`standby`) or `Back on the bar`: the module stays declared at its rank and
    /// stays selected. Live, with a toast that offers `Undo`.
    pub(crate) fn opt_standby(&mut self, object: Object, standby: bool, cx: &mut Context<Self>) {
        self.opt_standby_from(object, standby, false, cx);
    }

    /// [`Self::opt_standby`]; `stay`: the page of the object stays as it is (a chip of the band).
    pub(crate) fn opt_standby_from(
        &mut self,
        object: Object,
        standby: bool,
        stay: bool,
        cx: &mut Context<Self>,
    ) {
        let Object::Module {
            instance,
            zone,
            index,
            module_type,
            ..
        } = object
        else {
            return;
        };
        self.module_gesture_from(
            |settings| {
                if standby {
                    let request = DropRequest {
                        surface: instance,
                        module_type,
                        from: (zone, index),
                        to: None,
                        to_surface: None,
                        fate: Fate::Standby,
                    };
                    settings.apply_drop(&request).map(Into::into)
                } else {
                    let request =
                        PlaceRequest::back_on_the_bar(&instance, &module_type, (zone, index));
                    settings.apply_place(&request).map(Into::into)
                }
            },
            stay,
            cx,
        );
    }

    /// `Put in standby` (`standby`) or `Back on the desktop` of a Status bar or a Dock: it stays
    /// declared and selected, with everything it holds. Written in the draft; Save restarts the
    /// shell, as for adding or removing an object.
    pub(crate) fn opt_instance_standby(
        &mut self,
        kind: ObjectKind,
        name: &str,
        standby: bool,
        cx: &mut Context<Self>,
    ) {
        self.carve.options.menu = false;
        self.carve.options.row_menu = None;
        self.carve.options.armed = None;
        self.carve.options.armed_at = None;
        if self
            .settings
            .set_instance_standby(kind, name, standby, &self.objects.info)
        {
            self.changed(cx);
        }
        cx.notify();
    }

    /// `Duplicate`: the copy is selected.
    pub(crate) fn opt_duplicate(&mut self, kind: ObjectKind, name: &str, cx: &mut Context<Self>) {
        let copy = self.settings.duplicate_instance(kind, name);
        if let Some(copy) = copy {
            self.changed(cx);
            self.carve_select(Object::instance(kind, copy), cx);
        }
    }

    /// `Manage applications`: the dialog of the Dock opens over Carve's column (compact layout,
    /// `objects::manage`), whatever the page the old Objects route would have been. Esc or `Close`
    /// brings the column back as it was.
    pub(crate) fn opt_manage(
        &mut self,
        name: &str,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        self.carve.options.menu = false;
        self.obj_open_manage(name, window, cx);
    }

    // -----------------------------------------------------------------------------------------
    // Rename
    // -----------------------------------------------------------------------------------------

    /// `Rename`: opens the field on the current name, in place of the name in the title of the page
    /// of the object (from the title, or from its row on the root). Enter applies, Esc cancels.
    pub(crate) fn opt_start_rename(
        &mut self,
        kind: ObjectKind,
        name: String,
        cx: &mut Context<Self>,
    ) {
        let object = Object::instance(kind, name.clone());
        if self.carve.selection().object() != &object {
            self.carve_select(object, cx);
        }
        let input = cx.new(|cx| {
            let mut input = TextInput::new(cx)
                .with_max_chars(NAME_MAX)
                .with_placeholder("Name");
            input.set_value_at_start(&name, cx);
            input
        });
        let from = name.clone();
        cx.subscribe(
            &input,
            move |this, input, event: &TextInputEvent, cx| match event {
                TextInputEvent::Submitted => {
                    let raw = input.read(cx).value().to_owned();
                    this.opt_apply_rename(kind, &from, &raw, cx);
                }
                TextInputEvent::Cancelled => this.opt_ui(cx, |ui| ui.rename = None),
                TextInputEvent::Changed => this.opt_ui(cx, |ui| {
                    if let Some(rename) = ui.rename.as_mut() {
                        rename.error = None;
                    }
                }),
            },
        )
        .detach();
        self.opt_ui(cx, |ui| {
            ui.menu = false;
            ui.rename = Some(Rename {
                input,
                kind,
                name,
                error: None,
            });
        });
    }

    /// The keyboard goes to the rename field of the title.
    pub(crate) fn opt_focus_rename(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        if let Some(rename) = &self.carve.options.rename {
            rename.input.read(cx).focus(window);
        }
    }

    /// Applies the name: the model also moves the instance's references in the Effects draft.
    /// A refused name stays in the field with its reason.
    pub(crate) fn opt_apply_rename(
        &mut self,
        kind: ObjectKind,
        from: &str,
        raw: &str,
        cx: &mut Context<Self>,
    ) {
        match self.settings.rename_instance(kind, from, raw) {
            Ok(renamed) => {
                self.changed(cx);
                self.carve_select(Object::instance(kind, renamed), cx);
            }
            Err(error) => self.opt_ui(cx, |ui| {
                if let Some(rename) = ui.rename.as_mut() {
                    rename.error = Some(error);
                }
            }),
        }
    }

    /// The rename field and its two buttons, in place of the name in the title of the page.
    pub(crate) fn opt_rename_row(
        &mut self,
        t: &Tokens,
        rename: &Rename,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = cx.entity();
        let (kind, name) = (rename.kind, rename.name.clone());
        let apply = {
            let (entity, input, name) = (entity.clone(), rename.input.clone(), name.clone());
            Button::new("opt-rename-apply", "Rename")
                .primary()
                .small()
                .on_click(move |_, cx| {
                    let raw = input.read(cx).value().to_owned();
                    let name = name.clone();
                    entity.update(cx, |shell, cx| {
                        shell.opt_apply_rename(kind, &name, &raw, cx)
                    });
                })
        };
        let cancel = Button::new("opt-rename-cancel", "Cancel")
            .ghost()
            .small()
            .on_click(move |_, cx| {
                entity.update(cx, |shell, cx| shell.opt_ui(cx, |ui| ui.rename = None));
            });
        div()
            .id("opt-rename")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(t.spacing.xs))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(t.spacing.sm))
                    .child(div().flex_1().min_w_0().child(rename.input.clone()))
                    .child(apply)
                    .child(cancel),
            )
            .children(rename.error.map(|error| {
                div()
                    .text_size(px(t.typography.caption))
                    .text_color(t.colors.danger)
                    .child(SharedString::from(error.to_string()))
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use loof_settings_model::carve::Face;

    #[test]
    fn duplicate_shows_a_copy_and_not_the_layers() {
        assert_eq!(DUPLICATE_ICON, Icon::Duplicate);
        assert_ne!(DUPLICATE_ICON, Icon::Layers, "Layers is the Composition's");
    }

    #[test]
    fn the_more_ends_the_header_of_an_object_and_of_an_effect() {
        use loof_settings_model::objects::Zone;
        let dock = Object::instance(ObjectKind::Dock, "main-dock");
        let bar = Object::instance(ObjectKind::StatusBar, "top");
        let module = Object::module(
            ObjectKind::Dock,
            "main-dock",
            Zone::Center,
            0,
            "applications",
        );
        // Their actions and their `⋯` end the line of the header, an Effect's too.
        for object in [&dock, &bar, &module, &Object::effect("aura")] {
            assert!(has_actions(object), "{object:?}");
        }
        for object in [&dock, &bar, &module] {
            // One page, no faces.
            assert_eq!(object.faces(), &[Face::Look], "{object:?}");
        }
    }

    #[test]
    fn the_pages_and_what_has_no_action_have_no_more() {
        for object in [
            Object::Root,
            Object::Modules,
            Object::Composition,
            Object::Type {
                kind: ObjectKind::Dock,
            },
            Object::Launcher,
            Object::Popups,
            Object::AllModules,
        ] {
            assert!(!has_actions(&object), "{object:?}");
        }
    }

    #[test]
    fn the_tooltip_of_the_more_names_its_target() {
        assert_eq!(more_tooltip("main-dock"), "Actions for main-dock");
        assert_eq!(more_tooltip("Applications"), "Actions for Applications");
    }

    #[test]
    fn a_press_within_a_double_click_does_not_confirm_and_a_later_one_does() {
        let armed = Instant::now();
        assert!(!confirms(None, armed), "nothing was armed");
        assert!(!confirms(Some(armed), armed), "the same instant");
        assert!(!confirms(
            Some(armed),
            armed + DOUBLE_CLICK - Duration::from_millis(1)
        ));
        assert!(confirms(Some(armed), armed + DOUBLE_CLICK));
        assert!(confirms(Some(armed), armed + Duration::from_secs(2)));
    }
}
