//! The control of a row: a compact widget for each [`WidgetSpec`], editable when the value is
//! inherited (dashed border, muted value, hollow thumb, and no lock).
//!
//! The controls of `theme::controls` are made for a wide page and for a lock on inherited values; a Look
//! row is 154 px wide and edits what it shows. So this module builds the widgets of the kit itself
//! (a slider whose field is narrow, a colour picker as wide as the column, a list for every choice)
//! and hands what it does not know (the list editors) to [`Shell::param_control`].
//!
//! Every write goes to [`Shell::look_write`]; a slider, a colour and a number field also tell when
//! their gesture ends (`on_commit`, the picker's OK) so that the gesture is one step. The line
//! `Veil` is the colour picker with `Strength` and `Depth` in place of the alpha, which writes its
//! three settings together ([`Shell::look_write_veil`]).

use gpui::{AnyElement, Context, Entity, IntoElement, SharedString, Window, div, prelude::*, px};
use loof_gpui_kit::chips::Chips;
use loof_gpui_kit::choice_cards::Choice;
use loof_gpui_kit::color_picker::{
    AUTO_REFERENCE, ColorPicker, PaletteColor, PickerSlider, SliderTrack,
};
use loof_gpui_kit::interaction::{ControlState, ValueTone};
use loof_gpui_kit::select::Select;
use loof_gpui_kit::slider::Slider;
use loof_gpui_kit::switch::Switch;
use loof_settings_model::engine::{ChoiceOption, WidgetSpec, value_set};
use loof_settings_model::material_support::Availability;
use loof_settings_model::theme_editor::hierarchy::foundation_reference;
use loof_settings_model::theme_editor::look::{AUTO, RowModel, Veil, is_icon_color};

use super::row_view::layout;
use crate::app::Shell;
use crate::kinds::{format_number, split_number};
use crate::theme::{
    Control, TokenColour, decimals_for, read_token_alpha, stored_text, switch_value, unit_of,
};

/// The namespace of the element ids of the Look rows: no widget state is shared with the Theme
/// editor's.
pub(crate) const LOOK_SCOPE: &str = "look";

/// The numeric field of a row slider: what its digits and its unit need; the track takes the rest of
/// the column.
const FIELD_WIDTH: f32 = loof_gpui_kit::slider::ROW_FIELD_WIDTH;
/// The narrowest track of a row slider.
const TRACK_MIN: f32 = loof_gpui_kit::slider::ROW_TRACK_MIN;

fn element_id(kind: &str, id: &str) -> SharedString {
    SharedString::from(format!("{LOOK_SCOPE}-{kind}-{id}"))
}

/// `logical px @96` is shown `px`.
fn display_unit(unit: &str) -> String {
    match unit.trim() {
        "logical px" | "logical px @96" => "px".to_owned(),
        other => other.to_owned(),
    }
}

/// A number from 0 to 1 with no unit is a fraction of a whole: an opacity, shown as a percentage.
fn is_fraction(kind: &str, unit: &str, min: f64, max: f64) -> bool {
    kind == "number" && unit.is_empty() && min == 0. && max <= 1.
}

/// The text a slider writes: the number without float noise (`0.07`, not `0.07000000000000001`),
/// and the unit the value had.
fn written_number(value: f64, unit: &str) -> String {
    format!("{}{unit}", format_number((value * 1e4).round() / 1e4))
}

/// The strength and the depth of the veil, in the order of its sliders. A value the picker does not
/// give (`None`) leaves the setting as it is.
fn veil_values(values: &[f32]) -> (Option<f64>, Option<f64>) {
    (
        values.first().map(|value| f64::from(*value)),
        values.get(1).map(|value| f64::from(*value)),
    )
}

/// The tone of the value a row shows: an own value is strong, an inherited one is dashed and muted
/// by the control itself.
pub(crate) fn tone_of(row: &RowModel) -> ValueTone {
    if row.inherited {
        ValueTone::Normal
    } else {
        ValueTone::Strong
    }
}

impl Shell {
    /// The control of `row`, `layout::CONTROL` wide (`VEIL_CONTROL` for the veil). `forced` freezes a
    /// state (the board of the captures); a live row passes `None`.
    pub(crate) fn look_control(
        &mut self,
        row: &RowModel,
        forced: Option<ControlState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.look_control_with(row, forced, false, window, cx)
    }

