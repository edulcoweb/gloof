//! Demonstration page of the widget engine by `kind`, reachable in development
//! (`LOOF_SETTINGS_GPUI_PAGE=kinds`, or the button of the diagnostics page).
//!
//! It displays a few **real** settings of the registry received from the core, each with the widget
//! that the [`crate::kinds`] table associates with its `kind`, and edits them in the model's draft:
//! it is the end-to-end proof (editing, pages menu badge, changes panel, live Save or
//! Save and restart, preview). No code is specific to a setting: the page only knows
//! identifiers.

use gpui::{
    AnyElement, Context, ElementId, Entity, FontWeight, IntoElement, SharedString, div, prelude::*,
    px,
};
use loof_gpui_kit::chips::Chips;
use loof_gpui_kit::choice_cards::{Choice, ChoiceCards};
use loof_gpui_kit::color_picker::ColorPicker;
use loof_gpui_kit::cost::Cost as KitCost;
use loof_gpui_kit::ellipsis::Ellipsis;
use loof_gpui_kit::scroll_area::ScrollArea;
use loof_gpui_kit::select::Select;
use loof_gpui_kit::slider::Slider;
use loof_gpui_kit::switch::Switch;
use loof_gpui_kit::tokens::{Tokens, tokens};
use loof_settings_model::engine::{self, WidgetSpec};
use loof_settings_model::registry::Param;

use crate::app::Shell;
use crate::kinds::{KindWidget, format_number, split_number, widget_for_param};

/// The demonstration settings: one per widget family, two documents (configuration ↻
/// and Theme ◐).
pub const DEMO_PARAMS: [&str; 7] = [
    "behavior.hide-taskbar",
    "behavior.fullscreen-saving",
    "dock.defaults.edge",
    "dock.defaults.thickness",
    "dock.defaults.auto-hide-delay",
    "palette.primary.500",
    "shape.font",
];

fn element_id(prefix: &str, id: &str) -> ElementId {
    ElementId::from(SharedString::from(format!("{prefix}-{id}")))
}

impl Shell {
    pub(crate) fn render_kinds(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = tokens(cx);
        let entity = cx.entity();
        let registry = self.settings.registry();
        let mut rows = Vec::new();
        for id in DEMO_PARAMS {
            let Some(param) = registry.param(id) else {
                continue;
            };
            let value = self.settings.param_value(id).unwrap_or_default();
            rows.push(self.param_row(param, &value, &entity, &t));
        }
        let empty = rows.is_empty();
        ScrollArea::new("kinds-page")
            .size_full()
            .child(crate::layout::centered(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .p(px(t.spacing.page_padding))
                    .child(
                        div()
                            .text_color(t.colors.text_muted)
                            .text_size(px(t.typography.body))
                            .child(
                                "Real registry parameters, one widget per kind, \
                                 edited in the draft: page badge, Changes panel, Save.",
                            ),
                    )
                    .when(empty, |page| {
                        page.child(
                            div()
                                .text_color(t.colors.warn)
                                .child("No registry yet: waiting for the core snapshot."),
                        )
                    })
                    .children(rows),
            ))
    }

