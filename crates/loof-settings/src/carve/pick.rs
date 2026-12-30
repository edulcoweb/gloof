//! Pick in Carve's chrome: the header's `Pick` toggle, the keyboard that
//! walks the outlined objects.
//!
//! What Pick means for the editor (the selection a click makes, the drop of a module, the outlines
//! the shell is asked for) is in [`crate::pick`]; this module is what Carve's window shows and hears.
//!
//! # Keyboard
//!
//! While Pick is on, and no sheet or field of Carve is open:
//!
//! | Key | Does |
//! | --- | --- |
//! | `Tab` · `Shift+Tab` | the next · previous object (Status bars, then Docks, wrapping) |
//! | `→` `↓` · `←` `↑` | the next · previous part of the object: the object itself, then each of its modules |
//! | `↓` · `↑` with the pointer on an object | the child · the parent of what lies under the pointer, as the wheel does |
//! | `Enter` | one level deeper: the object's first module, then the chip of a module |
//! | `Esc` | ends Pick, before any other layer |
//!
//! During a Place `Tab` and `Shift+Tab`, and the arrows, walk the three zones of the object,
//! `Enter` puts the module on the one the keyboard stands on and `Esc` ends the Place only; Pick is
//! ended by the next `Esc`, unless the Place had lit it. While a new object is placed the arrows and
//! `Tab` walk the free edges of the desktop, `Enter` puts the object on the one the keyboard stands
//! on, and `Esc` ends the Place with nothing written. The focus stays in Carve in both.
//!
//! `Tab`, `Shift+Tab` and `Esc` are taken in the capture phase of Carve's root, so they win over the
//! focus tour and over leaving Carve; the arrows and `Enter` only reach the root when the control that
//! has the keyboard did not use them (a segmented control keeps its arrows, a button its `Enter`).
//!
//! # Module types
//!
//! The shell names a module by its registry segment (`modules.active-window`, `dock.modules.tray`),
//! the configuration by its real type (`active_window`, `systray`). The model reconciles the two
//! ([`loof_settings_model::carve_pick`]): a selection holds the type of the draft, and the nodes of
//! the desktop are rebuilt from it where the shell is told what to outline.

use gpui::{AnyElement, Context, InteractiveElement, IntoElement, KeyDownEvent};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::focus::{Cancel, FocusNext, FocusPrev};
use loof_gpui_kit::icons::Icon;
use loof_ipc::pick::Target;
use loof_settings_model::carve::{Object, Selection, registry_module_segment};
use loof_settings_model::carve_pick::outline_of;
use loof_settings_model::nav::ObjectKind;
use loof_settings_model::objects::{self, Zone};
use loof_settings_model::registry::Registry;
use serde_json::Value;

use crate::app::Shell;
use crate::pick::TogglePick;

#[path = "pick_selftest.rs"]
pub(crate) mod selftest;

/// The shortcut shown in the tooltip of the header button.
pub(crate) const SHORTCUT: &str = "Ctrl+Alt+P";

// ---------------------------------------------------------------------------------------------
// The header
// ---------------------------------------------------------------------------------------------

impl Shell {
    /// The `Select` toggle of the header (`Select on desktop`, `Done` while on): with its label and tinted at rest, so that it reads as the main
    /// function of the editor, in the primary color while Pick is on. The keyboard goes to Carve's root with it, so that `Tab`, the arrows and `Esc` act on
    /// Pick.
    pub(crate) fn pick_button(&mut self, labelled: bool, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity();
        let root = self.root_focus.clone();
        // `Select` at rest, `Done` while it is on: the button says its gesture.
        // Short of room, its icon alone says it, its words in its tooltip (owner's review of 20 Nov).
        let active = self.picking.active;
        let words = crate::header_rules::Header::select_words(active);
        let button = if labelled {
            Button::new("carve-pick", words).icon(Icon::Inspect)
        } else {
            Button::icon_button("carve-pick", Icon::Inspect)
        };
        // At rest it is one more button; while Pick is on (or a Place, which is a Pick) it is lit:
        // orchid border and text on the same fill, never the orchid fill of `accent()`.
        button
            .lit(active)
            .small()
            // The feature keeps its whole name where the button is explained (owner's third review
            // of 20 Nov): the button says `Select`, its tooltip `Select on desktop`.
            .tooltip(match (labelled, active) {
                (true, true) => "Stop selecting on the desktop",
                (_, false) => "Select on desktop: click a bar, a dock or a module to open its page",
                (false, true) => words,
            })
            .shortcut(SHORTCUT)
            .on_click(move |window, cx| {
                window.focus(&root);
                entity.update(cx, |shell, cx| shell.toggle_pick(cx));
            })
            .into_any_element()
    }
}