    /// [`Shell::look_control`], `off` when the control is shown but must not be edited: a length that
    /// follows a step, the shared control of a block whose sides differ.
    pub(crate) fn look_control_with(
        &mut self,
        row: &RowModel,
        forced: Option<ControlState>,
        off: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.look_control_sized(row, forced, off, false, window, cx)
    }

    /// The control of a row whose column grows with the page: it fills the column its cell
    /// gives it instead of keeping `layout::CONTROL`.
    pub(crate) fn look_control_filling(
        &mut self,
        row: &RowModel,
        forced: Option<ControlState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.look_control_sized(row, forced, false, true, window, cx)
    }

    pub(crate) fn look_control_sized(
        &mut self,
        row: &RowModel,
        forced: Option<ControlState>,
        off: bool,
        fill: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = cx.entity();
        let locked = off || !self.settings.appearance_available();
        // The line `Veil` edits three settings with one picker.
        let veil = row
            .veil
            .as_ref()
            .and_then(|veil| self.look_veil(row, veil, forced, locked, &entity));
        let control = match (veil, &row.spec) {
            (Some(veil), _) => veil,
            (None, spec) => self.look_widget(row, spec, forced, locked, window, cx),
        };
        let wrapper = div().flex().items_center();
        if fill {
            wrapper.w_full()
        } else {
            wrapper.w(px(layout::control_of(row)))
        }
        .child(control)
        .into_any_element()
    }

    /// The widget of a line that edits one setting, for its [`WidgetSpec`].
    fn look_widget(
        &mut self,
        row: &RowModel,
        spec: &WidgetSpec,
        forced: Option<ControlState>,
        locked: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = cx.entity();
        match spec {
            WidgetSpec::Switch => self.look_switch(row, forced, locked, &entity),
            WidgetSpec::Slider {
                min,
                max,
                step,
                unit,
            } => match split_number(&row.value) {
                Some((number, current_unit)) => self.look_slider(
                    row,
                    number,
                    &current_unit,
                    (*min, *max, *step),
                    unit.as_deref(),
                    forced,
                    locked,
                    &entity,
                ),
                None => self.look_text(row, locked, cx),
            },
            WidgetSpec::Color => match self.look_color(row, forced, locked, &entity) {
                Some(picker) => picker,
                None => self.look_text(row, locked, cx),
            },
            WidgetSpec::Cards { options } | WidgetSpec::Select { options } => {
                self.look_select(row, options, false, forced, locked, &entity)
            }
            WidgetSpec::Set { options, min_items } => {
                self.look_value_set(row, options, *min_items, forced, locked, &entity)
            }
            // The material grid is a drop-down in a row: the grid itself is the decision's.
            WidgetSpec::Grid { options, .. } => {
                self.look_select(row, options, true, forced, locked, &entity)
            }
            WidgetSpec::Text => self.look_text(row, locked, cx),
            WidgetSpec::List
            | WidgetSpec::Map
            | WidgetSpec::ModuleList
            | WidgetSpec::PinnedList => self.param_control(
                &Control {
                    id: &row.id,
                    widget: &row.spec,
                    value: &row.value,
                    locked: true,
                    inherited: false,
                    scope: LOOK_SCOPE,
                },
                window,
                cx,
            ),
        }
    }