    fn param_row(
        &self,
        param: &Param,
        value: &str,
        entity: &Entity<Shell>,
        t: &Tokens,
    ) -> AnyElement {
        let widget = widget_for_param(param);
        // Every setting of the registry applies without a restart; one declared otherwise
        // would still say so.
        // Only the exception wears a badge: what shows at once is the rule.
        let cost = (param.live == Some(false)).then_some(KitCost::Restart);
        let control = self.control_for(param, value, entity, t);
        div()
            .flex()
            .items_center()
            .gap(px(20.))
            .p(px(14.))
            .border_1()
            .border_color(t.colors.border_subtle)
            .rounded(px(t.radii.md))
            .bg(t.colors.card_bg)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(t.colors.text_strong)
                                    .text_size(px(t.typography.label))
                                    .child(SharedString::from(param.label.clone())),
                            )
                            .children(
                                cost.map(|cost| loof_gpui_kit::cost::CostBadge::new(cost).small()),
                            ),
                    )
                    .child(
                        div()
                            .font_family(t.typography.mono.clone())
                            .text_size(px(t.typography.caption))
                            .text_color(t.colors.text_faint)
                            .child(SharedString::from(format!(
                                "{}  ·  kind {}  →  {}",
                                param.id,
                                param.kind,
                                widget.map_or("—", KindWidget::name)
                            ))),
                    ),
            )
            .child(div().flex_none().w(px(300.)).child(control))
            .into_any_element()
    }

    /// The widget that the `kind` table associates with the setting, wired to the draft: the only
    /// entry point of the pages that show a setting (demonstration, Advanced, Objects…).
    pub(crate) fn control_for(
        &self,
        param: &Param,
        value: &str,
        entity: &Entity<Shell>,
        t: &Tokens,
    ) -> AnyElement {
        match widget_for_param(param) {
            Some(KindWidget::Switch) => self.switch_control(param, value, entity),
            Some(KindWidget::ColorPicker) => self.color_control(param, value, entity, t),
            Some(KindWidget::Slider) => self.slider_control(param, value, entity, t),
            Some(KindWidget::Choice) => self.choice_control(param, value, entity),
            Some(KindWidget::Chips) => self.chips_control(param, value, entity),
            Some(KindWidget::TextField) => self.text_control(param, t),
            Some(
                KindWidget::StringList | KindWidget::StringMap | KindWidget::ModuleComposition,
            ) => read_only(value, "edited in Objects", t),
            Some(KindWidget::Grid) => {
                read_only(value, "preview tile grid, edited in Appearance", t)
            }
            Some(KindWidget::NotPorted(reason)) => read_only(value, reason, t),
            None => read_only(value, "no widget for this kind", t),
        }
    }

    pub(crate) fn switch_control(
        &self,
        param: &Param,
        value: &str,
        entity: &Entity<Shell>,
    ) -> AnyElement {
        let (entity, id) = (entity.clone(), param.id.clone());
        Switch::new(element_id("kind-switch", &param.id), value == "true")
            .on_toggle(move |on, _, cx| {
                entity.update(cx, |shell, cx| shell.edit_param(&id, &on.to_string(), cx));
            })
            .into_any_element()
    }

    pub(crate) fn color_control(
        &self,
        param: &Param,
        value: &str,
        entity: &Entity<Shell>,
        t: &Tokens,
    ) -> AnyElement {
        let Ok(picker) = ColorPicker::parse(element_id("kind-color", &param.id), value) else {
            return read_only(value, "not a literal color", t);
        };
        let (entity, id) = (entity.clone(), param.id.clone());
        picker
            .on_change_text(move |text, _, cx| {
                entity.update(cx, |shell, cx| shell.edit_param(&id, text, cx));
            })
            .into_any_element()
    }

    pub(crate) fn slider_control(
        &self,
        param: &Param,
        value: &str,
        entity: &Entity<Shell>,
        t: &Tokens,
    ) -> AnyElement {
        let Some((number, unit)) = split_number(value) else {
            return read_only(value, "not a plain number", t);
        };
        let min = param.min.unwrap_or(0.);
        let max = param
            .max
            .unwrap_or_else(|| (number * 2.).max(min + 100.).ceil());
        let step = param
            .step
            .unwrap_or(if param.kind == "integer" { 1. } else { 0.5 });
        let (entity, id, suffix) = (entity.clone(), param.id.clone(), unit.clone());
        let slider = Slider::new(element_id("kind-slider", &param.id), number)
            .range(min, max.max(number))
            .step(step)
            .on_change(move |next, _, cx| {
                let raw = format!("{}{}", format_number(next), suffix);
                entity.update(cx, |shell, cx| shell.edit_param(&id, &raw, cx));
            });
        if unit.is_empty() {
            slider
        } else {
            slider.unit(unit)
        }
        .into_any_element()
    }

    pub(crate) fn choice_control(
        &self,
        param: &Param,
        value: &str,
        entity: &Entity<Shell>,
    ) -> AnyElement {
        let (entity, id) = (entity.clone(), param.id.clone());
        let on_select = move |choice: &SharedString, _: &mut gpui::Window, cx: &mut gpui::App| {
            entity.update(cx, |shell, cx| shell.edit_param(&id, choice, cx));
        };
        match engine::widget_for(param) {
            Ok(WidgetSpec::Cards { options }) => {
                ChoiceCards::new(element_id("kind-cards", &param.id))
                    .choices(options.into_iter().map(|option| {
                        let description = param
                            .value_descriptions
                            .iter()
                            .flatten()
                            .find(|(value, _)| *value == option.value)
                            .map(|(_, text)| text.clone());
                        let choice = Choice::new(option.value, option.label);
                        match description {
                            Some(text) => choice.description(text),
                            None => choice,
                        }
                    }))
                    .selected(value.to_owned())
                    .on_select(on_select)
                    .into_any_element()
            }
            Ok(WidgetSpec::Select { options }) => Select::new(element_id("kind-select", &param.id))
                .choices(
                    options
                        .into_iter()
                        .map(|option| Choice::new(option.value, option.label)),
                )
                .selected(value.to_owned())
                .width(300.)
                .on_select(on_select)
                .into_any_element(),
            _ => div()
                .child(SharedString::from(value.to_owned()))
                .into_any_element(),
        }
    }

    /// A set: one chip per value, each checked on its own; the last ones `min_items` asks
    /// for stay checked.
    pub(crate) fn chips_control(
        &self,
        param: &Param,
        value: &str,
        entity: &Entity<Shell>,
    ) -> AnyElement {
        let Ok(WidgetSpec::Set { options, min_items }) = engine::widget_for(param) else {
            return div()
                .child(SharedString::from(value.to_owned()))
                .into_any_element();
        };
        let allowed: Vec<String> = options.iter().map(|option| option.value.clone()).collect();
        let chosen: Vec<String> = engine::value_set::names(value).map(str::to_owned).collect();
        let (entity, id, current) = (entity.clone(), param.id.clone(), value.to_owned());
        Chips::new(element_id("kind-chips", &param.id))
            .choices(
                options
                    .into_iter()
                    .map(|option| Choice::new(option.value, option.label)),
            )
            .chosen(chosen)
            .min(min_items as usize, kept_tip(min_items))
            .on_toggle(move |name, _, _, cx| {
                if let Some(next) = engine::value_set::toggled(&current, &allowed, name, min_items)
                {
                    entity.update(cx, |shell, cx| shell.edit_param(&id, &next, cx));
                }
            })
            .into_any_element()
    }

    pub(crate) fn text_control(&self, param: &Param, t: &Tokens) -> AnyElement {
        match self.text_inputs.get(&param.id) {
            Some(input) => input.clone().into_any_element(),
            None => read_only("", "field not created yet", t),
        }
    }
}