// ---------------------------------------------------------------------------------------------
// The keyboard
// ---------------------------------------------------------------------------------------------

/// Carve's root, with the keys of Pick: `Ctrl+Alt+P`, and while Pick is on `Esc`, `Tab` and
/// `Shift+Tab` (capture phase), the arrows and `Enter` (bubble phase).
pub(crate) fn wire<E: InteractiveElement>(root: E, cx: &mut Context<Shell>) -> E {
    root.capture_action(cx.listener(|shell, _: &Cancel, _, cx| {
        // A Place first, then Pick: `Esc` takes back one thing at a time.
        if shell.picking.placing.is_some() {
            shell.end_place(cx);
            cx.stop_propagation();
        } else if shell.picking.placing_object.is_some() {
            shell.end_object_place(cx);
            cx.stop_propagation();
        } else if shell.goto.is_some() {
            // The search unfolded over the header folds first: its field has the key.
        } else if shell.picking.active && shell.carve.options.add.is_none() {
            // The Add popup is modal: its `Esc` closes it, Pick stays as it is. `Esc` is `Done`: the
            // form Pick was started from comes back.
            shell.end_select(cx);
            cx.stop_propagation();
        }
    }))
    .capture_action(cx.listener(|shell, _: &FocusNext, _, cx| {
        if shell.pick_tab(1, cx) {
            cx.stop_propagation();
        }
    }))
    .capture_action(cx.listener(|shell, _: &FocusPrev, _, cx| {
        if shell.pick_tab(-1, cx) {
            cx.stop_propagation();
        }
    }))
    .on_action(cx.listener(|shell, _: &TogglePick, _, cx| {
        // No effect behind the Add popup.
        if shell.carve.options.add.is_none() {
            shell.toggle_pick(cx);
        }
    }))
    .on_key_down(cx.listener(|shell, event: &KeyDownEvent, _, cx| {
        if shell.pick_key(event, cx) {
            cx.stop_propagation();
        }
    }))
}

impl Shell {
    /// Pick owns the keys only while it is on and nothing of Carve is asking for them: the recap
    /// sheet, the Add popup, the rename field.
    fn pick_keys_free(&self) -> bool {
        self.picking.active
            && !self.changes_open
            && self.carve.options.add.is_none()
            && self.carve.options.rename.is_none()
    }

    /// `Tab` (`delta` 1) or `Shift+Tab` (-1): the next object. True when Pick took the key.
    pub(crate) fn pick_tab(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        // During a Place the tour is the object's three zones, or the free edges of the desktop.
        if self.picking.placing.is_some() {
            self.place_step(delta, cx);
            return true;
        }
        if self.picking.placing_object.is_some() {
            self.place_object_step(delta, cx);
            return true;
        }
        if !self.pick_keys_free() {
            return false;
        }
        let next = loof_settings_model::carve_pick::cycle_object(
            self.settings.config().draft(),
            self.carve.selection(),
            delta,
        );
        if let Some(next) = next {
            self.pick_choose(next, cx);
        }
        true
    }

