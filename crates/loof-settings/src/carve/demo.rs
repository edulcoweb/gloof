//! Carve for the in-process captures (`LOOF_SETTINGS_GPUI_SHELL_DEMO=carve`, `carve-root`,
//! `carve-launcher`, `carve-edited`, `carve-recap` or `carve-recap-left-out`, with
//! `LOOF_SETTINGS_GPUI_OFFLINE=1`, `LOOF_SETTINGS_GPUI_OFFSCREEN=1` and
//! `LOOF_SETTINGS_GPUI_CAPTURE=<png>`), never active without them: `carve` is a Dock selected,
//! `carve-root` the Objects root, `carve-launcher` the Launcher (Look disabled), `carve-edited` a
//! Dock with a value modified, `carve-recap` the recap sheet over it with changes of several
//! objects and scopes, `carve-recap-left-out` the same with two of them unchecked,
//! `carve-recap-look-left-out` with one value of the Look unchecked,
//! `carve-root-resumed` the root after a Dock, which it offers to continue, `carve-find` the same
//! with the palette open on a search, `carve-level` a Dock asking what going narrower costs,
//! `carve-popups` the Popups, whose segment has more than two levels, `carve-tall` a Dock in a window
//! tall enough to show its parts in the flow, `carve-effect`, `-plain`, `-motion` the page of an Effect
//! (Dock app response with a situation open, Dock organic motion, Popup motion, whose
//! `-motion-funnel`, `-motion-exit` and `-motion-origin` show the Funnel of the Magic lamp, the exit
//! of the Spiral set apart and the modal of the origin; `carve-effect-play:
//! launch=ripple@700,focus=press@325!` and
//! `carve-effect-liquid-play:character=honey@900` (a card plays its row of icons, then the popup
//! from 4200 ms; `carve-effect-liquid-popups` is its page once it took the Flyouts and the Panels,
//! `carve-effect-liquid-bars` once it took one Bar and the Flyouts) the same with
//! the animated cards frozen at a moment of their demonstration, for the design review, see
//! [`super::options::effect::Play`]); `carve-effect-weather` is the page of Weather, wind,
//! rain and lightning on, and `carve-effect-weather-play:wind=gust@3600,rain=rain@2600,
//! flash=flash@950` the same with its cards frozen; `carve-effect-only` on
//! the level of an instance, `carve-effect-level` asking what that costs, `carve-effect-menu` its `⋯`,
//! `carve-standby-row` a Dock with two modules in standby (the `STANDBY` row), `carve-standby-banner`
//! one of them selected (`In standby · not on your desktop`), `carve-standby-menu` the `⋯` of a
//! module on the bar (`Put in standby`, `Remove`), `carve-place` the card of a Place (`Place
//! Battery`, `Click a zone on main-dock.`) over a Dock, Pick lit, `carve-standby-place` the
//! same for the Systray in standby (`Place` on its banner), `carve-library-add` the sheet of the
//! Battery in the Library panel (its `Add`), `carve-library-add-grey` the one of the Active window,
//! which the only Status bar has already, and `carve-library-place` the card of that `Add`;
//! `carve-tall-bar`, `carve-tall-module` and `carve-tall-applications` the Options of a Status bar, of
//! a module of it and of the applications of a Dock in a window tall enough to show every row;
//! `carve-toast` a Dock with the toast of a gesture (two lines and its `Undo`) above the footer,
//! `carve-toast-recap` the same over the recap sheet, `carve-modules` the list of the modules
//! (`Shared by all modules`, `On desktop`, `In standby`, `Not placed`) and `carve-modules-find` the
//! same with `Find a module` typed, `carve-composition` the `Composition` page (the base Theme, the
//! layers in the order they apply, one aimed at an object, one off, and a layer just started),
//! `carve-composition-update` the same with an update waiting for the base and for a layer and
//! the bubble of the mark of the base shown, and `carve-module-neighbours` a placed module with the
//! `▾` of
//! its object open (the other modules, standby included), `carve-object-neighbours` a Dock with
//! its `▾` open (the other objects). `carve` itself shows the band of the modules under the
//! Dock's `Look`. The band: `carve-band` a Dock on `Look` with two modules in standby,
//! `carve-band-options` the same on `Options`, `carve-band-part` the page of its `Items`,
//! `carve-band-many` a Dock with more modules than a line holds (it scrolls sideways, a fade on the
//! edge), `carve-band-bar` and `carve-band-bar-many` a Status bar, `carve-chip-menu` the menu of a
//! chip opened from the keyboard, `carve-chip-menu-apps` the one of the applications of a Dock
//! (`Manage applications` first), `carve-chip-menu-armed` its `Remove` armed, and
//! `carve-chip-standby` the page of the Dock just after `Put in standby` from that menu (the toast
//! with `Undo`, `1 change`). `carve-band-folded` the band folded to its head (`Modules · 3`) and
//! `carve-band-empty` a Dock with no module (no line, `No module yet`).
//!
//! The off-screen window is not switched (no style change, nothing moves onto a screen): the
//! shell takes the compact render branch, the window answers the compact frame messages (no
//! non-client area) and takes Carve's opening size, so the capture shows what the popup draws.
//!
//! With `LOOF_SETTINGS_GPUI_EXTENDED=1` the same scenario is drawn on the page Carve of the full
//! window: the sidebar and the editor next to it, at the size `LOOF_SETTINGS_GPUI_WINDOW`
//! gives the window, which the scenario does not resize.

