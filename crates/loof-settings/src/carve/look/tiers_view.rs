//! The control of a row, whatever it is, with what it adds for a line that has tiers:
//! the steps drawn as corners, then `Custom` with an icon, on the line. The slider and its field are
//! always there, off on a step (they show its length) and on on `Custom`, so the line never changes
//! size with the step, a preview included: after the strip when the line has room, under it when it
//! has not ([`RowControl::cell`]). The button of a block stays glued to the strip.
//!
//! A step is a corner drawn with the radius of the step (`Small` to `Pill`); each one names itself in
//! a tooltip, and the one the line follows is lit. Pointing at one previews it on the desktop
//! (`Preview on your desktop · nothing written`, Esc and leaving it give the draft back); clicking one
//! writes the alias of its step (`{shape.radius-lg}`), so the line keeps following the scale.
//! `Custom`, the pencil, writes the length the line has now as a literal, and the slider comes.
//! On a block whose sides differ the strip is off and nothing is lit, and the shared
//! control says the values joined (`0 · 0 · 1 · 0 px`), in the place the slider takes.

use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, SharedString, Stateful,
    Styled, Window, div, prelude::*, px,
};
use loof_gpui_kit::icons::{Icon, icon};
use loof_gpui_kit::interaction::ControlState;
use loof_gpui_kit::tokens::{Tokens, tokens};
use loof_gpui_kit::tooltip::tooltip_text;
use loof_settings_model::engine::WidgetSpec;
use loof_settings_model::theme_editor::look::{RowModel, TierOption, TierSet};

use crate::app::Shell;

/// The tooltip of the last button: a length that follows no step.
pub(crate) const CUSTOM: &str = "Custom";

/// The corner of a step's drawing, in logical pixels: the box the radius is drawn in.
const CORNER: (f32, f32) = (13., 10.);
/// The width of a button of the strip and the height of the control.
const STEP: (f32, f32) = (23., 28.);
/// The space between two buttons.
const GAP: f32 = 2.;
/// The size of the icon of `Custom`.
const CUSTOM_ICON: f32 = 14.;

/// The width of a strip that offers `steps` steps and `Custom`.
pub(crate) fn strip_width(steps: usize) -> f32 {
    let buttons = (steps + 1) as f32;
    buttons * STEP.0 + (buttons - 1.) * GAP
}

/// The radius of a step as the corner drawing shows it: its length in pixels, kept inside the box
/// (a pill is a half-round corner).
pub(crate) fn drawn_radius(length: &str) -> f32 {
    let pixels = length
        .trim()
        .trim_end_matches("px")
        .trim()
        .parse::<f32>()
        .unwrap_or(0.);
    pixels.clamp(0., CORNER.1)
}

/// What `Custom` writes on a line that follows a step: the length it has now, as a literal. `None`
/// when the line is already custom (nothing to write).
pub(crate) fn custom_write(row: &RowModel) -> Option<String> {
    row.tiers.as_ref()?.current?;
    Some(row.value.trim().to_owned())
}

/// The space between the strip and the slider, on a line and between the two lines.
const SLIDER_GAP: (f32, f32) = (8., 4.);

/// Whether the slider and its field can be used: on `Custom` only, since on a step the length is
/// the step's and they only show it. A split block never has them (its readout is read-only), and a
/// step previewed under the pointer is a step: the slider never comes alive for a preview.
pub(crate) fn slider_enabled(set: &TierSet, split: bool) -> bool {
    !split && set.current.is_none()
}

/// The space between the leading button of a block and the control after it.
const LEAD_GAP: f32 = 8.;

/// The widths of the column of a line with tiers: `(width, narrowest)`. The slider group is always
/// there, so they depend on the number of steps, on the leading button and on the slider, never on
/// the step the line follows (the preview of a step under the pointer would make the line jump).
pub(crate) fn tiers_widths(steps: usize, lead: Option<f32>, slider: f32) -> (f32, f32) {
    let group = strip_width(steps) + lead.map_or(0., |lead| lead + LEAD_GAP);
    (group + SLIDER_GAP.0 + slider, group)
}

/// A row's control column.
pub(crate) struct RowControl {
    /// The content of the column: the control, or the strip and, when it shows, the slider after it.
    pub line: AnyElement,
    /// The width of the column when everything stands on one line.
    pub width: f32,
    /// The least width of the column: the slider drops under the strip below `width`, down to this
    /// (the strip alone). Equal to `width` for a control that never wraps.
    pub narrowest: f32,
}