    /// The arrows and `Enter`. True when Pick took the key.
    pub(crate) fn pick_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let keystroke = &event.keystroke;
        // During a Place the arrows walk the zones like `Tab`, and `Enter` puts the module on the one
        // the keyboard stands on.
        if self.picking.placing.is_some() {
            if keystroke.modifiers.modified() {
                return false;
            }
            match keystroke.key.as_str() {
                "right" | "down" => self.place_step(1, cx),
                "left" | "up" => self.place_step(-1, cx),
                "enter" => self.place_here(cx),
                _ => return false,
            }
            return true;
        }
        // An object being placed: the arrows walk the free edges, `Enter` puts it on the one stood on.
        if self.picking.placing_object.is_some() {
            if keystroke.modifiers.modified() {
                return false;
            }
            match keystroke.key.as_str() {
                "right" | "down" => self.place_object_step(1, cx),
                "left" | "up" => self.place_object_step(-1, cx),
                "enter" => self.place_object_here(cx),
                _ => return false,
            }
            return true;
        }
        if !self.pick_keys_free() || keystroke.modifiers.modified() {
            return false;
        }
        // The pointer on an object: `↑` `↓` walk the chain under it, as the wheel does.
        if matches!(keystroke.key.as_str(), "up" | "down")
            && self.walk_hovered(keystroke.key == "up", cx)
        {
            return true;
        }
        let config = self.settings.config().draft();
        let next = match keystroke.key.as_str() {
            "right" | "down" => walk(config, self.carve.selection(), 1),
            "left" | "up" => walk(config, self.carve.selection(), -1),
            "enter" => deeper(config, self.settings.registry(), self.carve.selection()),
            _ => return false,
        };
        if let Some(next) = next {
            self.pick_choose(next, cx);
        }
        true
    }

    /// Selects what the keyboard chose, and tells the shell. The face is the one Carve is on.
    fn pick_choose(&mut self, selection: Selection, cx: &mut Context<Self>) {
        // Designated by the keyboard: its page stays in the column when Pick ends.
        self.note_designation();
        self.pick_select(selection, None, cx);
    }
}

/// The places of an object the arrows walk: the object itself, then each module in zone order,
/// except the ones in standby.
/// `delta` steps along them, wrapping. `None` when the selection is not an object of the desktop or
/// a module in it, or when there is nowhere to go.
pub(crate) fn walk(config: &Value, selection: &Selection, delta: isize) -> Option<Selection> {
    let (kind, name, here) = match selection.object() {
        Object::Instance { kind, name } => (*kind, name.as_str(), None),
        Object::Module {
            kind,
            instance,
            zone,
            index,
            ..
        } => (*kind, instance.as_str(), Some((*zone, *index))),
        _ => return None,
    };
    let mut places: Vec<(Option<(Zone, usize)>, Object)> =
        vec![(None, Object::instance(kind, name))];
    for zone in Zone::ALL {
        for occurrence in objects::occurrences(config, kind, name, zone) {
            // A module in standby is not on the desktop: the arrows pass it, unless it is where
            // they start from.
            if occurrence.standby() && here != Some((zone, occurrence.index)) {
                continue;
            }
            let object = Object::module(kind, name, zone, occurrence.index, occurrence.module_type);
            places.push((Some((zone, occurrence.index)), object));
        }
    }
    let at = places.iter().position(|(place, _)| *place == here)?;
    let count = isize::try_from(places.len()).ok()?;
    if count < 2 || delta == 0 {
        return None;
    }
    let to = (isize::try_from(at).ok()? + delta).rem_euclid(count);
    let (_, object) = places.into_iter().nth(usize::try_from(to).ok()?)?;
    // The object and its modules share the scope of the page.
    Some(
        Selection::new(object)
            .with_face(selection.face())
            .with_scope(selection.scope()),
    )
}