    fn look_switch(
        &self,
        row: &RowModel,
        forced: Option<ControlState>,
        locked: bool,
        entity: &Entity<Shell>,
    ) -> AnyElement {
        let on = matches!(row.value.as_str(), "1" | "true");
        let default = self
            .settings
            .registry()
            .param(&row.id)
            .map(|param| param.default.clone())
            .unwrap_or_default();
        let (entity, id) = (entity.clone(), row.id.clone());
        let switch = Switch::new(element_id("switch", &row.id), on)
            .disabled(locked)
            .editable_inherited(row.inherited)
            .on_toggle(move |on, _, cx| {
                let raw = switch_value(&default, on);
                entity.update(cx, |shell, cx| shell.look_write(&id, raw, cx));
            });
        let switch = match forced {
            Some(state) => switch.preview(state),
            None => switch,
        };
        // At the right end of the column of the controls, as the switch of a configuration row and
        // the one of a title are (owner's review of 25 Nov).
        div()
            .w_full()
            .flex()
            .justify_end()
            .child(switch)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn look_slider(
        &self,
        row: &RowModel,
        number: f64,
        current_unit: &str,
        (min, max, step): (Option<f64>, Option<f64>, Option<f64>),
        spec_unit: Option<&str>,
        forced: Option<ControlState>,
        locked: bool,
        entity: &Entity<Shell>,
    ) -> AnyElement {
        let min = min.unwrap_or(0.);
        let max = max.unwrap_or(min + 100.);
        let step = step.unwrap_or(1.);
        let unit = unit_of(&row.kind, current_unit);
        // A number from 0 to 1 is a fraction of a whole (an opacity): the field says it as a
        // percentage (`82%`), the draft keeps the fraction (`0.82`).
        let percent = is_fraction(&row.kind, current_unit, min, max);
        let scale = if percent { 100. } else { 1. };
        let (min, max, step, number) = (min * scale, max * scale, step * scale, number * scale);
        let shown = if percent {
            "%".to_owned()
        } else if unit.is_empty() {
            spec_unit.map(display_unit).unwrap_or_default()
        } else {
            unit.clone()
        };
        let (change, commit) = (entity.clone(), entity.clone());
        let (id, commit_id) = (row.id.clone(), row.id.clone());
        let slider = Slider::new(element_id("slider", &row.id), number)
            .range(min, max.max(number))
            .step(step)
            .decimals(decimals_for(&[step, min, number]))
            .min_track(TRACK_MIN)
            .plain_field()
            .field_width(FIELD_WIDTH)
            .disabled(locked)
            .editable_inherited(row.inherited)
            .tone(tone_of(row))
            .on_change(move |next, _, cx| {
                let raw = written_number(next / scale, &unit);
                change.update(cx, |shell, cx| shell.look_write(&id, &raw, cx));
            })
            .on_commit(move |_, _, cx| {
                commit.update(cx, |shell, cx| shell.look_commit(&commit_id, cx));
            });
        let slider = match forced {
            Some(state) => slider.preview(state),
            None => slider,
        };
        if shown.is_empty() {
            slider
        } else {
            slider.unit(shown)
        }
        .into_any_element()
    }

    fn look_select(
        &self,
        row: &RowModel,
        options: &[ChoiceOption],
        material_aware: bool,
        forced: Option<ControlState>,
        locked: bool,
        entity: &Entity<Shell>,
    ) -> AnyElement {
        let (entity, id) = (entity.clone(), row.id.clone());
        let is_material = material_aware
            && self
                .settings
                .registry()
                .param(&row.id)
                .is_some_and(|param| param.kind == "material");
        let choices = options.iter().map(|option| {
            let blocked = is_material
                && option.value != row.value
                && matches!(
                    self.settings.material_availability(&option.value),
                    Availability::Blocked(_)
                );
            let mut choice = Choice::new(option.value.clone(), option.label.clone());
            choice.disabled = blocked;
            choice
        });
        let select = Select::new(element_id("select", &row.id))
            .choices(choices)
            .selected(row.value.clone())
            .width(layout::CONTROL)
            .disabled(locked)
            .editable_inherited(row.inherited)
            .on_select(move |choice, _, cx| {
                let raw = choice.to_string();
                entity.update(cx, |shell, cx| shell.look_write(&id, &raw, cx));
            });
        match forced {
            Some(state) => select.preview(state),
            None => select,
        }
        .into_any_element()
    }

    /// A set: a chip per value, under the label across the row ([`super::row_view`]); each
    /// check writes the whole set, in the registry's order, and the last ones the set must keep
    /// stay checked.
    fn look_value_set(
        &self,
        row: &RowModel,
        options: &[ChoiceOption],
        min_items: u32,
        forced: Option<ControlState>,
        locked: bool,
        entity: &Entity<Shell>,
    ) -> AnyElement {
        let allowed: Vec<String> = options.iter().map(|option| option.value.clone()).collect();
        let chosen: Vec<String> = value_set::names(&row.value).map(str::to_owned).collect();
        let (entity, id, current) = (entity.clone(), row.id.clone(), row.value.clone());
        let chips = Chips::new(element_id("chips", &row.id))
            .choices(
                options
                    .iter()
                    .map(|option| Choice::new(option.value.clone(), option.label.clone())),
            )
            .chosen(chosen)
            .align_end()
            .min(min_items as usize, crate::kinds_page::kept_tip(min_items))
            .disabled(locked)
            .editable_inherited(row.inherited)
            .on_toggle(move |name, _, _, cx| {
                if let Some(next) = value_set::toggled(&current, &allowed, name, min_items) {
                    entity.update(cx, |shell, cx| shell.look_write(&id, &next, cx));
                }
            });
        match forced {
            Some(state) => chips.preview(state, 0),
            None => chips,
        }
        .into_any_element()
    }

    /// The picker of a colour: the Theme colours on the left, a free colour on the right, OK and
    /// Cancel. Each change goes into the draft (the desktop follows it live) inside one gesture; OK
    /// ends it, Cancel and Esc give the draft back. `None`: not a colour the picker reads.
    fn look_color(
        &mut self,
        row: &RowModel,
        forced: Option<ControlState>,
        locked: bool,
        entity: &Entity<Shell>,
    ) -> Option<AnyElement> {
        let picker = self.look_color_picker(row, "color", forced, locked)?;
        let (preview, accept, revert) = (entity.clone(), entity.clone(), entity.clone());
        let (preview_id, accept_id) = (row.id.clone(), row.id.clone());
        Some(
            picker
                .on_preview(move |choice, _, cx| {
                    let raw = stored_text(choice);
                    preview.update(cx, |shell, cx| shell.look_write(&preview_id, &raw, cx));
                })
                .on_accept(move |choice, _, cx| {
                    let raw = stored_text(choice);
                    accept.update(cx, |shell, cx| {
                        shell.look_write(&accept_id, &raw, cx);
                        shell.look_commit(&accept_id, cx);
                    });
                })
                .on_revert(move |_, cx| {
                    revert.update(cx, |shell, cx| {
                        shell.look_cancel_gesture(cx);
                    });
                })
                .into_any_element(),
        )
    }

    /// The line `Veil`: the colour picker of the veil's colour, whose alpha slider is
    /// replaced by `Strength` and `Depth`. The trigger shows the colour at its strength and says the
    /// three values (`Default · 35 % · 25 %`); the three preview live in one gesture and are written
    /// together at OK, Cancel and Esc give the draft back. `None`: not a colour the picker reads.
    fn look_veil(
        &mut self,
        row: &RowModel,
        veil: &Veil,
        forced: Option<ControlState>,
        locked: bool,
        entity: &Entity<Shell>,
    ) -> Option<AnyElement> {
        let picker = self.look_color_picker(row, "veil", forced, locked)?;
        let sliders = [
            PickerSlider::new("Strength", veil.strength_value as f32),
            PickerSlider::new("Depth", veil.depth_value as f32).track(SliderTrack::Depth),
        ];
        let (preview, accept, revert) = (entity.clone(), entity.clone(), entity.clone());
        let (preview_veil, accept_veil) = (veil.clone(), veil.clone());
        Some(
            picker
                .alpha(false)
                .sliders(sliders)
                .on_preview_values(move |choice, values, _, cx| {
                    let raw = stored_text(choice);
                    let (strength, depth) = veil_values(values);
                    preview.update(cx, |shell, cx| {
                        shell.look_write_veil(&preview_veil, &raw, strength, depth, cx);
                    });
                })
                .on_accept_values(move |choice, values, _, cx| {
                    let raw = stored_text(choice);
                    let (strength, depth) = veil_values(values);
                    accept.update(cx, |shell, cx| {
                        shell.look_write_veil(&accept_veil, &raw, strength, depth, cx);
                        shell.look_commit(&accept_veil.color, cx);
                    });
                })
                .on_revert(move |_, cx| {
                    revert.update(cx, |shell, cx| {
                        shell.look_cancel_gesture(cx);
                    });
                })
                .into_any_element(),
        )
    }

    /// The colour picker of `row` before its callbacks: the value, the Theme colours it offers, the
    /// one it points to and what its alpha follows. `kind` names its element (`color`, `veil`).
    fn look_color_picker(
        &mut self,
        row: &RowModel,
        kind: &str,
        forced: Option<ControlState>,
        locked: bool,
    ) -> Option<ColorPicker> {
        if self.theme_ui.colors.is_empty() {
            self.look_refresh_colours();
        }
        let resolve = |id: &str| self.settings.param_value(id).ok();
        let element = element_id(kind, &row.id);
        let token = read_token_alpha(&row.value, resolve);
        // An icon color may be `auto`: its list leads with the entry that says so.
        let auto = is_icon_color(&row.id).then(|| self.look_auto_entry());
        let is_auto = auto.is_some() && row.value.trim().eq_ignore_ascii_case(AUTO);
        let picker = match (&token, &auto) {
            (_, Some(entry)) if is_auto => ColorPicker::new(element, entry.color),
            (Some(token), _) => ColorPicker::new(element, token.color),
            (None, _) => ColorPicker::parse(element, &row.value).ok()?,
        }
        .disabled(locked)
        .editable_inherited(row.inherited)
        .tone(tone_of(row))
        .label(row.reading.text.clone())
        .width(layout::control_of(row))
        .initially_open(self.theme_ui.demo_open_picker.as_deref() == Some(row.id.as_str()));
        let picker = match forced {
            Some(state) => picker.preview(state),
            None => picker,
        };
        let mut colors = self.theme_colors_without(&row.id);
        colors.splice(0..0, auto);
        // The Theme colour the value points to, read in the value the row shows (a rule is drawn
        // from the row, not from the draft: a layer may write it).
        let written =
            loof_settings_model::engine::Values::from([(row.id.clone(), row.raw.clone())]);
        let reference = foundation_reference(self.settings.registry(), &written, &row.id);
        let reference = if is_auto {
            Some(AUTO_REFERENCE.to_owned())
        } else {
            reference
        };
        // A Theme colour the list does not offer (the row itself, a token that would make a cycle)
        // reads as a free colour.
        let reference = reference
            .or_else(|| token.as_ref().and_then(|token| token.reference.clone()))
            .filter(|reference| {
                colors
                    .iter()
                    .any(|entry| entry.reference.as_ref().is_some_and(|own| own == reference))
            })
            .map(SharedString::from);
        let picker = match (&reference, &token) {
            (Some(_), None) => picker.with_alpha(1.),
            _ => picker,
        };
        let link = token
            .as_ref()
            .filter(|_| reference.is_some())
            .and_then(|token: &TokenColour| token.link.clone());
        let default_link = self.default_alpha_link(&row.id);
        Some(
            picker
                .theme_colors(colors)
                .reference(reference)
                .alpha_link(link)
                .default_alpha_link(default_link),
        )
    }

    /// The entry `Auto` of an icon color: its swatch is the text colour of the Theme beside its
    /// accent, the two inks an icon takes when no colour is set.
    fn look_auto_entry(&mut self) -> PaletteColor {
        if self.theme_ui.colors.is_empty() {
            self.look_refresh_colours();
        }
        let of = |id: &str, fallback: u32| {
            self.theme_ui
                .colors
                .iter()
                .find(|(own, _)| own == id)
                .map_or_else(|| gpui::rgb(fallback), |(_, entry)| entry.color)
        };
        PaletteColor::automatic(
            "Auto",
            of("palette.text.default", 0xc9cdd8),
            of("palette.accent.rest", 0xb853ca),
            "Text, Accent for gloof drawings",
        )
    }

    /// A single-line text field; it writes on every keystroke, in one gesture, and the row of the
    /// next setting ends it.
    fn look_text(&mut self, row: &RowModel, locked: bool, cx: &mut Context<Self>) -> AnyElement {
        let input = self.theme_text_input(&row.id, locked, false, cx);
        // Editable even when inherited: only the look says so.
        input.update(cx, |input, cx| input.set_inherited(row.inherited, cx));
        div().w_full().child(input).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fraction_is_said_as_a_percentage_and_written_back_as_a_fraction() {
        assert!(is_fraction("number", "", 0., 1.));
        assert!(!is_fraction("number", "", 0., 100.), "a plain count");
        assert!(
            !is_fraction("length", "px", 0., 1.),
            "a length keeps its unit"
        );
        assert!(
            !is_fraction("number", "", 0.5, 1.),
            "a range that does not start at 0"
        );
        // 82 % on the field is 0.82 in the draft, and the noise of the division is gone.
        assert_eq!(written_number(82. / 100., ""), "0.82");
        assert_eq!(written_number(7. / 100., ""), "0.07");
        assert_eq!(written_number(7.5 / 100., ""), "0.075");
        assert_eq!(written_number(100. / 100., ""), "1");
        assert_eq!(written_number(24., "px"), "24px");
    }
}