use std::time::Duration;

use gpui::{Context, Window};
use loof_settings_model::carve::{Face, Object, Selection};
use loof_settings_model::cost::Cost;
use loof_settings_model::nav::ObjectKind;
use loof_settings_model::objects::{self, Zone};
use loof_settings_model::options::AddPlan;
use loof_settings_model::route::LibraryTab;
use serde_json::json;

use crate::app::Shell;
use crate::frame::{self, COMPACT_SIZE, Mode};
use crate::objects::Target;

/// A configuration value a draft is made of, in `carve-edited`.
const EDITED_SETTING: &str = "dock.defaults.thickness";
/// The height of `carve-tall`.
const TALL_HEIGHT: f32 = 1500.;
/// The Dock the scenarios select.
const DOCK: &str = "main-dock";
/// What `carve-band-many` adds to the end of the object: more than a line of the band holds.
const MANY: [&str; 8] = [
    "bat",
    "net",
    "vol",
    "bluetooth",
    "brightness",
    "mic",
    "weather",
    "media",
];

/// The Objects snapshot with a library that gives `Composition` something to show: two Themes, three
/// layers on the desktop (everywhere, aimed at a Dock, aimed at the Status bars), one that is off but
/// keeps its target, and a layer just started in the draft.
fn load_composition(shell: &mut Shell, with_update: bool, cx: &mut Context<Shell>) {
    crate::objects::demo::load_snapshot(shell, cx);
    let mut appearance = crate::offline::demo_snapshot().appearance;
    appearance["library"]["themes"] = json!([
        { "id": "gloof", "name": "Gloof", "kind": "base", "revision": "demo", "values": {},
          "undeletable": true, "provenance": { "source": "bundled" } },
        { "id": "night", "name": "Night", "kind": "base", "revision": "demo", "values": {} },
        { "id": "wide-dock", "name": "Wide dock", "kind": "layer", "revision": "demo",
          "provenance": { "source": "bundled" },
          "values": { "dock.items.icon-size": "48px", "dock.items.gap": "10px" } },
        { "id": "frosted-dock", "name": "Frosted dock", "kind": "layer", "revision": "demo",
          "values": { "dock.background.grain.opacity": "0.5", "dock.background.blur-radius": "48px" } },
        { "id": "quiet-bar", "name": "Quiet bar", "kind": "layer", "revision": "demo",
          "values": { "bar.background.grain.opacity": "0.8" } },
        { "id": "tall-dock", "name": "Tall dock", "kind": "layer", "revision": "demo",
          "values": { "dock.items.icon-size": "64px" } }
    ]);
    if with_update {
        // gloof ships a newer Gloof (the user changed one of its colours) and a newer Wide dock.
        appearance["library"]["themes"][0]["version"] = json!("1.0.0");
        appearance["library"]["themes"][0]["values"] =
            json!({ "palette.primary.500": "#8a6fd0", "palette.primary.600": "#a975b1" });
        appearance["library"]["themes"][0]["update"] = json!({
            "from": "1.0.0", "to": "1.0.0", "shipped_in": "0.1.0-beta.11",
            "changes": [
                { "key": "palette.primary.600", "before": "#a975b1", "after": "#9d6dd8" },
                { "key": "shape.radius", "before": null, "after": "10px" }
            ],
            "kept": [
                { "key": "palette.primary.500", "yours": "#8a6fd0", "proposed": "#b853ca" }
            ]
        });
        appearance["library"]["themes"][2]["update"] = json!({
            "from": "1.0.0", "to": "1.0.0", "shipped_in": "0.1.0-beta.11",
            "changes": [ { "key": "dock.items.gap", "before": "10px", "after": "12px" } ],
            "kept": []
        });
    }
    appearance["library"]["active_theme"] = json!("gloof");
    appearance["library"]["active_layers"] = json!(["wide-dock", "frosted-dock", "quiet-bar"]);
    appearance["library"]["layer_targets"] = json!({
        "frosted-dock": [DOCK],
        "quiet-bar": ["type:bar"],
        "tall-dock": [DOCK]
    });
    let _ = shell.settings.adopt_appearance(&appearance, None);
    shell.settings.start_new_layer();
    shell.changed(cx);
}

