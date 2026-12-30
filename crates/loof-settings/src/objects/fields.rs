//! One row per setting: the widget comes from the registry `kind` (table of
//! [`crate::kinds`]), the value's inheritance reads on the row.
//!
//! - an inheriting row shows its effective value, the source ("Defaults", "Module
//!   defaults") in a clickable chip, and in the value list the inherited option carries the
//!   suffix "(default)"; choosing that option removes the override instead of copying it;
//! - as in the Theme editor, two buttons always reserved at the end of the row: "↶ Undo
//!   unsaved change" when the value differs from the saved one (it restores it), "⛓ Inherit this
//!   setting from …" when the row has its own value, which then carries the orchid bar (it
//!   removes it);
//! - a default value itself ("Defaults", Module defaults) directly displays the product
//!   values, with no suffix or chip.

use std::rc::Rc;

use gpui::{AnyElement, App, Context, IntoElement, SharedString, div, prelude::*, px};
use loof_gpui_kit::choice_cards::{Choice, ChoiceCards};
use loof_gpui_kit::icon_grid::{IconChoice, IconGrid, row_width};
use loof_gpui_kit::number_field::NumberField;
use loof_gpui_kit::segmented::Segmented;
use loof_gpui_kit::select::Select;
use loof_gpui_kit::slider::Slider;
use loof_gpui_kit::switch::Switch;
use loof_gpui_kit::tokens::Tokens;
use loof_settings_model::engine::CARDS_MAX_OPTIONS;
use loof_settings_model::objects::{Field, loosely_equal};
use serde_json::Value;

use super::{Binding, InputSpec, Target};
use crate::app::Shell;

/// What a row of lines knows about its context.
pub(crate) struct RowCtx {
    /// An identifier prefix unique to the page (`dock-main-dock`).
    pub id: String,
    pub target: Target,
    /// Carve's single column (400 px): selects and tile grids fill the room they are given
    /// instead of keeping the width of the Settings pages' control column.
    pub compact: bool,
}

/// The callback that writes the chosen value: if it equals the inherited value, the override is
/// removed (the row "follows" the source).
pub(crate) type Commit = Rc<dyn Fn(Value, &mut App)>;

const NUMBER_KINDS: [&str; 5] = ["number", "integer", "length", "percent", "duration"];

fn number_value(kind: &str, value: f64) -> Value {
    if kind == "integer" || (value.fract() == 0. && value.abs() < 1e15) {
        Value::from(value as i64)
    } else {
        serde_json::Number::from_f64(value).map_or(Value::Null, Value::Number)
    }
}

/// The two end-of-row buttons of the Theme editor ("↶" and "⛓", 26 px each) and their
/// gap: an always reserved place.
const ROW_ACTIONS_GAP: f32 = 4.;
const ROW_ACTIONS_WIDTH: f32 = 26. + ROW_ACTIONS_GAP + 26.;

/// The room of a tile grid (Artwork) in the control column of a row
/// ([`super::lines::CONTROL_WIDTH`]), minus the gap and the end-of-row buttons: a wider grid
/// goes under the label, across the full width of the row, instead of folding in there.
const VISUAL_INLINE_BUDGET: f32 =
    super::lines::CONTROL_WIDTH - super::lines::TRAILING_GAP - ROW_ACTIONS_WIDTH;

/// The number of tiles of an illustrated choice grid: the registry values and those shown
/// grayed out (vertical edges).
fn visual_tiles(field: &Field) -> usize {
    let extras = super::pictograms::unavailable_choices(&field.id, &field.key)
        .iter()
        .filter(|(value, ..)| !field.choices.iter().any(|(known, _)| known == value))
        .count();
    field.choices.len() + extras
}

/// The Artwork marks keep large tiles (drawing above the label): at 18 px, a mark is hard
/// to recognize. The other visual enumerations are compact chips.
fn uses_tiles(field: &Field) -> bool {
    field.visual && field.key == "design"
}

/// A visual enumeration as compact chips: its control column extends over the free room
/// of the row, where the chips fit on one row.
fn uses_chips(field: &Field) -> bool {
    field.visual && !field.choices.is_empty() && !uses_tiles(field)
}

