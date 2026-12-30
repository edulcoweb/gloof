//! The own appearance of an object and the sheet of a layer.
//!
//! The page of an object has one scope (`All docks` · `This dock only`, `scope.rs` of the
//! configuration): `This dock only` writes the own appearance of the object. When it has none, the
//! first Theme value written under `This dock only` starts it, with no question, and the row says
//! what the object stops following, with `Undo` ([`Shell::look_start_own_layer`]). A layer of the
//! Library is never written from the page of an object. The word « layer » is not said for the own
//! look of an object, only for the layers of the Library.
//!
//! [`LayerPopup::Sheet`] is the sheet of a layer, opened from `All settings › Layers`: its name, where
//! it applies (`Everywhere`, or objects and types), how many settings it holds, and its removal. The
//! layers off the desktop are lines of the `Layers` page, off. The choice of the Theme
//! under them is the gallery of the `Theme` page.
//!
//! `APPLIES TO` is three shortcuts side by side, `Everywhere`, `All docks` and `All bars` (a type is
//! not offered when there is no such object), then one box per instance. A shortcut is a button that
//! shows chosen; the boxes say which instance the layer reaches, and never write a type.
//!
//! Every word is the model's ([`loof_settings_model::layer_mode`]); this file paints them with the
//! tokens of the kit and holds the question that is open.

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    Styled, Window, deferred, div, prelude::*, px,
};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::checkbox::Checkbox;
use loof_gpui_kit::icons::Icon;
use loof_gpui_kit::scroll_area::ScrollArea;
use loof_gpui_kit::text_input::{TextInput, TextInputEvent};
use loof_gpui_kit::toast::ToastKind;
use loof_gpui_kit::tokens::Tokens;
use loof_settings_model::layer_mode::{host_of, plural};
use loof_settings_model::nav::ObjectKind;

use crate::app::Shell;

/// The question over the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LayerPopup {
    /// `Layer`: the sheet of one layer; `armed` once its removal asked.
    Sheet { layer: String, armed: bool },
}

/// What a shortcut of `APPLIES TO` does to the shell.
type ShortcutRun = Box<dyn Fn(&mut Shell, &mut Context<Shell>)>;

impl Shell {
    // -- The gestures ----------------------------------------------------------------------------

    /// A Theme value written for this object only while it has no appearance of its own yet:
    /// it is started at once, with no question, and the row of the first gesture says what the object
    /// stops following ([`Shell::look_commit`]). Never for what has one value for the whole desktop,
    /// which the Theme holds from any page. Never a layer of the Library: wearing one is `All
    /// settings › Layers`' and the Library's business.
    pub(crate) fn look_start_own_layer(&mut self, id: &str) {
        // What all the modules share and the Flyout of a module are written in the Theme from any
        // page: they are not a value of this object, and start nothing.
        if loof_settings_model::theme_editor::look::written_in_theme(self.settings.registry(), id) {
            return;
        }
        if !self.on_carve_page() || !self.settings.needs_own_layer(self.carve.selection()) {
            return;
        }
        let Some(host) = host_of(self.carve.selection()) else {
            return;
        };
        self.settings.start_layer(&host);
        self.look.after = None;
        self.look.started_own = Some(id.to_owned());
    }
    /// The question or the sheet closes. A name typed in the sheet and not yet confirmed is kept when
    /// it is a valid one.
    pub(crate) fn look_close_layer_popup(&mut self, cx: &mut Context<Self>) {
        if let Some(LayerPopup::Sheet { layer, .. }) = self.look.layer_popup.clone() {
            self.look_apply_name(&layer, false, cx);
        }
        self.look.layer_popup = None;
        cx.notify();
    }

    /// The page writes for all the objects of the kind (`All docks`, the scope of the page):
    /// what `Back to All Docks` of the band of a layer did.
    pub(crate) fn look_use_generic(&mut self, cx: &mut Context<Self>) {
        self.opt_set_scope(loof_settings_model::options::Scope::All, cx);
    }

    /// The page writes for this object only (`This dock only`), in its layer when it has one:
    /// what `Edit its layer` did.
    pub(crate) fn look_use_layer(&mut self, cx: &mut Context<Self>) {
        self.opt_set_scope(loof_settings_model::options::Scope::Here, cx);
    }

