//! What Look keeps of the old Theme page's controls (`engine::widget_for`). Look draws
//! the switches, colours, sliders, choices and text fields of its rows itself
//! (`carve/look/glue.rs`); this file keeps what it hands over:
//!
//! | Descriptor             | Widget                                                          |
//! | ---------------------- | --------------------------------------------------------------- |
//! | `Grid`                 | grid of previewed tiles (`custom:material-grid`, `custom:glass-preset-grid`): the Material decision |
//! | `List` `Map` `ModuleList` `PinnedList` | not ported: configuration list editors |
//!
//! It also keeps the helpers Look shares: the unit and decimals of a number, the vocabulary of a
//! switch, the reading of a literal colour, the Theme colours of the picker, and the text field of
//! a setting.

use gpui::{
    AnyElement, Context, ElementId, Entity, FontWeight, Hsla, IntoElement, SharedString, Window,
    div, linear_color_stop, linear_gradient, prelude::*, px,
};
use loof_gpui_kit::banner::{Banner, BannerKind};
use loof_gpui_kit::color::{ParsedColor, parse_color};
use loof_gpui_kit::color_picker::{AlphaLink, PaletteColor};
use loof_gpui_kit::ellipsis::Ellipsis;
use loof_gpui_kit::text_input::{TextInput, TextInputEvent};
use loof_gpui_kit::tokens::{Tokens, tokens};
use loof_settings_model::engine::{ChoiceOption, WidgetSpec};
use loof_settings_model::material_support::Availability;

use super::picker::{alpha_link, default_link_id};
use crate::app::Shell;

/// What a setting's widget must know.
pub struct Control<'a> {
    pub id: &'a str,
    pub widget: &'a WidgetSpec,
    pub value: &'a str,
    /// The document is read-only (unavailable library).
    pub locked: bool,
    /// The value is inherited from a structural source: the control stays readable and
    /// is not modified (`text-muted` text, dotted border). Always `false` in the advanced editor.
    pub inherited: bool,
    /// Namespace of element identifiers: a flow row and an advanced row of the same
    /// setting do not share widget state.
    pub scope: &'static str,
}

fn element_id(scope: &str, kind: &str, id: &str) -> ElementId {
    ElementId::from(SharedString::from(format!("{scope}-{kind}-{id}")))
}

/// The unit to write after a number: that of the current value, otherwise that of the type.
pub fn unit_of(kind: &str, current_unit: &str) -> String {
    if !current_unit.is_empty() {
        return current_unit.to_owned();
    }
    match kind {
        "length" => "px",
        "duration" => "ms",
        "percent" => "%",
        _ => "",
    }
    .to_owned()
}

/// How many decimals to show: those of the step and the bounds (a 0.01 step is not shown as
/// a whole number), at most four.
pub fn decimals_for(values: &[f64]) -> usize {
    values
        .iter()
        .map(|value| {
            let text = format!("{value:.4}");
            let trimmed = text.trim_end_matches('0').trim_end_matches('.');
            trimmed
                .split_once('.')
                .map_or(0, |(_, decimals)| decimals.len())
        })
        .max()
        .unwrap_or(0)
        .min(4)
}

/// The value of a switch in the vocabulary of the setting's default (`1`/`0` or
/// `true`/`false`).
pub fn switch_value(default: &str, on: bool) -> &'static str {
    match (default, on) {
        ("true" | "false", true) => "true",
        ("true" | "false", false) => "false",
        (_, true) => "1",
        (_, false) => "0",
    }
}

/// A literal color value that the picker reads and rewrites in its notation: `#rgb`, `#rgba`,
/// `#rrggbb`, `#rrggbbaa`, `rgb()`, `rgba()`, `oklch()` (alpha included) and `transparent`. A
/// reference (`{palette.x}`, `var()`) or an expression (`color-mix()`) stays a text field.
pub fn picker_color(value: &str) -> Option<ParsedColor> {
    parse_color(value).ok()
}

impl Shell {
    /// The Theme colors (the 19 `reference = true`) of the edited document, resolved in the draft:
    /// the flow color picker's list (`picker.rs`).
    pub(crate) fn theme_colors(&self) -> Vec<(String, PaletteColor)> {
        super::picker::foundation_entries(self.settings.registry(), |id| {
            self.settings.param_value(id).ok()
        })
    }

    /// The number setting the alpha of the colour `id` follows by default, with its current
    /// value, when its registry default is a `color-mix` with a linked alpha. The picker offers it back
    /// ("Link alpha") once the alpha has become the colour's own. `None`: the registry gives none.
    pub(crate) fn default_alpha_link(&self, id: &str) -> Option<AlphaLink> {
        let link = default_link_id(self.settings.registry(), id)?;
        alpha_link(&link, |setting| self.settings.param_value(setting).ok())
    }