/// The row puts its control across the full width, under the label: lists and tables (one field per
/// key), and tile grids too wide for the control column ([`VISUAL_INLINE_BUDGET`]).
fn is_wide(field: &Field) -> bool {
    if field.choices.is_empty() {
        return false;
    }
    matches!(field.kind.as_str(), "string_list" | "string_map")
        || (uses_tiles(field) && row_width(visual_tiles(field)) > VISUAL_INLINE_BUDGET)
}

/// The words of a choice as its control says them: the value the row inherits carries ` (default)`
/// in a list or a card (a visual enumeration says it in a note of its tile instead). A segment never
/// does (owner's review of 20 Nov): the row's `Reset` already says the value is the inherited one.
fn choice_label(field: &Field, value: &str, label: &str, segment: bool) -> String {
    if !segment && field.inherits && field.inherited.is_some() && value == field.inherited_text() {
        format!("{label} (default)")
    } else {
        label.to_owned()
    }
}

/// The most letters a segment holds in the column of a row.
const COLUMN_SEGMENT_CHARS: usize = 18;
/// In the column of a row, a slider's track and its field: what fits the column.
const COLUMN_TRACK: f32 = loof_gpui_kit::slider::ROW_TRACK_MIN;
const COLUMN_FIELD: f32 = loof_gpui_kit::slider::ROW_FIELD_WIDTH;

/// A segment whose words do not fit the column of a row (`Always on top`, `Windows can cover`,
/// `Auto-hide`). In the full window it stands at the right of its row all the same, as wide as its
/// words, like every other control (owner's review of 26 Nov); in the narrow column it goes under
/// its label.
pub(crate) fn is_long_segment(field: &Field) -> bool {
    !field.visual
        && !field.choices.is_empty()
        && field.choices.len() <= CARDS_MAX_OPTIONS
        && field
            .choices
            .iter()
            .map(|(value, label)| choice_label(field, value, label, true).chars().count())
            .sum::<usize>()
            > COLUMN_SEGMENT_CHARS
}

/// The field is set with a slider: a number whose range the registry bounds.
pub(crate) fn is_slider_field(field: &Field) -> bool {
    NUMBER_KINDS.contains(&field.kind.as_str())
        && matches!((field.min, field.max), (Some(min), Some(max)) if min < max)
}

/// In Carve's column, a control sits in the column of its row, except what needs the width: the
/// editors of a list, a table or a gallery, the labelled drawings, and a segment of long words.
pub(crate) fn needs_the_width(field: &Field) -> bool {
    let kind = field.kind.as_str();
    let segment = is_long_segment(field);
    super::datetime::is_blocks_field(field)
        || super::gloofy::is_expressions_field(field)
        || (matches!(kind, "string_list" | "string_map") && !field.choices.is_empty())
        || (field.visual && field.key != "edge")
        || segment
}

impl Shell {
    pub(crate) fn obj_committer(
        &self,
        ctx: &RowCtx,
        field: &Field,
        cx: &mut Context<Self>,
    ) -> Commit {
        let entity = cx.entity();
        let target = ctx.target.clone();
        let key = field.key.clone();
        // Choosing the value that already applies without an override (inherited, or product
        // constant in Defaults) removes the key instead of materializing it.
        let inherited = field.inherited.clone();
        Rc::new(move |value, cx| {
            let write = match &inherited {
                Some(inherited) if loosely_equal(inherited, &value) => None,
                _ => Some(value),
            };
            let (target, key) = (target.clone(), key.clone());
            entity.update(cx, move |shell, cx| {
                shell.obj_write_field(&target, &key, write, cx)
            });
        })
    }