/// What the chip kept checked says: the set keeps `min_items` of its values.
pub(crate) fn kept_tip(min_items: u32) -> String {
    match min_items {
        1 => "At least one stays on".to_owned(),
        count => format!("At least {count} stay on"),
    }
}

/// The read-only value with the reason why it is not editable here.
pub(crate) fn read_only(value: &str, reason: &str, t: &Tokens) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .font_family(t.typography.mono.clone())
                .text_size(px(t.typography.small))
                .text_color(t.colors.text)
                .ellipsis()
                .child(SharedString::from(value.to_owned())),
        )
        .child(
            div()
                .text_size(px(t.typography.caption))
                .text_color(t.colors.text_faint)
                .child(SharedString::from(format!("not editable here: {reason}"))),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use loof_settings_model::Registry;

    use super::*;
    use crate::kinds::widget_for_param;

    #[test]
    fn every_demo_parameter_exists_in_the_registry_and_has_a_widget() {
        let registry = Registry::from_value(&loof_registry::Registry.to_json()).unwrap();
        for id in DEMO_PARAMS {
            let param = registry
                .param(id)
                .unwrap_or_else(|| panic!("{id} is not in the registry"));
            assert!(
                matches!(
                    widget_for_param(param),
                    Some(
                        KindWidget::Switch
                            | KindWidget::ColorPicker
                            | KindWidget::Slider
                            | KindWidget::Choice
                            | KindWidget::TextField
                    )
                ),
                "{id} must have a real widget"
            );
        }
    }

    #[test]
    fn the_demo_covers_every_widget_family_and_both_costs() {
        let registry = Registry::from_value(&loof_registry::Registry.to_json()).unwrap();
        let widgets: std::collections::BTreeSet<&str> = DEMO_PARAMS
            .iter()
            .filter_map(|id| registry.param(id))
            .filter_map(widget_for_param)
            .map(KindWidget::name)
            .collect();
        assert_eq!(widgets.len(), 5, "{widgets:?}");
        let documents: std::collections::BTreeSet<&str> = DEMO_PARAMS
            .iter()
            .filter_map(|id| registry.param(id))
            .map(|param| param.document.as_str())
            .collect();
        assert_eq!(
            documents.into_iter().collect::<Vec<_>>(),
            ["config", "theme"]
        );
    }
}