    /// The `⋯` of the band: the sheet of the layer.
    pub(crate) fn look_open_sheet(&mut self, layer: &str, cx: &mut Context<Self>) {
        self.look.layer_popup = Some(LayerPopup::Sheet {
            layer: layer.to_owned(),
            armed: false,
        });
        cx.notify();
    }

    /// The `Everywhere` shortcut: not chosen, it takes the targets away; chosen already, it turns the
    /// layer off.
    pub(crate) fn look_sheet_everywhere(&mut self, layer: &str, cx: &mut Context<Self>) {
        self.settings.toggle_layer_everywhere(layer);
        self.look.after = None;
        self.changed(cx);
        cx.notify();
    }

    /// The `All Docks` / `All Status bars` shortcut.
    pub(crate) fn look_sheet_type(
        &mut self,
        layer: &str,
        kind: ObjectKind,
        cx: &mut Context<Self>,
    ) {
        self.settings.toggle_layer_type(layer, kind);
        self.look.after = None;
        self.changed(cx);
        cx.notify();
    }

    /// Checks or unchecks one instance the layer applies to.
    pub(crate) fn look_sheet_instance(
        &mut self,
        layer: &str,
        kind: ObjectKind,
        name: &str,
        cx: &mut Context<Self>,
    ) {
        self.settings.toggle_layer_instance(layer, kind, name);
        self.look.after = None;
        self.changed(cx);
        cx.notify();
    }

    /// The name typed in the sheet becomes the name of the layer, when it is a good one. `say`: tell
    /// the person why when it is not.
    fn look_apply_name(&mut self, layer: &str, say: bool, cx: &mut Context<Self>) {
        let Some(typed) = self
            .look
            .layer_name
            .as_ref()
            .filter(|(own, _)| own == layer)
            .map(|(_, field)| field.read(cx).value().to_owned())
        else {
            return;
        };
        if typed.trim() == self.settings.layer_name(layer) {
            return;
        }
        match self.settings.rename_layer(layer, &typed) {
            Ok(()) => {
                self.changed(cx);
                cx.notify();
            }
            Err(error) if say => self.toast(ToastKind::Warning, error.words(), cx),
            Err(_) => {}
        }
    }

    /// `Remove`: at once, since the layer stays on the `Layers` page, off. A layer
    /// started here that holds settings would be lost: the first press asks, the second does it.
    pub(crate) fn look_sheet_remove(&mut self, cx: &mut Context<Self>) {
        let Some(LayerPopup::Sheet { layer, armed }) = self.look.layer_popup.clone() else {
            return;
        };
        if !armed && self.settings.layer_lost_when_removed(&layer) {
            self.look.layer_popup = Some(LayerPopup::Sheet { layer, armed: true });
            cx.notify();
            return;
        }
        self.look.layer_popup = None;
        self.settings.remove_from_composition(&layer);
        self.look.after = None;
        self.changed(cx);
        cx.notify();
    }

    /// `Review its settings`: the table of what the layer holds, filtered on `Changed`.
    pub(crate) fn look_sheet_review(&mut self, cx: &mut Context<Self>) {
        self.look.layer_popup = None;
        let selection = self.carve.selection().clone();
        self.look_review_instance(selection, cx);
    }

    // -- The popups ------------------------------------------------------------------------------