/// `Enter`: one level deeper. An object goes to its first module; a module goes to its chip, when
/// the page shows parts and the registry has a chip for the type.
pub(crate) fn deeper(
    config: &Value,
    registry: &Registry,
    selection: &Selection,
) -> Option<Selection> {
    match selection.object() {
        Object::Instance { .. } => {
            walk(config, selection, 1).filter(|next| matches!(next.object(), Object::Module { .. }))
        }
        Object::Module { module_type, .. } if selection.part().is_none() => {
            let chip = format!("modules.{}.chip", registry_module_segment(module_type));
            registry.node(&chip)?;
            let mut next = selection.clone();
            next.descend_part(&chip).then_some(next)
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------------
// Module types, and what to outline
// ---------------------------------------------------------------------------------------------

/// The one place the shell should outline for `selection` when no click named it. A module is
/// outlined by the node the host tags it with, which depends on the surface: the Status bar tags the
/// chip of a module (`modules.cpu.chip`), the Dock the module itself (`modules.cpu`, or
/// `dock.modules.tray` for the nodes it names apart), and the separator and the spacer carry their
/// own.
pub(crate) fn outline_target(selection: &Selection) -> Option<Target> {
    let candidates = outline_of(selection);
    let Object::Module {
        kind, module_type, ..
    } = selection.object()
    else {
        return candidates.into_iter().next();
    };
    if selection.part().is_some() {
        return candidates.into_iter().next();
    }
    // The model lists: the chip, the module, the node of the surface.
    let wanted = match (kind, module_type.as_str()) {
        (_, "separator") | (ObjectKind::Dock, "systray") => 2,
        (_, "spacer") | (ObjectKind::Dock, _) => 1,
        (ObjectKind::StatusBar, _) => 0,
    };
    candidates.get(wanted).or(candidates.first()).cloned()
}

#[cfg(test)]
mod tests {
    use loof_settings_model::carve::Face;
    use serde_json::json;

    use super::*;

    fn registry() -> Registry {
        Registry::from_value(&loof_registry::Registry.to_json()).expect("the compiled registry")
    }

    fn config() -> Value {
        json!({ "surface": [
            { "type": "bar", "name": "top", "edge": "top",
              "start": ["start", { "type": "active_window" }],
              "center": [],
              "end": ["cpu", "ram", { "type": "datetime" }] },
            { "type": "dock", "name": "main", "start": [], "center": ["applications", "systray"],
              "end": [] },
            { "type": "dock", "name": "empty" }
        ]})
    }

    fn bar(object: Object) -> Selection {
        Selection::new(object)
    }

    fn module(zone: Zone, index: usize, module_type: &str) -> Object {
        Object::module(ObjectKind::StatusBar, "top", zone, index, module_type)
    }

    #[test]
    fn the_arrows_walk_the_object_then_each_module_in_zone_order_and_wrap() {
        let config = config();
        let start = bar(Object::instance(ObjectKind::StatusBar, "top"));
        let mut seen = vec![start.clone()];
        let mut at = start.clone();
        for _ in 0..6 {
            at = walk(&config, &at, 1).expect("a next place");
            seen.push(at.clone());
        }
        let objects: Vec<_> = seen.iter().map(|s| s.object().clone()).collect();
        assert_eq!(
            objects,
            vec![
                Object::instance(ObjectKind::StatusBar, "top"),
                module(Zone::Start, 0, "start"),
                module(Zone::Start, 1, "active_window"),
                module(Zone::End, 0, "cpu"),
                module(Zone::End, 1, "ram"),
                module(Zone::End, 2, "datetime"),
                // The tour is a loop: after the last module, the object again.
                Object::instance(ObjectKind::StatusBar, "top"),
            ]
        );
        // Backwards from the object: the last module.
        assert_eq!(
            walk(&config, &start, -1).unwrap().object(),
            &module(Zone::End, 2, "datetime")
        );
    }

    #[test]
    fn the_arrows_pass_the_modules_in_standby_unless_they_start_there() {
        let mut config = config();
        objects::set_module_standby(
            &mut config,
            ObjectKind::StatusBar,
            "top",
            Zone::End,
            1,
            true,
        );
        let cpu = bar(module(Zone::End, 0, "cpu"));
        // From the CPU the next place is the date, not the RAM in standby.
        assert_eq!(
            walk(&config, &cpu, 1).unwrap().object(),
            &module(Zone::End, 2, "datetime")
        );
        let datetime = bar(module(Zone::End, 2, "datetime"));
        assert_eq!(
            walk(&config, &datetime, -1).unwrap().object(),
            &module(Zone::End, 0, "cpu")
        );
        // Selected from the `STANDBY` row, a module in standby still has a next place.
        let ram = bar(module(Zone::End, 1, "ram"));
        assert_eq!(
            walk(&config, &ram, 1).unwrap().object(),
            &module(Zone::End, 2, "datetime")
        );
        assert_eq!(
            walk(&config, &ram, -1).unwrap().object(),
            &module(Zone::End, 0, "cpu")
        );
    }

    #[test]
    fn the_arrows_have_nowhere_to_go_on_an_object_without_modules_or_on_other_selections() {
        let config = config();
        let empty = bar(Object::instance(ObjectKind::Dock, "empty"));
        assert_eq!(walk(&config, &empty, 1), None);
        assert_eq!(walk(&config, &Selection::root(), 1), None);
        assert_eq!(walk(&config, &bar(Object::Launcher), 1), None);
        let top = bar(Object::instance(ObjectKind::StatusBar, "top"));
        assert_eq!(walk(&config, &top, 0), None);
        // A module that is not in the draft is not on the tour.
        let gone = bar(module(Zone::End, 9, "cpu"));
        assert_eq!(walk(&config, &gone, 1), None);
    }

    #[test]
    fn the_arrows_keep_the_face_and_the_scope() {
        let config = config();
        let top = bar(Object::instance(ObjectKind::StatusBar, "top")).with_face(Face::Options);
        // A Bar is one page: its modules are too.
        assert_eq!(walk(&config, &top, 1).unwrap().face(), Face::Look);
        // Designated on the desktop, the Bar and its modules write for themselves only.
        let designated = bar(Object::instance(ObjectKind::StatusBar, "top")).designated();
        assert_eq!(
            walk(&config, &designated, 1).unwrap().scope(),
            designated.scope()
        );
    }

    #[test]
    fn enter_goes_from_the_object_to_its_first_module_then_to_the_chip() {
        let (config, registry) = (config(), registry());
        let top = bar(Object::instance(ObjectKind::StatusBar, "top"));
        let first = deeper(&config, &registry, &top).expect("the first module");
        assert_eq!(first.object(), &module(Zone::Start, 0, "start"));
        let cpu = bar(module(Zone::End, 0, "cpu"));
        let chip = deeper(&config, &registry, &cpu).expect("the chip");
        assert_eq!(chip.part(), Some("modules.cpu.chip"));
        // At the narrowest it stays, and an object without modules has nothing deeper.
        assert_eq!(deeper(&config, &registry, &chip), None);
        let empty = bar(Object::instance(ObjectKind::Dock, "empty"));
        assert_eq!(deeper(&config, &registry, &empty), None);
        // The page of a module always has its parts: an old `Options` changes nothing.
        let options = cpu.with_face(Face::Options);
        assert_eq!(deeper(&config, &registry, &options), Some(chip));
    }

    #[test]
    fn a_module_is_outlined_by_the_node_its_surface_tags() {
        let node = |selection: Selection| {
            let target = outline_target(&selection).expect("an outline");
            (target.node, target.instance)
        };
        // A Status bar tags the chip, by slot.
        assert_eq!(
            node(bar(module(Zone::End, 0, "cpu"))),
            ("modules.cpu.chip".to_owned(), Some("2:0".to_owned()))
        );
        // The name the registry gives, not the configuration's.
        assert_eq!(
            node(bar(module(Zone::Start, 1, "active_window"))).0,
            "modules.active-window.chip"
        );
        // A Dock tags the module itself, and the tray and the separator by the node of the surface.
        let dock = |zone, index, module_type: &str| {
            bar(Object::module(
                ObjectKind::Dock,
                "main",
                zone,
                index,
                module_type,
            ))
        };
        assert_eq!(node(dock(Zone::End, 0, "cpu")).0, "modules.cpu");
        assert_eq!(
            node(dock(Zone::Center, 1, "systray")),
            ("dock.modules.tray".to_owned(), Some("1:1".to_owned()))
        );
        assert_eq!(
            node(dock(Zone::Center, 0, "separator")).0,
            "dock.modules.separator"
        );
        // An object is its own node, with its name; the root and the Launcher outline nothing.
        assert_eq!(
            node(bar(Object::instance(ObjectKind::Dock, "main"))),
            ("dock".to_owned(), Some("main".to_owned()))
        );
        assert_eq!(outline_target(&Selection::root()), None);
        assert_eq!(outline_target(&bar(Object::Launcher)), None);
    }

    #[test]
    fn a_part_is_outlined_by_its_own_node() {
        let mut selection = bar(module(Zone::End, 0, "cpu"));
        assert!(selection.descend_part("modules.cpu.chip"));
        let target = outline_target(&selection).expect("an outline");
        assert_eq!(target.node, "modules.cpu.chip");
    }
}
