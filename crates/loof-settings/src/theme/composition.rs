//! The composition gestures, and the thumbnail of a Theme the views share. The gestures:
//! change the base (the gallery of the `Theme` page), enable or disable a layer, reorder it (`All
//! settings › Layers`), remove it, add an installed layer.
//!
//! Each gesture writes the model's **live draft** ([`SettingsModel`]): the preview
//! goes out through `settings.theme.preview` with the candidate composition (`previews.rs`), Save
//! sends it through `composition`, Discard cancels it.
//!
//! The lifecycle actions (export, restore, duplicate, delete) live in the Library.
//!
//! [`SettingsModel`]: loof_settings_model::SettingsModel

use gpui::Context;
use loof_gpui_kit::toast::ToastKind;

use super::ThemeUi;
use crate::app::Shell;

impl Shell {
    // -- composition gestures -----------------------------------------------------------------

    /// A composition gesture took place: the live draft is modified, the preview follows. Another
    /// Theme or layer is a change of the whole look, not a value being dragged: the preview goes out
    /// now, without the live-edit hint, so the surfaces fade into it as they do for `Compare`.
    fn composition_changed(&mut self, cx: &mut Context<Self>) {
        self.changed(cx);
        self.sync_previews_now(false, cx);
    }

    /// The base selector.
    pub(crate) fn theme_set_base(&mut self, theme_id: &str, cx: &mut Context<Self>) {
        if self.refuse_while_trying_on(cx) {
            return;
        }
        if self.settings.composition().draft().base.as_deref() == Some(theme_id) {
            return;
        }
        if self.settings.composition_set_base(theme_id) {
            self.composition_changed(cx);
        } else {
            self.toast(
                ToastKind::Warning,
                "Only an installed Theme can be the base; a layer cannot.",
                cx,
            );
        }
    }

    /// "Add layer".
    pub(crate) fn theme_add_layer(&mut self, layer_id: &str, cx: &mut Context<Self>) {
        if self.refuse_while_trying_on(cx) {
            return;
        }
        if self.settings.composition_add_layer(layer_id) {
            self.composition_changed(cx);
        }
    }

    /// A layer's switch: disabled, it stays in the list.
    pub(crate) fn theme_layer_enabled(
        &mut self,
        layer_id: &str,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        if self.refuse_while_trying_on(cx) {
            return;
        }
        if self
            .settings
            .composition_mut()
            .set_layer_enabled(layer_id, enabled)
        {
            self.composition_changed(cx);
        }
    }

    /// The cross: the layer leaves the composition (it stays installed).
    pub(crate) fn theme_layer_remove(&mut self, layer_id: &str, cx: &mut Context<Self>) {
        if self.refuse_while_trying_on(cx) {
            return;
        }
        if self.settings.composition_mut().remove_layer(layer_id) {
            self.composition_changed(cx);
        }
    }

    /// Handle or arrows: the layer changes position in the list.
    pub(crate) fn theme_layer_move(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        if self.refuse_while_trying_on(cx) {
            return;
        }
        let before = self.settings.composition().layer_slots().to_vec();
        self.settings.composition_mut().move_slot(from, to);
        if self.settings.composition().layer_slots() != before {
            self.composition_changed(cx);
        }
    }
}

impl ThemeUi {}