    pub(crate) fn param_control(
        &mut self,
        control: &Control<'_>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = tokens(cx);
        let entity = &cx.entity();
        match control.widget {
            WidgetSpec::Grid { widget, options } => {
                self.grid_widget(control, widget, options, &t, entity)
            }
            WidgetSpec::List
            | WidgetSpec::Map
            | WidgetSpec::ModuleList
            | WidgetSpec::PinnedList => {
                not_ported(control.value, "list editor, delivered with Objects", &t)
            }
            // Look draws these itself (`carve/look/glue.rs`).
            WidgetSpec::Switch
            | WidgetSpec::Color
            | WidgetSpec::Slider { .. }
            | WidgetSpec::Cards { .. }
            | WidgetSpec::Select { .. }
            | WidgetSpec::Set { .. }
            | WidgetSpec::Text => not_ported(control.value, "edited by its row in Appearance", &t),
        }
    }

    /// `custom:material-grid` and `custom:glass-preset-grid`: tiles that show the material.
    ///
    /// Material grid: according to the core's verdict, a tile incompatible with
    /// this machine is turned off and cannot be chosen (the reason in a tooltip); Custom Blur and
    /// Custom Glass carry the "GPU" mark of their cost. Under the grid, a banner explains the
    /// current value when it is expensive or unavailable: an already saved value is
    /// never rewritten.
    fn grid_widget(
        &self,
        control: &Control<'_>,
        widget: &str,
        options: &[ChoiceOption],
        t: &Tokens,
        entity: &Entity<Shell>,
    ) -> AnyElement {
        let glass = widget == "custom:glass-preset-grid";
        let materials = widget == "custom:material-grid";
        let mut row = div().flex().flex_wrap().gap(px(8.));
        for option in options {
            let selected = option.value == control.value;
            let (entity, id, value) = (entity.clone(), control.id.to_owned(), option.value.clone());
            let availability = if materials {
                self.settings.material_availability(&option.value)
            } else {
                Availability::Ready
            };
            let blocked = availability.is_blocked() && !selected;
            let inherited = control.inherited;
            let locked = control.locked || blocked || inherited;
            let c = t.colors;
            let tile = div()
                .id(element_id(
                    control.scope,
                    &format!("tile-{}", option.value),
                    control.id,
                ))
                .tab_index(0)
                .relative()
                .overflow_hidden()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(4.))
                .w(px(88.))
                .px(px(4.))
                .py(px(6.))
                .border_1()
                .rounded(px(9.))
                .text_size(px(t.typography.micro))
                .font_weight(FontWeight::SEMIBOLD)
                .when(selected, |tile| {
                    tile.border_color(c.primary_400)
                        .bg(c.control_bg_selected)
                        .text_color(c.text_strong)
                })
                .when(!selected, |tile| {
                    tile.border_color(c.control_border_rest)
                        .bg(c.control_bg_rest)
                        .text_color(c.text_muted)
                        .hover(move |style| {
                            style
                                .border_color(c.control_border_hover)
                                .bg(c.control_bg_hover)
                                .text_color(c.text)
                        })
                })
                // An inherited value stays readable: dimmed by its colors, not by opacity.
                .when(inherited, |tile| {
                    // The chosen tile is on `raised` with a dashed `text-muted` border and its label in `text`;
                    // the others keep a dashed `border-subtle` border.
                    if selected {
                        tile.border_dashed()
                            .bg(c.raised)
                            .border_color(c.text_muted)
                            .text_color(c.text)
                    } else {
                        tile.border_dashed()
                            .border_color(c.border_subtle)
                            .text_color(c.text_muted)
                    }
                })
                .when(locked && !inherited, |tile| {
                    tile.opacity(if blocked { 0.42 } else { 0.5 })
                })
                .child(tile_preview(glass, &option.value))
                .child(SharedString::from(option.label.clone()))
                .children(match &availability {
                    Availability::Blocked(_) => Some(tile_mark(t, "Unavailable", Some(c.danger))),
                    // A cost is information, not an attention: amber is for what is not saved.
                    Availability::Warn(_) if option.value != "wallpaper" => {
                        Some(tile_mark(t, "GPU", None))
                    }
                    _ => None,
                })
                .when_some(
                    match &availability {
                        Availability::Blocked(text) | Availability::Warn(text) => {
                            Some(text.clone())
                        }
                        Availability::Ready => None,
                    },
                    |tile, text| tile.tooltip(loof_gpui_kit::tooltip::tooltip_text(text)),
                );
            row = row.child(if locked {
                tile.into_any_element()
            } else {
                tile.cursor_pointer()
                    .on_click(move |_, _, cx| {
                        entity.update(cx, |shell, cx| shell.theme_edit_control(&id, &value, cx));
                    })
                    .into_any_element()
            });
        }
        let notice = materials
            .then(|| self.settings.material_availability(control.value))
            .and_then(|availability| {
                let label = options
                    .iter()
                    .find(|option| option.value == control.value)
                    .map_or(control.value, |option| option.label.as_str());
                match availability {
                    // A capture material the PC cannot run: Windows Blur stands in on the desktop
                    // (`materials::available` of the host), the Theme stays usable and the reason
                    // says so.
                    Availability::Blocked(reason) if control.value != "wallpaper" => {
                        Some(Banner::new(
                            element_id(control.scope, "material-blocked", control.id),
                            BannerKind::Warning,
                            reason,
                        ))
                    }
                    Availability::Blocked(reason) => Some(Banner::new(
                        element_id(control.scope, "material-blocked", control.id),
                        BannerKind::Danger,
                        format!(
                            "{reason} The saved value is kept; surfaces show only their tint. Choose another material."
                        ),
                    )),
                    Availability::Warn(text) => Some(Banner::new(
                        element_id(control.scope, "material-cost", control.id),
                        BannerKind::Warning,
                        format!("{label}: {text}"),
                    )),
                    Availability::Ready => None,
                }
            });
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(row)
            .children(notice)
            .into_any_element()
    }

    /// The text field of setting `id`, created on demand.
    pub(crate) fn theme_text_input(
        &mut self,
        id: &str,
        locked: bool,
        inherited: bool,
        cx: &mut Context<Self>,
    ) -> Entity<TextInput> {
        let input = match self.text_inputs.get(id) {
            Some(input) => input.clone(),
            None => {
                let value = self.settings.param_value(id).unwrap_or_default();
                let input = cx.new(|cx| TextInput::new(cx).with_value(&value));
                let param = id.to_owned();
                cx.subscribe(&input, move |this, input, event: &TextInputEvent, cx| {
                    if matches!(event, TextInputEvent::Changed) {
                        let value = input.read(cx).value().to_owned();
                        this.theme_edit_control(&param, &value, cx);
                    }
                })
                .detach();
                self.text_inputs.insert(id.to_owned(), input.clone());
                input
            }
        };
        // An inherited value is read-only, like a locked document.
        let read_only = locked || inherited;
        let known = self.theme_ui.locked_inputs.get(id).copied();
        if known != Some(read_only) {
            self.theme_ui.locked_inputs.insert(id.to_owned(), read_only);
            input.update(cx, |input, cx| input.set_read_only(read_only, cx));
        }
        input.update(cx, |input, cx| input.set_inherited(inherited, cx));
        input
    }
}

