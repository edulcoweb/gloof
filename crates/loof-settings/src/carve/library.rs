//! The Library inside Carve: the column of Themes, Layers, Effects, Modules and Setups, the
//! same view as the Library page of Settings ([`Shell::render_library_panel`]), in the 400 px of the
//! compact window.
//!
//! It is one entry of the Options root (`Library ›`); the header says `‹ Library` and its back button
//! leads to Carve, `Esc` closes the sheet of an item first, then the panel. Nothing here edits:
//! the base, the layers and the Effects the panel switches are drafts of the composition and of the
//! Effects, covered by the one Save like every other change. A click on a Theme or an Effect
//! previews it and stays in the panel, as it does in the page ([`Shell::carve_library_preview`]). A
//! Library action that
//! needs a page Carve has no more of (a layer's sheet) takes the window to full Settings
//! ([`Shell::library_open`]); one that Carve edits (`Edit` on a Theme or an Effect, an object, a
//! module type) puts the panel away and opens Carve on it. `Add` on a Module type starts a Place:
//! the column
//! folds to one line and the zones of every Dock and Status bar that takes the module open on the
//! desktop ([`Shell::library_add`]).

use gpui::{AnyElement, Context, IntoElement, Window, div, prelude::*};
use loof_gpui_kit::tokens::Tokens;
use loof_settings_model::SettingsModel;
use loof_settings_model::nav::{ObjectKind, object_instances};
use loof_settings_model::objects;
use loof_settings_model::route::{Element, LibraryTab};

use crate::app::Shell;

/// Why `Add` on a Module type has nowhere to put it: no Dock or Status bar at all.
pub(crate) const NO_OBJECT: &str = "No Dock or Bar to put it on.";

/// Every Dock and Status bar that could host it already has it (a Module that is placed once).
pub(crate) const EVERY_OBJECT_HAS_IT: &str = "Every Dock and Bar already has it.";

/// The only ones that take it are new: the desktop has nothing to show for them before Save.
pub(crate) const ONLY_NEW_OBJECTS: &str =
    "A new Dock or Bar is not on your desktop until you save.";

/// The objects whose zones `Add` on a Module type lights up: those that take it
/// ([`objects::accepting_objects`], Status bars first) and are on the desktop, or the reason there
/// is none.
pub(crate) fn place_targets(
    model: &SettingsModel,
    module_type: &str,
) -> Result<Vec<(ObjectKind, String)>, &'static str> {
    let config = model.config().draft();
    let hosts = [ObjectKind::StatusBar, ObjectKind::Dock]
        .into_iter()
        .any(|kind| !object_instances(config, kind).is_empty());
    if !hosts {
        return Err(NO_OBJECT);
    }
    let accepting =
        objects::accepting_objects(config, model.config_schema(), model.modules(), module_type);
    if accepting.is_empty() {
        return Err(EVERY_OBJECT_HAS_IT);
    }
    let shown: Vec<_> = accepting
        .into_iter()
        .filter(|(kind, name)| !model.is_new_instance(*kind, name))
        .collect();
    if shown.is_empty() {
        return Err(ONLY_NEW_OBJECTS);
    }
    Ok(shown)
}

impl Shell {
    /// Opens the panel. The router follows the panel (its tab and sheet are the Library route), so
    /// a panel opened for the first time starts on the Themes.
    pub(crate) fn carve_open_library(&mut self, cx: &mut Context<Self>) {
        self.carve.library = true;
        self.carve.options.menu = false;
        if !matches!(
            self.settings.router().current().element(),
            Element::Library { .. }
        ) {
            self.library_open_tab(LibraryTab::Themes, cx);
        }
        cx.notify();
    }

    /// The panel goes away; Carve is where it was.
    pub(crate) fn carve_close_library(&mut self, cx: &mut Context<Self>) {
        self.carve.library = false;
        cx.notify();
    }

    /// `Esc`: the sheet of an item closes first, then the panel.
    pub(crate) fn carve_library_back(&mut self, cx: &mut Context<Self>) {
        let (tab, item) = self.library_position();
        if item.is_some() {
            self.library_select(tab, None, cx);
        } else {
            self.carve_close_library(cx);
        }
    }