    pub(crate) fn obj_field_control(
        &mut self,
        t: &Tokens,
        ctx: &RowCtx,
        field: &Field,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = |what: &str| SharedString::from(format!("{}-{what}-{}", ctx.id, field.key));
        let commit = self.obj_committer(ctx, field, cx);
        let kind = field.kind.as_str();
        if kind == "bool" {
            let checked = field.effective() == Some(&Value::Bool(true));
            return Switch::new(id("switch"), checked)
                .compact()
                .on_toggle(move |on, _, cx| commit(Value::Bool(on), cx))
                .into_any_element();
        }
        if super::datetime::is_blocks_field(field) {
            return self.obj_datetime_editor(t, ctx, field, cx);
        }
        if super::gloofy::is_expressions_field(field) {
            return self.obj_gloofy_gallery(t, ctx, field, commit, cx);
        }
        if kind == "string_list" && !field.choices.is_empty() {
            return super::lists::string_list_editor(t, &ctx.id, field, commit);
        }
        if kind == "string_map" && !field.choices.is_empty() {
            return self.obj_string_map_editor(t, ctx, field, cx);
        }
        if NUMBER_KINDS.contains(&kind) {
            return self.obj_number_control(ctx, field, id("number"), commit);
        }
        if field.key == "monitor" {
            return self.obj_monitor_control(ctx, field, id("monitor"), commit);
        }
        if field.visual && !field.choices.is_empty() {
            return self.obj_visual_control(t, ctx, field, id("grid"), commit);
        }
        if !field.choices.is_empty() {
            return self.obj_choice_control(ctx, field, id("choice"), commit);
        }
        if matches!(
            kind,
            "string" | "text" | "font" | "easing" | "shadow" | "border" | "weight"
        ) {
            return self.obj_text_control(ctx, field, cx);
        }
        div()
            .text_size(px(t.typography.small))
            .text_color(t.colors.text_muted)
            .child(SharedString::from(field.effective_text()))
            .into_any_element()
    }

    fn obj_number_control(
        &self,
        ctx: &RowCtx,
        field: &Field,
        id: SharedString,
        commit: Commit,
    ) -> AnyElement {
        let min = field.min.unwrap_or(0.);
        let value = field
            .effective()
            .and_then(Value::as_f64)
            .unwrap_or(field.min.unwrap_or(0.));
        let max = field
            .max
            .unwrap_or_else(|| (value * 2.).max(min + 100.).ceil())
            .max(value);
        let step = field.step.unwrap_or(1.);
        let kind = field.kind.clone();
        // A range bounded by the registry is also set with the slider, as in Theme and Effects.
        if let (Some(min), Some(max)) = (field.min, field.max)
            && min < max
        {
            let slider = Slider::new(id, value.clamp(min, max))
                .range(min, max)
                .step(step)
                .decimals(usize::from(step.fract() != 0.))
                .on_change(move |next, _, cx| commit(number_value(&kind, next), cx));
            // The track can be shorter than the validated range: the field still takes it all.
            let slider = match field.slider_max {
                Some(track_max) => slider.track_range(track_max, field.slider_step),
                None => slider,
            };
            let slider = if ctx.compact {
                slider
                    .min_track(COLUMN_TRACK)
                    .plain_field()
                    .field_width(COLUMN_FIELD)
            } else {
                slider
            };
            // The slider field is narrow: a long unit ("characters") would be cut there, the
            // row's label already states it.
            return match &field.unit {
                Some(unit) if unit.chars().count() <= 4 => slider.unit(unit.clone()),
                _ => slider,
            }
            .into_any_element();
        }
        let mut input = NumberField::new(id, value)
            .range(min, max)
            .step(step)
            .decimals(usize::from(step.fract() != 0.))
            .stepper()
            .width(if ctx.compact { 154. } else { 190. })
            .on_change(move |next, _, cx| commit(number_value(&kind, next), cx));
        if let Some(unit) = &field.unit {
            input = input.unit(unit.clone());
        }
        input.into_any_element()
    }

    fn obj_choice_control(
        &self,
        ctx: &RowCtx,
        field: &Field,
        id: SharedString,
        commit: Commit,
    ) -> AnyElement {
        // Carve's column reads these as a segment: the cards of the pages would be taller for the
        // same short words.
        let segment = ctx.compact && field.choices.len() <= CARDS_MAX_OPTIONS;
        let choices: Vec<Choice> = field
            .choices
            .iter()
            .map(|(value, label)| {
                let choice = Choice::new(value.clone(), choice_label(field, value, label, segment));
                // The sentence of a value (`Auto-hide`: the Dock slides away…), in its tooltip.
                match field.choice_description(value) {
                    Some(sentence) => choice.description(sentence.to_owned()),
                    None => choice,
                }
            })
            .collect();
        let selected = field.effective_text();
        let on_select = move |value: &SharedString, _: &mut gpui::Window, cx: &mut App| {
            commit(Value::String(value.to_string()), cx);
        };
        if segment {
            let segmented = Segmented::new(id);
            // At the right of its row it is as wide as its words; anywhere else it fills its room.
            let segmented = if is_long_segment(field) && self.is_extended() {
                segmented
            } else {
                segmented.fill()
            };
            segmented
                .choices(choices)
                .selected(selected)
                .on_select(on_select)
                .into_any_element()
        } else if field.choices.len() <= CARDS_MAX_OPTIONS {
            ChoiceCards::new(id)
                .choices(choices)
                .selected(selected)
                .on_select(on_select)
                .into_any_element()
        } else {
            let select = Select::new(id).choices(choices).selected(selected);
            let select = if ctx.compact {
                select.fill()
            } else {
                select.width(380.)
            };
            select.on_select(on_select).into_any_element()
        }
    }