/// The read-only value with the reason why it is not editable here.
pub fn not_ported(value: &str, reason: &str, t: &Tokens) -> AnyElement {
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

/// The preview of a material tile or glass preset (`appearance-choice-preview` of the CSS):
/// a gradient background, and on it a small glass whose material changes.
/// The mark of a material tile, a label in its top right corner: "GPU" (cost) or "Unavailable"
/// (incompatible machine). It takes no height from the tile. `fill`: the tone of a mark that warns
/// (filled, text on it); `None` for a neutral one (outlined, muted text), as the cost is.
fn tile_mark(t: &Tokens, text: &'static str, fill: Option<gpui::Hsla>) -> AnyElement {
    let c = &t.colors;
    let mark = div()
        .absolute()
        .top_0()
        .right_0()
        .px(px(5.))
        .rounded_bl(px(5.))
        .text_size(px(t.typography.micro));
    match fill {
        Some(fill) => mark.bg(fill).text_color(c.on_accent),
        None => mark
            .border_l_1()
            .border_b_1()
            .border_color(c.border)
            .bg(c.surface)
            .text_color(c.text_muted),
    }
    .child(text)
    .into_any_element()
}

fn tile_preview(glass: bool, value: &str) -> AnyElement {
    let rgb = |r: u8, g: u8, b: u8, a: f32| -> Hsla {
        gpui::Rgba {
            r: f32::from(r) / 255.,
            g: f32::from(g) / 255.,
            b: f32::from(b) / 255.,
            a,
        }
        .into()
    };
    let white = |alpha: f32| rgb(255, 255, 255, alpha);
    let backdrop = linear_gradient(
        135.,
        linear_color_stop(rgb(0x24, 0x42, 0x5e, 1.), 0.),
        linear_color_stop(rgb(0x39, 0x7f, 0x85, 1.), 1.),
    );
    // (glass background, border, radius)
    let (fill, border, radius): (gpui::Background, Hsla, f32) = match (glass, value) {
        (false, "off") => (rgb(0x19, 0x1a, 0x20, 1.).into(), white(0.24), 6.),
        (false, "wallpaper") => (white(0.08).into(), white(0.24), 6.),
        (false, "blur") => (white(0.15).into(), white(0.24), 6.),
        (false, "acrylic") => (rgb(88, 54, 92, 0.56).into(), white(0.24), 6.),
        (false, "thin") => (white(0.06).into(), white(0.38), 6.),
        (false, "mica") => (
            linear_gradient(
                145.,
                linear_color_stop(rgb(47, 71, 91, 0.88), 0.),
                linear_color_stop(rgb(91, 55, 91, 0.78), 1.),
            ),
            white(0.24),
            6.,
        ),
        (false, "mica-alt") => (
            linear_gradient(
                145.,
                linear_color_stop(rgb(88, 58, 100, 0.88), 0.),
                linear_color_stop(rgb(38, 70, 79, 0.78), 1.),
            ),
            white(0.24),
            6.,
        ),
        (false, "custom-glass") | (true, "clear-glass") => (
            linear_gradient(
                145.,
                linear_color_stop(white(0.30), 0.),
                linear_color_stop(white(0.05), 1.),
            ),
            white(0.45),
            6.,
        ),
        (true, "vivid-glass") => (
            linear_gradient(
                145.,
                linear_color_stop(rgb(255, 42, 211, 0.68), 0.),
                linear_color_stop(rgb(62, 238, 255, 0.76), 1.),
            ),
            rgb(112, 243, 255, 0.72),
            6.,
        ),
        (true, _) => (
            linear_gradient(
                160.,
                linear_color_stop(white(0.25), 0.),
                linear_color_stop(rgb(113, 199, 212, 0.12), 1.),
            ),
            white(0.24),
            8.,
        ),
        _ => (white(0.12).into(), white(0.24), 6.),
    };
    div()
        .flex()
        .items_center()
        .justify_center()
        .w(px(58.))
        .h(px(44.))
        .rounded(px(7.))
        .overflow_hidden()
        .bg(backdrop)
        .child(
            div()
                .w(px(34.))
                .h(px(28.))
                .rounded(px(radius))
                .border_1()
                .border_color(border)
                .bg(fill),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_unit_follows_the_current_value_then_the_type() {
        assert_eq!(unit_of("length", "px"), "px");
        assert_eq!(unit_of("length", ""), "px");
        assert_eq!(unit_of("duration", ""), "ms");
        assert_eq!(unit_of("percent", ""), "%");
        assert_eq!(unit_of("number", ""), "");
        assert_eq!(unit_of("number", "deg"), "deg");
    }

    #[test]
    fn decimals_follow_the_step_the_bounds_and_the_value() {
        assert_eq!(decimals_for(&[1., 0., 14.]), 0);
        assert_eq!(decimals_for(&[0.01, 0., 0.72]), 2);
        assert_eq!(decimals_for(&[0.25, 0., 3.5]), 2);
        assert_eq!(decimals_for(&[0.5]), 1);
        assert_eq!(
            decimals_for(&[0.000_01]),
            0,
            "capped, and below the shown precision"
        );
        assert_eq!(decimals_for(&[]), 0);
    }

    #[test]
    fn a_switch_writes_the_vocabulary_of_its_default() {
        assert_eq!(switch_value("0", true), "1");
        assert_eq!(switch_value("1", false), "0");
        assert_eq!(switch_value("false", true), "true");
        assert_eq!(switch_value("true", false), "false");
    }

    #[test]
    fn every_literal_color_notation_goes_to_the_color_picker() {
        for value in [
            "#b853ca",
            "#fff",
            "#b853ca80",
            "#abcd",
            "rgba(1, 2, 3, 0.5)",
            "rgba(255,255,255,.055)",
            "rgb(0 0 0 / 40%)",
            "oklch(60% 0.2 300)",
            "oklch(60% 0.2 300 / 0.4)",
            "transparent",
        ] {
            assert!(picker_color(value).is_some(), "{value}");
        }
        for value in [
            "",
            "red",
            "{palette.plane.bg}",
            "var({palette.semantic.text}, #f7f8f8)",
            "color-mix(in srgb, #fff 85%, transparent)",
            "oklch(101% 0.2 300)",
        ] {
            assert!(picker_color(value).is_none(), "{value}");
        }
    }
}