    /// A click on a Theme or an Effect in the panel: the desktop previews it and the panel
    /// stays where it is, the row saying `Previewing`. It is the operation of the row's own
    /// buttons (`Preview`, a layer's or an Effect's switch), a draft that Save keeps and
    /// `Discard` undoes; what is already in the draft stays as it is (the switch turns it off).
    /// `Edit` is what leaves the panel for the item. `false` for anything else, which opens as
    /// usual.
    pub(crate) fn carve_library_preview(
        &mut self,
        tab: LibraryTab,
        id: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        match tab {
            LibraryTab::Themes | LibraryTab::Layers => {
                let layer = self
                    .settings
                    .library()
                    .and_then(|library| library.theme(id))
                    .is_some_and(|entry| entry.is_layer());
                if !layer {
                    self.theme_set_base(id, cx);
                } else if !self.settings.composition().layer_enabled(id) {
                    self.theme_add_layer(id, cx);
                }
            }
            LibraryTab::Effects => {
                if !self
                    .settings
                    .effects()
                    .assignments()
                    .iter()
                    .any(|assignment| assignment.effect == id && assignment.enabled)
                {
                    self.edit_effects(cx, |draft| {
                        draft.set_effect_enabled(id, true);
                    });
                }
            }
            LibraryTab::Modules | LibraryTab::Setups => return false,
        }
        true
    }

    /// The objects `Add` on a Module type of the Library puts it on, or why there is none.
    pub(crate) fn library_add(
        &self,
        module_type: &str,
    ) -> Result<Vec<(ObjectKind, String)>, &'static str> {
        place_targets(&self.settings, module_type)
    }

    /// The panel, filling the body of the window: it scrolls by itself.
    pub(super) fn carve_library_body(
        &mut self,
        _t: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let width = f32::from(window.viewport_size().width);
        let panel = self.render_library_panel(width, cx);
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(panel)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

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

    fn desktop() -> Value {
        json!({ "surface": [
            { "type": "bar", "name": "top", "monitor": "1",
              "start": ["cpu"], "center": ["active_window"], "end": [] },
            { "type": "bar", "name": "side", "monitor": "2", "start": [], "center": [], "end": [] },
            { "type": "dock", "name": "main-dock", "monitor": "1",
              "start": [], "center": ["applications"], "end": [] },
            { "type": "dock", "name": "second", "monitor": "2", "start": [], "center": [], "end": [] }
        ]})
    }

    fn named(kind: ObjectKind, name: &str) -> (ObjectKind, String) {
        (kind, name.to_owned())
    }

    #[test]
    fn a_module_every_object_takes_lights_the_zones_of_all_of_them_on_every_screen() {
        let model = model_with(desktop());
        assert_eq!(
            place_targets(&model, "separator"),
            Ok(vec![
                named(ObjectKind::StatusBar, "top"),
                named(ObjectKind::StatusBar, "side"),
                named(ObjectKind::Dock, "main-dock"),
                named(ObjectKind::Dock, "second"),
            ])
        );
    }

    #[test]
    fn the_objects_that_already_have_a_module_placed_once_are_left_out() {
        let model = model_with(desktop());
        assert_eq!(
            place_targets(&model, "active_window"),
            Ok(vec![named(ObjectKind::StatusBar, "side")])
        );
    }

    #[test]
    fn the_button_is_grey_when_every_object_has_the_module() {
        let mut config = desktop();
        config["surface"][1]["end"] = json!(["active_window"]);
        let model = model_with(config);
        assert_eq!(
            place_targets(&model, "active_window"),
            Err("Every Dock and Bar already has it.")
        );
    }

    #[test]
    fn the_button_is_grey_when_there_is_no_object_at_all() {
        let model = model_with(json!({ "surface": [] }));
        assert_eq!(
            place_targets(&model, "cpu"),
            Err("No Dock or Bar to put it on.")
        );
        // Even for a module that nobody hosts: with no object the words are the first ones.
        assert_eq!(
            place_targets(&model, "nothing"),
            Err("No Dock or Bar to put it on.")
        );
    }

    #[test]
    fn a_new_object_is_not_on_the_desktop_and_has_no_zone_to_click() {
        let mut model = model_with(desktop());
        let mut added = String::new();
        model
            .config_mut()
            .edit(|config| added = objects::add_instance(config, ObjectKind::Dock));
        let targets = place_targets(&model, "separator").expect("the others");
        assert_eq!(targets.len(), 4);
        assert!(!targets.contains(&named(ObjectKind::Dock, &added)));
        // Only a new object takes it: nothing to click, and the words say why.
        let mut model = model_with(json!({ "surface": [
            { "type": "bar", "name": "top", "start": [], "center": ["active_window"], "end": [] }
        ]}));
        model
            .config_mut()
            .edit(|config| _ = objects::add_instance(config, ObjectKind::StatusBar));
        assert_eq!(
            place_targets(&model, "active_window"),
            Err("A new Dock or Bar is not on your desktop until you save.")
        );
    }
}