impl RowControl {
    /// The column, right-aligned in the line of the row. A control that never wraps keeps its width.
    /// One that does (the strip and the slider of `Custom`) is as wide as both side by side and
    /// shrinks down to the strip: its content wraps, each part right-aligned, so the slider follows
    /// the strip when the label leaves the room and drops under it when it does not.
    pub(crate) fn cell(self) -> gpui::Div {
        self.cell_at_least(0.)
    }

    /// [`RowControl::cell`], at least `least` wide when it does not wrap: a table whose lines share
    /// a column after the control keeps that column's edge.
    pub(crate) fn cell_at_least(self, least: f32) -> gpui::Div {
        let cell = div().w(px(self.width.max(least)));
        if self.narrowest >= self.width {
            return cell.flex_none().child(self.line);
        }
        cell.flex_shrink()
            .min_w(px(self.narrowest))
            .child(self.line)
    }
}

/// The least width of the column of a row with a slider: the steps and the button of the block
/// (`steps`, `lead`), or the slider at its narrowest, whichever is wider. Under it the slider would
/// stand past the edge; above it, it drops under the steps.
pub(crate) fn slider_column_narrowest(steps: Option<usize>, lead: Option<f32>) -> f32 {
    let lead = lead.map_or(0., |lead| lead + LEAD_GAP);
    let group = steps.map_or(lead, |steps| lead + strip_width(steps));
    group.max(super::row_view::layout::CONTROL)
}

/// The column of a row with a slider, and the least width it keeps (see
/// [`slider_column_narrowest`]).
pub(crate) struct SliderColumn {
    pub line: AnyElement,
    pub narrowest: f32,
}

impl SliderColumn {
    /// The cell of the column: [`super::row_view::layout::slider_cell`], never under `narrowest`.
    pub(crate) fn cell(self) -> gpui::Div {
        super::row_view::layout::slider_cell(div())
            .min_w(px(self.narrowest))
            .child(self.line)
    }
}

/// The least width the name of a row with tiers keeps before its control wraps.
pub(crate) const LABEL_MIN: f32 = 120.;

impl Shell {
    /// The control of `row` as its line draws it. `split`: the row is the head of a block whose sides
    /// differ, so nothing the control shows or writes can be one value. `lead`: the button that
    /// opens the modal of a block, glued to the control (to the strip, when there is one: they wrap
    /// together).
    pub(crate) fn look_row_control(
        &mut self,
        row: &RowModel,
        split: bool,
        lead: Option<AnyElement>,
        forced: Option<ControlState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> RowControl {
        let lead_wide = lead.is_some().then(|| tokens(cx).spacing.control_height_sm);
        let Some(set) = row.tiers.clone() else {
            let control = if split {
                self.look_split_value(row, forced, window, cx)
            } else {
                self.look_control(row, forced, window, cx)
            };
            let wide = super::row_view::layout::control_of(row);
            let Some(lead_wide) = lead_wide else {
                return RowControl {
                    line: control,
                    width: wide,
                    narrowest: wide,
                };
            };
            let width = lead_wide + LEAD_GAP + wide;
            return RowControl {
                line: div()
                    .flex()
                    .items_center()
                    .gap(px(LEAD_GAP))
                    .children(lead)
                    .child(control)
                    .into_any_element(),
                width,
                narrowest: width,
            };
        };
        let strip = self.look_tier_strip(row, &set, split, cx);
        // The strip with the button of its block at its left: one unit, so they wrap together.
        let group = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(LEAD_GAP))
            .children(lead)
            .child(strip);
        // Always there, off on a step, so that the line never changes size with the step. Its track
        // is long enough to set a length with the mouse: when the line has no room for it
        // beside the strip, it drops under it.
        let slider = if split {
            self.look_split_value(row, forced, window, cx)
        } else {
            let off = !slider_enabled(&set, split);
            self.look_control_sized(row, forced, off, true, window, cx)
        };
        let slider_wide = if split {
            super::row_view::layout::control_of(row)
        } else {
            super::row_view::layout::SLIDER_CONTROL_COMFORT
        };
        let (width, narrowest) = tiers_widths(set.options.len(), lead_wide, slider_wide);
        RowControl {
            line: div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap_x(px(SLIDER_GAP.0))
                .gap_y(px(SLIDER_GAP.1))
                .child(group)
                .child(div().flex_none().w(px(slider_wide)).child(slider))
                .into_any_element(),
            width,
            narrowest,
        }
    }