    /// A visual enumeration (registry `widget = "visual"`: Artwork, surface, alignment…):
    /// a grid of illustrated tiles, the description of each value in a tooltip.
    /// The inherited value carries the "default" mention; choosing it removes the override. Values
    /// not yet supported (vertical edges) follow, grayed out, with their reason in a tooltip.
    fn obj_visual_control(
        &self,
        t: &Tokens,
        ctx: &RowCtx,
        field: &Field,
        id: SharedString,
        commit: Commit,
    ) -> AnyElement {
        let inherited = field.inherited_text();
        let mark_default = field.inherits && field.inherited.is_some();
        let ink = super::pictograms::Ink::from_tokens(t);
        let choices = field.choices.iter().map(|(value, label)| {
            let mut choice = IconChoice::new(value.clone(), label.clone());
            if let Some(description) = field.choice_description(value) {
                choice = choice.description(description.to_owned());
            }
            if mark_default && *value == inherited {
                choice = choice.note("Default");
            }
            if let Some(picture) = super::pictograms::pictogram(&field.id, &field.key, value, &ink)
            {
                choice = choice.picture(picture);
            }
            choice
        });
        let unavailable = super::pictograms::unavailable_choices(&field.id, &field.key)
            .iter()
            .filter(|(value, ..)| !field.choices.iter().any(|(known, _)| known == value))
            .map(|(value, label, reason)| {
                let mut choice = IconChoice::new(*value, *label)
                    .description(*reason)
                    .disabled(true);
                if let Some(picture) =
                    super::pictograms::pictogram(&field.id, &field.key, value, &ink)
                {
                    choice = choice.picture(picture);
                }
                choice
            });
        IconGrid::new(id)
            .compact(uses_chips(field))
            .bare(ctx.compact && field.key == "edge")
            // From the right, as every control of a row (owner's review of 25 Nov).
            .end(!is_wide(field))
            .choices(choices)
            .choices(unavailable)
            .selected(field.effective_text())
            .on_select(move |value: &SharedString, _, cx| {
                commit(Value::String(value.to_string()), cx);
            })
            .into_any_element()
    }

    /// The choice of a screen: those the core knows; the value of an unplugged screen stays
    /// readable.
    fn obj_monitor_control(
        &self,
        ctx: &RowCtx,
        field: &Field,
        id: SharedString,
        commit: Commit,
    ) -> AnyElement {
        let mut choices: Vec<(String, String)> = Vec::new();
        // A Module option also chooses the screen of the anchor or of the cursor.
        if !matches!(ctx.target, Target::Instance(..)) {
            choices.push(("anchor".to_owned(), "Trigger monitor".to_owned()));
            choices.push(("cursor".to_owned(), "Monitor under cursor".to_owned()));
        }
        if !self
            .objects
            .monitors
            .iter()
            .any(|monitor| monitor.target == "primary")
        {
            choices.push(("primary".to_owned(), "Primary display".to_owned()));
        }
        for monitor in &self.objects.monitors {
            if !choices.iter().any(|(value, _)| *value == monitor.target) {
                choices.push((monitor.target.clone(), monitor.label.clone()));
            }
        }
        let effective = field.effective_text();
        if !effective.is_empty() && !choices.iter().any(|(value, _)| *value == effective) {
            choices.push((
                effective.clone(),
                format!("{effective} · currently disconnected"),
            ));
        }
        let inherited = field.inherited_text();
        let mark_default = field.inherits && field.inherited.is_some();
        let select = Select::new(id)
            .choices(choices.into_iter().map(|(value, label)| {
                let label = if mark_default && value == inherited {
                    format!("{label} (default)")
                } else {
                    label
                };
                Choice::new(value, label)
            }))
            .selected(effective);
        let select = if ctx.compact {
            select.fill()
        } else {
            select.width(380.)
        };
        select
            .on_select(move |value: &SharedString, _, cx| {
                commit(Value::String(value.to_string()), cx);
            })
            .into_any_element()
    }