/// `LOOF_SETTINGS_GPUI_EXTENDED`: the scenarios are drawn in the full window, not in the column.
pub fn extended_requested() -> bool {
    std::env::var_os("LOOF_SETTINGS_GPUI_EXTENDED").is_some()
}

/// Puts the shell in Carve. `true` if `name` is a Carve scenario.
pub fn apply(shell: &mut Shell, name: &str, window: &mut Window, cx: &mut Context<Shell>) -> bool {
    // `carve-effect-play:…` is the page of an Effect with its animated cards frozen.
    let played = super::options::effect::demo_play(name);
    let name = played.as_ref().map_or(name, |play| play.page);
    if !matches!(
        name,
        "carve"
            | "carve-root"
            | "carve-launcher"
            | "carve-edited"
            | "carve-recap"
            | "carve-recap-left-out"
            | "carve-recap-look-left-out"
            | "carve-root-resumed"
            | "carve-find"
            | "carve-level"
            | "carve-popups"
            | "carve-tall"
            | "carve-effect"
            | "carve-effect-plain"
            | "carve-effect-window"
            | "carve-effect-motion"
            | "carve-effect-motion-funnel"
            | "carve-effect-motion-exit"
            | "carve-effect-motion-mirror"
            | "carve-effect-motion-slide"
            | "carve-effect-motion-window"
            | "carve-effect-motion-origin"
            | "carve-effect-liquid"
            | "carve-effect-liquid-popups"
            | "carve-effect-liquid-bars"
            | "carve-effect-weather"
            | "carve-effect-only"
            | "carve-effect-level"
            | "carve-effect-menu"
            | "carve-standby-row"
            | "carve-standby-banner"
            | "carve-standby-menu"
            | "carve-place"
            | "carve-standby-place"
            | "carve-library-add"
            | "carve-library-add-grey"
            | "carve-library-place"
            | "carve-tall-bar"
            | "carve-tall-module"
            | "carve-tall-applications"
            | "carve-toast"
            | "carve-toast-recap"
            | "carve-modules"
            | "carve-modules-find"
            | "carve-composition"
            | "carve-composition-update"
            | "carve-module-neighbours"
            | "carve-object-neighbours"
            | "carve-band"
            | "carve-band-options"
            | "carve-band-part"
            | "carve-band-many"
            | "carve-band-bar"
            | "carve-band-bar-many"
            | "carve-chip-menu"
            | "carve-chip-menu-apps"
            | "carve-chip-menu-armed"
            | "carve-chip-standby"
            | "carve-band-folded"
            | "carve-band-empty"
    ) {
        return false;
    }
    if name == "carve-place" || name.starts_with("carve-library") || name.starts_with("carve-tall-")
    {
        // The Objects snapshot: a Dock with modules, and a Battery to place.
        crate::objects::demo::load_snapshot(shell, cx);
    } else if matches!(name, "carve-composition" | "carve-composition-update") {
        load_composition(shell, name == "carve-composition-update", cx);
    } else if name.starts_with("carve-standby")
        || name.starts_with("carve-modules")
        || (name.starts_with("carve-band") && !name.starts_with("carve-band-bar"))
        || name.starts_with("carve-chip-menu")
        || matches!(name, "carve-module-neighbours" | "carve-object-neighbours")
    {
        // The Objects snapshot, with two modules of the Dock in standby.
        crate::objects::demo::load_snapshot(shell, cx);
        shell.obj_edit_config(
            |config, _| {
                for (zone, index) in [(Zone::Center, 2), (Zone::End, 0)] {
                    objects::set_module_standby(config, ObjectKind::Dock, DOCK, zone, index, true);
                }
            },
            cx,
        );
    } else if name == "carve-chip-standby" || name.starts_with("carve-band-bar") {
        crate::objects::demo::load_snapshot(shell, cx);
    }
    if name.ends_with("-many") {
        // More modules than a line of the band holds: it scrolls sideways.
        let (kind, instance) = if name.starts_with("carve-band-bar") {
            (ObjectKind::StatusBar, "top")
        } else {
            (ObjectKind::Dock, DOCK)
        };
        shell.obj_edit_config(
            |config, _| {
                for module in MANY {
                    objects::add_module(config, kind, instance, Zone::End, module);
                }
            },
            cx,
        );
    }
    let extended = extended_requested();
    if extended {
        shell.set_mode(Mode::Full);
        shell.show_carve_page();
    } else {
        shell.set_mode(Mode::Compact);
    }
    if matches!(name, "carve-root-resumed" | "carve-find") {
        shell
            .carve
            .select(Selection::new(Object::instance(ObjectKind::Dock, DOCK)));
        shell.carve.note_selection();
    }
    shell.carve.select(match name {
        // The root of `Options` is the list of the objects (the root of `Look` is the recipe).
        "carve-root" => Selection::root().with_face(loof_settings_model::carve::Face::Options),
        "carve-root-resumed" | "carve-find" => Selection::root(),
        "carve-launcher" => Selection::new(Object::Launcher),
        "carve-modules" | "carve-modules-find" => Selection::new(Object::Modules),
        "carve-composition" | "carve-composition-update" => Selection::new(Object::Composition),
        "carve-module-neighbours" => Selection::new(Object::module(
            ObjectKind::Dock,
            DOCK,
            Zone::Center,
            1,
            "separator",
        )),
        "carve-popups" => Selection::new(Object::Popups),
        "carve-effect" | "carve-effect-only" | "carve-effect-level" | "carve-effect-menu" => {
            Selection::new(Object::effect("gloof-dock-app-response"))
        }
        "carve-effect-plain" | "carve-effect-window" => {
            Selection::new(Object::effect("gloof-dock-organic-motion"))
        }
        "carve-effect-motion"
        | "carve-effect-motion-funnel"
        | "carve-effect-motion-exit"
        | "carve-effect-motion-mirror"
        | "carve-effect-motion-slide"
        | "carve-effect-motion-window"
        | "carve-effect-motion-origin" => Selection::new(Object::effect("gloof-surface-motion")),
        "carve-effect-liquid" | "carve-effect-liquid-popups" | "carve-effect-liquid-bars" => {
            Selection::new(Object::effect("gloof-liquid"))
        }
        "carve-effect-weather" => Selection::new(Object::effect("gloof-weather")),
        "carve-standby-row" | "carve-place" => {
            Selection::new(Object::instance(ObjectKind::Dock, DOCK)).with_face(Face::Options)
        }
        // The Systray, in standby; the Separator beside it is on the bar.
        "carve-standby-banner" | "carve-standby-place" => Selection::new(Object::module(
            ObjectKind::Dock,
            DOCK,
            Zone::Center,
            2,
            "systray",
        ))
        .with_face(Face::Options),
        "carve-band-options" => {
            Selection::new(Object::instance(ObjectKind::Dock, DOCK)).with_face(Face::Options)
        }
        "carve-band-part" => {
            let mut part = Selection::new(Object::instance(ObjectKind::Dock, DOCK));
            part.descend_part("dock.items");
            part
        }
        "carve-band-bar" | "carve-band-bar-many" => {
            Selection::new(Object::instance(ObjectKind::StatusBar, "top"))
        }
        "carve-band-empty" => Selection::new(Object::instance(ObjectKind::Dock, "side-dock")),
        "carve-tall-bar" => {
            Selection::new(Object::instance(ObjectKind::StatusBar, "top")).with_face(Face::Options)
        }
        "carve-tall-module" => Selection::new(Object::module(
            ObjectKind::StatusBar,
            "top",
            Zone::End,
            0,
            "cpu",
        ))
        .with_face(Face::Options),
        "carve-tall-applications" => Selection::new(Object::module(
            ObjectKind::Dock,
            DOCK,
            Zone::Center,
            0,
            "applications",
        ))
        .with_face(Face::Options),
        "carve-standby-menu" => Selection::new(Object::module(
            ObjectKind::Dock,
            DOCK,
            Zone::Center,
            1,
            "separator",
        ))
        .with_face(Face::Options),
        _ => Selection::new(Object::instance(ObjectKind::Dock, DOCK)),
    });
    if name.starts_with("carve-recap") || name == "carve-toast-recap" {
        edit_everywhere(shell, cx);
    } else if name == "carve-edited" {
        let next = shell
            .settings
            .param_value(EDITED_SETTING)
            .ok()
            .and_then(|value| value.parse::<f32>().ok())
            .map_or("77".to_owned(), |value| (value + 4.).to_string());
        shell.edit_param(EDITED_SETTING, &next, cx);
    }
    window.focus(&shell.root_focus);
    shell.look.level_prompt = matches!(name, "carve-level" | "carve-effect-level");
    shell.look.crumb_menu = matches!(name, "carve-module-neighbours" | "carve-object-neighbours");
    if name == "carve-modules-find" {
        shell
            .opt_find_field(window, cx)
            .update(cx, |input, cx| input.set_value_at_start("sys", cx));
    }
    shell.carve.options.menu = matches!(name, "carve-effect-menu" | "carve-standby-menu");
    if name.starts_with("carve-effect") {
        shell.carve.place.effect_from = Some((ObjectKind::Dock, DOCK.to_owned()));
        shell.carve.place.effect_only = name == "carve-effect-only";
        shell.carve.options.effect_open = match (&played, name) {
            (Some(play), _) => Some(play.situation.clone()),
            (None, name) if name.starts_with("carve-effect-motion") => None,
            (
                None,
                "carve-effect-plain"
                | "carve-effect-window"
                | "carve-effect-liquid"
                | "carve-effect-liquid-popups"
                | "carve-effect-liquid-bars"
                | "carve-effect-weather",
            ) => None,
            (None, _) => Some("attention".to_owned()),
        };
    }
    if name.starts_with("carve-effect-motion") {
        crate::effects::popup_motion::demo(shell, name, cx);
    }
    if matches!(
        name,
        "carve-effect-liquid" | "carve-effect-liquid-popups" | "carve-effect-liquid-bars"
    ) {
        // Liquid comes from the Theme, off in the offline one: on, its page shows its cards.
        shell.edit_effects(cx, |draft| {
            draft.set_effect_enabled("gloof-liquid", true);
        });
    }
    if name == "carve-effect-weather" {
        // Weather comes from the Theme, off in the offline one: on, with its three parts, its page
        // shows a card for each.
        shell.edit_effects(cx, |draft| {
            draft.set_effect_enabled("gloof-weather", true);
            for part in ["wind", "rain", "lightning"] {
                draft.set_parameter("gloof-weather", None, part, serde_json::Value::Bool(true));
            }
        });
    }
    if name == "carve-effect-liquid-bars" {
        // Liquid given one Bar beside every Dock, and the Flyouts: the section Bars with its
        // `Applies to` on `Specific Bars`, its Bar ticked.
        shell.edit_effects(cx, |draft| {
            draft.set_kind_scope(
                "gloof-liquid",
                loof_settings_model::effects::Target::Bar,
                loof_settings_model::effects::KindChoice::Specific,
            );
            draft.set_scope_presentation(
                "gloof-liquid",
                loof_style::popup_motion::PresentationKind::Flyout,
                true,
            );
        });
    }
    if name == "carve-effect-liquid-popups" {
        // Liquid takes the Flyouts and the Panels in the draft: their material becomes
        // liquid, while Popup motion keeps moving them.
        shell.edit_effects(cx, |draft| {
            for kind in [
                loof_style::popup_motion::PresentationKind::Flyout,
                loof_style::popup_motion::PresentationKind::Panel,
            ] {
                draft.set_scope_presentation("gloof-liquid", kind, true);
            }
        });
    }
    if name == "carve-effect-window" {
        // The window of the row `Scale` of the Magnification group, written here and not saved: its
        // Own block,
        // its Unsaved block and its `Undo`. After the page has settled.
        shell.edit_effects(cx, |draft| {
            draft.set_parameter(
                "gloof-dock-organic-motion",
                None,
                "magnification_scale",
                json!(1.6),
            );
        });
        cx.spawn(async move |shell, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1_500))
                .await;
            shell
                .update(cx, |shell, cx| {
                    shell.row_window_follow(
                        "rw-effect-gloof-dock-organic-motion-magnification_scale-common".into(),
                    );
                    cx.notify();
                })
                .ok();
        })
        .detach();
    }
    if name == "carve-composition-update" {
        // The bubble of the mark of the base, as hover or focus would show it.
        shell.carve.composition.pin_update_tip("gloof");
    }
    if name == "carve-tall" {
        shell.look.parts_loaded = true;
        shell.look.open_parts.insert("dock.items".to_owned());
    }
    if name == "carve-find" {
        shell.open_goto(window, cx);
        if let Some(goto) = &shell.goto {
            goto.set_query("opacity", cx);
        }
    }
    if name.starts_with("carve-toast") {
        // The toast of a gesture on a module, long enough for two lines, with its `Undo`.
        shell.toasts.update(cx, |toasts, cx| {
            toasts.push_with_action(
                loof_gpui_kit::toast::ToastKind::Success,
                "Battery moved to the Start zone of main-dock \u{b7} applied live",
                Duration::from_secs(600),
                "Undo",
                |_, _| {},
                cx,
            );
        });
    }
    if name.starts_with("carve-recap") || name == "carve-toast-recap" {
        shell.open_recap(cx);
        if name == "carve-recap-left-out" {
            // Two changes unchecked, as a user would: the sheet says how many it leaves out.
            let recap = shell.settings.recap();
            for item in recap
                .items
                .iter()
                .filter(|item| item.cost != Cost::Restart)
                .take(2)
            {
                shell.recap_toggle(&item.id, false, cx);
            }
        }
    }
    if name == "carve-recap-look-left-out" {
        // One value of the Look unchecked: the box of its line shows the dash.
        let id = loof_settings_model::RecapId::ThemeValue("icons.pack".to_owned());
        shell.recap_toggle(&id, false, cx);
    }
    if name == "carve-place" {
        place_card(shell, window, cx);
        // The column folds to its line; the full window keeps its size and says it in the foot.
        if !extended {
            super::options::demo::folded_for_capture(shell, cx);
        }
    }
    shell.carve.options.band.folded = name == "carve-band-folded";
    if let Some((zone, index, module_type)) = match name {
        "carve-chip-menu" | "carve-chip-menu-armed" | "carve-chip-standby" => {
            Some((Zone::Center, 1, "separator"))
        }
        "carve-chip-menu-apps" => Some((Zone::Center, 0, "applications")),
        _ => None,
    } {
        let module = Object::module(ObjectKind::Dock, DOCK, zone, index, module_type);
        let key = super::options::chip_key(zone, index);
        shell.opt_open_chip_menu(module.clone(), key, None, window, cx);
        if name == "carve-chip-menu-armed" {
            shell.opt_remove(module, cx);
            // Armed until the capture: the timer that disarms it after 2.4 s is no longer the last.
            shell.carve.options.arm_generation += 1;
            if let Some(menu) = shell.carve.options.band.menu.as_ref() {
                window.focus(&menu.entries[1]);
            }
        } else if name == "carve-chip-standby" {
            shell.opt_chip_standby(module, true, window, cx);
        }
    }
    if name == "carve-standby-place" {
        let object = shell.carve.selection().object().clone();
        shell.opt_place_standby(object, window, cx);
    }
    if name.starts_with("carve-library") {
        // The Library lists the Modules once the core has said which are installed: none, here.
        shell.settings.adopt_modules(&json!({
            "available": true, "revision": "demo-modules", "modules": []
        }));
        shell.carve_open_library(cx);
        let module = if name == "carve-library-add-grey" {
            "active_window"
        } else {
            "bat"
        };
        shell.library_select(LibraryTab::Modules, Some(module), cx);
        if name == "carve-library-place" {
            shell.begin_library_place(module, window, cx);
        }
    }
    if !extended {
        frame::force_compact_rules(true);
    }
    let handle = shell.window;
    let tall = matches!(
        name,
        "carve-tall"
            | "carve-effect"
            | "carve-effect-motion"
            | "carve-effect-motion-funnel"
            | "carve-effect-motion-exit"
            | "carve-effect-motion-mirror"
            | "carve-effect-motion-slide"
            | "carve-effect-motion-window"
            | "carve-effect-motion-origin"
            | "carve-effect-liquid"
            | "carve-effect-liquid-popups"
            | "carve-effect-liquid-bars"
            | "carve-standby-row"
    ) || name.starts_with("carve-tall-");
    let linked = name.starts_with("carve-recap")
        || name.starts_with("carve-toast")
        || name == "carve-place"
        || name.starts_with("carve-library")
        || name == "carve-standby-place"
        || tall;
    cx.spawn(async move |_, cx| {
        // After the off-screen window has taken its own size (`offscreen::park`).
        cx.background_executor()
            .timer(Duration::from_millis(900))
            .await;
        let Some(handle) = handle.downcast::<Shell>() else {
            return;
        };
        let Ok((hwnd, scale)) = handle.update(cx, |shell, window, cx| {
            // There is no core offline, and the link notices of the client say so: the sheet is
            // drawn as it is with the link up, its Save on.
            if linked {
                shell.conn.link = crate::model::Link::Connected;
                cx.notify();
            }
            (shell.frame.hwnd(), window.scale_factor())
        }) else {
            return;
        };
        if extended {
            return;
        }
        let size = if tall {
            (COMPACT_SIZE.0, TALL_HEIGHT)
        } else {
            COMPACT_SIZE
        };
        frame::resize_client(hwnd, size, scale);
    })
    .detach();
    cx.notify();
    true
}