    /// The control of a row with a slider in the column of every slider (owner's decision of 6 Dec):
    /// `lead` (the button of a block) and the steps first, at their fixed width, then the slider,
    /// whose track takes the rest. On a step the slider is shown off: the length is the step's. When
    /// the column has no room for both (a narrow window, the modal of the corners), the slider drops
    /// under the steps, right-aligned, rather than past the edge.
    pub(crate) fn look_slider_column(
        &mut self,
        row: &RowModel,
        lead: Option<AnyElement>,
        forced: Option<ControlState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> SliderColumn {
        let set = row.tiers.clone();
        let lead_wide = lead.is_some().then(|| tokens(cx).spacing.control_height_sm);
        let steps = set.as_ref().map_or(0, |set| set.options.len());
        let narrowest = slider_column_narrowest(set.is_some().then_some(steps), lead_wide);
        let strip = set
            .as_ref()
            .map(|set| self.look_tier_strip(row, set, false, cx));
        let off = set.as_ref().is_some_and(|set| !slider_enabled(set, false));
        let slider = self.look_control_sized(row, forced, off, true, window, cx);
        let has_group = lead.is_some() || strip.is_some();
        let group = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(LEAD_GAP))
            .children(lead)
            .children(strip);
        let line = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap_x(px(LEAD_GAP))
            .gap_y(px(SLIDER_GAP.1))
            .when(has_group, |line| line.child(group))
            .child(
                div()
                    .flex_1()
                    .min_w(px(super::row_view::layout::CONTROL))
                    .child(slider),
            )
            .into_any_element();
        SliderColumn { line, narrowest }
    }

    /// What the shared control of a split block shows: its values joined, in a field that cannot be
    /// edited (the picker, disabled, for a block of colors, which says them in its label).
    fn look_split_value(
        &mut self,
        row: &RowModel,
        forced: Option<ControlState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if matches!(row.spec, WidgetSpec::Color) {
            return self.look_control_with(row, forced, true, window, cx);
        }
        let t = tokens(cx);
        div()
            .flex()
            .items_center()
            .justify_end()
            .w(px(super::row_view::layout::control_of(row)))
            .h(px(t.spacing.control_height_sm))
            .px(px(8.))
            .rounded(px(t.radii.md))
            .border_1()
            .border_color(t.colors.control_border_rest)
            .bg(t.colors.control_bg_rest)
            .opacity(0.42)
            .cursor_not_allowed()
            .whitespace_nowrap()
            .overflow_hidden()
            .font_family(t.typography.mono.clone())
            .text_size(px(t.typography.small))
            .text_color(t.colors.text_muted)
            .child(SharedString::from(row.reading.text.clone()))
            .into_any_element()
    }

    /// The strip of `row`: the corner of each step the row offers, then `Custom`. A step writes its
    /// alias, `Custom` the literal length. `split`: the row heads a block whose sides differ, so no
    /// button is lit.
    fn look_tier_strip(
        &self,
        row: &RowModel,
        set: &TierSet,
        split: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = tokens(cx);
        let locked = split || !self.settings.appearance_available();
        let steps: Vec<AnyElement> = set
            .options
            .iter()
            .map(|option| {
                let chosen = !split && set.current == Some(option.tier);
                self.look_tier_step(row, option, chosen, locked, &t, cx)
            })
            .collect();
        let custom = self.look_tier_custom(row, !split && set.current.is_none(), locked, &t, cx);
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_end()
            .gap(px(GAP))
            .children(steps)
            .child(custom)
            .into_any_element()
    }

    /// The button of a step: a corner drawn with its radius. Pointing at it previews the step.
    fn look_tier_step(
        &self,
        row: &RowModel,
        option: &TierOption,
        chosen: bool,
        locked: bool,
        t: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tier = option.tier;
        let (choose_id, hover_id) = (row.id.clone(), row.id.clone());
        let c = t.colors;
        // The corner: two edges of a frame, rounded as the step is.
        let corner = div()
            .w(px(CORNER.0))
            .h(px(CORNER.1))
            .border_t_2()
            .border_l_2()
            .border_color(if chosen { c.text_strong } else { c.text_muted })
            .rounded_tl(px(drawn_radius(&option.length)));
        let button = tier_button(
            format!("look-tier-{}-{}", row.id, tier.label()),
            chosen,
            locked,
            format!("{} \u{b7} {}", tier.label(), option.length),
            t,
        )
        .child(corner);
        if locked {
            return button.into_any_element();
        }
        button
            .on_hover(cx.listener(move |shell, hovered: &bool, _, cx| {
                shell.look_tier_hover(&hover_id, hovered.then_some(tier), cx);
            }))
            .on_click(cx.listener(move |shell, _, _, cx| {
                shell.look_choose_tier(&choose_id, tier, cx);
            }))
            .into_any_element()
    }