    fn obj_text_control(
        &mut self,
        ctx: &RowCtx,
        field: &Field,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let expected = field
            .explicit
            .as_ref()
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let placeholder = if field.inherits {
            if field.inherited.is_some() {
                format!("{} (default)", field.inherited_text())
            } else if field.required {
                "Required".to_owned()
            } else {
                "Optional".to_owned()
            }
        } else if field.inherited.is_none() && !field.required {
            "Optional".to_owned()
        } else {
            field.inherited_text()
        };
        let input = self.obj_input(
            &format!("{}-text-{}", ctx.id, field.key),
            Binding::Field(ctx.target.clone(), field.key.clone()),
            InputSpec {
                expected: &expected,
                placeholder: &placeholder,
                max_chars: field.max_length.map(|max| max as usize),
                hold: false,
            },
            cx,
        );
        div().w_full().child(input).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_grids_keep_room_for_both_row_actions() {
        // 380 px column, 8 px gap, "↶" and "⛓": 316 px, i.e. three tiles in a row.
        assert_eq!(VISUAL_INLINE_BUDGET, 316.);
        assert!(row_width(3) <= VISUAL_INLINE_BUDGET);
        assert!(
            row_width(6) > VISUAL_INLINE_BUDGET,
            "Artwork spans the line"
        );
    }

    /// An enumeration of the Dock: `choices` as (value, label), the default one named when the row
    /// inherits.
    fn segment(choices: &[(&str, &str)], inherited: Option<&str>) -> Field {
        Field {
            id: "dock.handle.width".to_owned(),
            key: "handle_width".to_owned(),
            label: "Handle width".to_owned(),
            kind: "enum".to_owned(),
            choices: choices
                .iter()
                .map(|(value, label)| ((*value).to_owned(), (*label).to_owned()))
                .collect(),
            choice_descriptions: Vec::new(),
            min: None,
            max: None,
            step: None,
            slider_max: None,
            slider_step: None,
            unit: None,
            max_length: None,
            description: None,
            hint: None,
            warning: None,
            explicit: None,
            inherited: inherited.map(|value| Value::String(value.to_owned())),
            inherits: inherited.is_some(),
            visual: false,
            repeatable: false,
            required: false,
            group: None,
            live: false,
            inactive: None,
            parent: None,
        }
    }

    #[test]
    fn a_segment_whose_words_overflow_the_column_goes_under_the_label() {
        // A segment never says `(default)` (owner's review of 20 Nov): its words alone count, the
        // inherited one as the others.
        let hint = segment(
            &[("handle", "Handle"), ("nothing", "Nothing")],
            Some("handle"),
        );
        assert!(!needs_the_width(&hint));
        assert!(!needs_the_width(&segment(
            &[("full", "Dock length"), ("fixed", "Fixed")],
            Some("full")
        )));
        // Three long words do not hold in the column, whatever the row inherits.
        let visibility = [
            ("always", "Always on top"),
            ("cover", "Windows can cover"),
            ("auto_hide", "Auto-hide"),
        ];
        assert!(needs_the_width(&segment(&visibility, Some("always"))));
        assert!(needs_the_width(&segment(&visibility, None)));
        // Short words stay in it.
        let zone = segment(
            &[("start", "Start"), ("center", "Center"), ("end", "End")],
            None,
        );
        assert!(!needs_the_width(&zone));
    }

    #[test]
    fn a_choice_says_it_is_the_default_only_in_a_list_and_when_the_row_inherits_it() {
        let field = segment(
            &[("handle", "Handle"), ("nothing", "Nothing")],
            Some("handle"),
        );
        assert_eq!(
            choice_label(&field, "handle", "Handle", false),
            "Handle (default)"
        );
        assert_eq!(choice_label(&field, "nothing", "Nothing", false), "Nothing");
        // A segment: the row's `Reset` says it.
        assert_eq!(choice_label(&field, "handle", "Handle", true), "Handle");
        let bare = segment(&[("handle", "Handle")], None);
        assert_eq!(choice_label(&bare, "handle", "Handle", false), "Handle");
    }
}