/// `Placing Battery · Click a zone · Cancel`: the popup of the Dock, a click on the row of the Battery
/// (the first row when the Dock does not offer one), Pick lit by it, the column folded to its line.
fn place_card(shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
    shell.opt_open_add(Object::instance(ObjectKind::Dock, DOCK), window, cx);
    let selection = shell.carve.selection().clone();
    if let AddPlan::Modules(plan) = shell.settings.add_plan(&selection, &shell.objects.info) {
        let module = plan.entry("battery").or_else(|| plan.entries.first());
        if let Some(module) = module.map(|entry| entry.module_type.clone()) {
            shell.opt_place_module(&plan, &module, window, cx);
        }
    }
}

/// Changes of several objects and scopes, in the three documents: a Dock, all the Docks, a module
/// added to the Dock, a Theme value and a new Dock (which restarts the shell).
fn edit_everywhere(shell: &mut Shell, cx: &mut Context<Shell>) {
    let dock = Target::Instance(ObjectKind::Dock, DOCK.to_owned());
    shell.obj_write_field(&dock, "thickness", Some(json!(96)), cx);
    shell.edit_param(EDITED_SETTING, "120", cx);
    shell.obj_edit_config(
        |config, _| {
            objects::add_module(config, ObjectKind::Dock, DOCK, Zone::Center, "network");
        },
        cx,
    );
    // Three values of the Look: the sheet tells them as one line.
    shell.edit_param("palette.primary.500", "#3366ff", cx);
    shell.edit_param("icons.pack", "phosphor", cx);
    shell.edit_param("shape.radius", "12px", cx);
    shell.obj_add_instance(ObjectKind::Dock, cx);
}