    /// The sheet, over the whole window, on a veil. `None` when none is
    /// open.
    pub(crate) fn look_layer_popup(
        &mut self,
        t: &Tokens,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let popup = self.look.layer_popup.clone()?;
        let panel = match popup {
            LayerPopup::Sheet { layer, armed } => self.look_sheet_panel(t, &layer, armed, cx),
        };
        // The object or the layer it was about is gone: the question goes with it.
        let Some(panel) = panel else {
            self.look.layer_popup = None;
            return None;
        };
        let entity = cx.entity();
        let compact = !self.is_extended();
        Some(
            deferred(
                div()
                    .id("look-layer-scrim")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p(px(t.spacing.xl))
                    .bg(t.colors.scrim)
                    // A press on the veil closes the popup; the page stays as it was.
                    .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
                        entity.update(cx, |shell, cx| shell.look_close_layer_popup(cx));
                    })
                    .child(
                        div()
                            .w_full()
                            .when(!compact, |panel| panel.max_w(px(380.)))
                            .max_h_full()
                            .child(panel),
                    ),
            )
            .with_priority(5)
            .into_any_element(),
        )
    }

    /// The frame of a popup: the surface, the border, the shadow; a press inside it is not one on
    /// the veil.
    pub(crate) fn look_layer_frame(
        &self,
        t: &Tokens,
        label: &'static str,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(label)
            .occlude()
            .flex()
            .flex_col()
            .gap(px(t.spacing.md))
            .max_h_full()
            .overflow_hidden()
            .p(px(t.spacing.lg))
            .border_1()
            .border_color(t.colors.border)
            .rounded(px(t.radii.md))
            .bg(t.colors.overlay)
            .shadow(vec![t.shadows.overlay.clone()])
            .text_color(t.colors.text)
            .text_size(px(t.typography.small))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
    }

    /// A caption in capitals, small and muted.
    pub(crate) fn look_layer_caption(&self, t: &Tokens, text: &str) -> AnyElement {
        div()
            .text_size(px(t.typography.caption))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(t.colors.text_muted)
            .child(SharedString::from(text.to_owned()))
            .into_any_element()
    }

    /// `Layer`: the name, where it applies, how much it holds, `Review its settings`, `Remove`.
    fn look_sheet_panel(
        &mut self,
        t: &Tokens,
        layer: &str,
        armed: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.settings.layer_exists(layer) {
            return None;
        }
        let c = t.colors;
        let card = self.settings.layer_card(layer);
        let theme = self.settings.base_theme_name();
        let entity = cx.entity();
        let name_field = (!card.shipped).then(|| self.look_name_field(layer, &card.name, cx));
        let close = {
            let entity = entity.clone();
            Button::icon_button("look-layer-close", Icon::Close)
                .small()
                .ghost()
                .tooltip("Close")
                .on_click(move |_, cx| {
                    entity.update(cx, |shell, cx| shell.look_close_layer_popup(cx));
                })
        };
        let choices = self.settings.layer_target_choices(layer);
        let shortcut = |key: &str, label: &str, chosen: bool, run: ShortcutRun| {
            let entity = entity.clone();
            Button::new(
                SharedString::from(format!("look-layer-target-{key}")),
                label.to_owned(),
            )
            .small()
            .selected(chosen)
            .on_click(move |_, cx| entity.update(cx, |shell, cx| run(shell, cx)))
            .into_any_element()
        };
        let mut shortcuts = vec![{
            let id = layer.to_owned();
            shortcut(
                "everywhere",
                "Everywhere",
                choices.everywhere,
                Box::new(move |shell, cx| shell.look_sheet_everywhere(&id, cx)),
            )
        }];
        shortcuts.extend(choices.shortcuts.iter().map(|own| {
            let (id, kind) = (layer.to_owned(), own.kind);
            shortcut(
                kind.type_key(),
                &own.label,
                own.chosen,
                Box::new(move |shell, cx| shell.look_sheet_type(&id, kind, cx)),
            )
        }));
        let targets: Vec<AnyElement> = choices
            .instances
            .iter()
            .map(|own| {
                let (entity, id, name, kind) =
                    (entity.clone(), layer.to_owned(), own.name.clone(), own.kind);
                Checkbox::new(
                    SharedString::from(format!("look-layer-target-{}", own.name)),
                    own.checked,
                )
                .label(own.name.clone())
                .on_toggle(move |_, _, cx| {
                    let (id, name) = (id.clone(), name.clone());
                    entity.update(cx, |shell, cx| {
                        shell.look_sheet_instance(&id, kind, &name, cx);
                    });
                })
                .into_any_element()
            })
            .collect();
        let has_instances = !targets.is_empty();
        let popups_follow = !choices.everywhere;
        let count = format!(
            "{} in this layer. Everything else follows {theme}.",
            plural(card.settings, "setting")
        );
        // The review is of the object being edited: it has no meaning from the `Composition` page.
        let review = host_of(self.carve.selection()).map(|_| {
            let entity = entity.clone();
            Button::new("look-layer-review", "Review its settings")
                .small()
                .on_click(move |_, cx| entity.update(cx, |shell, cx| shell.look_sheet_review(cx)))
        });
        // The layer leaves the desktop and stays in the Library, the only place that deletes one.
        let remove = {
            let entity = entity.clone();
            Button::new(
                "look-layer-remove",
                if armed { "Discard it?" } else { "Remove" },
            )
            .small()
            .ghost()
            .error(armed)
            .on_click(move |_, cx| entity.update(cx, |shell, cx| shell.look_sheet_remove(cx)))
        };
        Some(
            self.look_layer_frame(t, "look-layer-sheet")
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(t.spacing.sm))
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(t.typography.label + 2.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(c.text_strong)
                                .child("Layer"),
                        )
                        .child(close),
                )
                .children(name_field.map(|field| {
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(t.spacing.xs))
                        .child(self.look_layer_caption(t, "Name"))
                        .child(field)
                }))
                .child(self.look_layer_caption(t, "APPLIES TO"))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(t.spacing.xs))
                        .children(shortcuts),
                )
                // Only a layer that applies everywhere reaches the popups.
                .when(popups_follow, |panel| {
                    panel.child(
                        div()
                            .text_color(c.text_muted)
                            .child("Popups follow the Theme."),
                    )
                })
                .when(has_instances, |panel| {
                    panel.child(
                        ScrollArea::new("look-layer-targets-scroll")
                            .max_h(px(200.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(t.spacing.xs))
                                    .children(targets),
                            ),
                    )
                })
                .child(
                    div()
                        .text_color(c.text_muted)
                        .child(SharedString::from(count)),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(t.spacing.xs))
                        .children(review)
                        .child(remove),
                )
                .into_any_element(),
        )
    }

    /// The field of the name of the layer in its sheet, made once for the layer.
    fn look_name_field(&mut self, layer: &str, name: &str, cx: &mut Context<Self>) -> AnyElement {
        if let Some((own, field)) = &self.look.layer_name
            && own == layer
        {
            return field.clone().into_any_element();
        }
        let field = cx.new(|cx| TextInput::new(cx).with_placeholder("Name"));
        field.update(cx, |input, cx| input.set_value(name, cx));
        let id = layer.to_owned();
        cx.subscribe(
            &field,
            move |this, input, event: &TextInputEvent, cx| match event {
                TextInputEvent::Submitted => this.look_apply_name(&id, true, cx),
                TextInputEvent::Cancelled => {
                    let name = this.settings.layer_name(&id);
                    input.update(cx, |input, cx| input.set_value(&name, cx));
                }
                TextInputEvent::Changed => {}
            },
        )
        .detach();
        self.look.layer_name = Some((layer.to_owned(), field.clone()));
        field.into_any_element()
    }
}

/// The quiet line under the row of the first value written for one object alone: what it stops
/// following, in one short sentence, `Undo` after it. `module`: the name of a placed module, which is
/// then the subject (`Clock on Top bar`) and stops following all bars and docks.
pub(crate) fn stops_following(title: &str, kind: ObjectKind, module: Option<&str>) -> String {
    match module {
        Some(module) => format!(
            "{module} on {title} no longer follows all bars and docks for this setting \u{b7} Undo"
        ),
        None => format!(
            "{title} no longer follows {} for this setting \u{b7} Undo",
            kind.all_words().to_lowercase()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_value_for_one_object_says_what_it_stops_following_and_never_layer() {
        let line = stops_following("Top bar", ObjectKind::StatusBar, None);
        assert_eq!(
            line,
            "Top bar no longer follows all bars for this setting \u{b7} Undo"
        );
        let module = stops_following("Top bar", ObjectKind::StatusBar, Some("Clock"));
        assert!(module.starts_with("Clock on Top bar no longer follows all bars and docks"));
        assert!(!line.to_lowercase().contains("layer") && !module.contains("layer"));
    }
}