    /// The last button: a length that follows no step, drawn as a pencil (set by hand). It previews
    /// nothing: it keeps the length the line has.
    fn look_tier_custom(
        &self,
        row: &RowModel,
        chosen: bool,
        locked: bool,
        t: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = t.colors;
        let row = row.clone();
        let button = tier_button(
            format!("look-tier-{}-{CUSTOM}", row.id),
            chosen,
            locked,
            CUSTOM.to_owned(),
            t,
        )
        .child(icon(Icon::Edit, px(CUSTOM_ICON)).text_color(if chosen {
            c.text_strong
        } else {
            c.text_muted
        }));
        if locked {
            return button.into_any_element();
        }
        button
            .on_click(cx.listener(move |shell, _, _, cx| shell.look_choose_custom(&row, cx)))
            .into_any_element()
    }
}

/// One button of the strip: the frame, lit when `chosen`, off when `locked`; `tip` names it.
fn tier_button(
    id: String,
    chosen: bool,
    locked: bool,
    tip: String,
    t: &Tokens,
) -> Stateful<gpui::Div> {
    let c = t.colors;
    div()
        .id(SharedString::from(id))
        .tab_index(0)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(STEP.0))
        .h(px(STEP.1))
        .border_1()
        .rounded(px(t.radii.sm))
        .when(locked, |button| button.opacity(0.42).cursor_not_allowed())
        .when(!locked, |button| button.cursor_pointer())
        .when(chosen, |button| {
            button
                .border_color(c.control_border_selected)
                .bg(c.control_bg_selected)
        })
        .when(!chosen, |button| {
            button
                .border_color(c.control_border_rest)
                .bg(c.control_bg_rest)
                .when(!locked, |button| {
                    button.hover(|style| {
                        style
                            .bg(c.control_bg_hover)
                            .border_color(c.control_border_hover)
                    })
                })
        })
        .tooltip(tooltip_text(tip))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slider_column_keeps_the_steps_and_lets_the_slider_drop_under_them() {
        use super::super::row_view::layout::CONTROL;
        // A plain slider: its narrowest is the slider's.
        assert_eq!(slider_column_narrowest(None, None), CONTROL);
        // A Radius on the page: the button of the block and the strip stand on one line.
        assert_eq!(
            slider_column_narrowest(Some(4), Some(28.)),
            28. + LEAD_GAP + strip_width(4)
        );
        // A corner in the modal: never under the slider at its narrowest.
        assert!(slider_column_narrowest(Some(4), None) >= CONTROL);
    }

    #[test]
    fn the_drawn_radius_is_the_length_kept_inside_the_corner_box() {
        assert_eq!(drawn_radius("5 px"), 5.);
        assert_eq!(drawn_radius("8px"), 8.);
        assert_eq!(
            drawn_radius("999 px"),
            CORNER.1,
            "a pill is a half-round corner"
        );
        assert_eq!(drawn_radius("auto"), 0.);
        assert_eq!(drawn_radius(""), 0.);
    }

    #[test]
    fn the_slider_is_enabled_on_custom_only() {
        use loof_settings_model::theme_editor::look::Tier;
        let set = |current| TierSet {
            options: Vec::new(),
            current,
        };
        let step = set(Some(Tier::Default));
        let custom = set(None);
        assert!(
            !slider_enabled(&step, false),
            "a step, or its preview, is off"
        );
        assert!(slider_enabled(&custom, false), "Custom has it on");
        assert!(
            !slider_enabled(&step, true) && !slider_enabled(&custom, true),
            "a split block reads its values joined, read-only"
        );
    }

    #[test]
    fn the_column_has_the_same_widths_whatever_the_step_or_the_preview() {
        // The widths take the steps, the button and the slider: nothing of what the line follows.
        let (width, narrowest) = tiers_widths(4, None, 154.);
        assert_eq!(narrowest, strip_width(4));
        assert_eq!(width, strip_width(4) + SLIDER_GAP.0 + 154.);
        let (with_width, with_narrowest) = tiers_widths(4, Some(28.), 154.);
        assert_eq!(with_narrowest, 28. + LEAD_GAP + strip_width(4));
        assert_eq!(with_width, with_narrowest + SLIDER_GAP.0 + 154.);
    }

    #[test]
    fn the_strip_is_as_wide_as_its_buttons_and_no_wider() {
        assert_eq!(strip_width(4), 5. * STEP.0 + 4. * GAP);
        assert_eq!(strip_width(1), 2. * STEP.0 + GAP);
    }
}
