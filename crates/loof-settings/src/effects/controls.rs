//! An Effect setting: its row (label, description, constraints, error) and its widget, chosen by
//! the `kind` → widget table of [`crate::kinds`]. No code specific to an Effect or a
//! setting: the row only knows the manifest's [`ParamSpec`].
//!
//! | manifest `kind`                             | registry `kind`    | widget                         |
//! | ------------------------------------------- | ------------------ | ------------------------------ |
//! | `boolean`                                   | `bool`             | [`Switch`]                     |
//! | `color`                                     | `color`            | [`ColorPicker`]                |
//! | `length` `radius` `blur` `border_width`     | `length`           | [`Slider`] (value in `px`)     |
//! | `number` `*_opacity`                        | `number`           | [`Slider`]                     |
//! | `choice`                                    | `enum`             | [`PreviewCards`] when every value has a preview, else [`ChoiceCards`] (≤ [`CARDS_MAX_OPTIONS`] values), else [`Select`] |
//!
//! A number without two distinct bounds has no track to drag: it keeps the numeric field alone
//! ([`NumberField`]), like the old Settings editor. A `choice` follows the convention of the
//! Objects choices: as long as the row inherits, the inherited option carries "(default)", and
//! choosing it removes the written value instead of copying it.
//!
//! **Visual choices.** A `choice` whose every value has a preview is a grid of illustrated cards
//! ([`PreviewCards`]: a preview and the name, with a "Default" tag on the value the row returns
//! to, no sentence and no "default …" line above the grid): the animations of the six situations
//! of Dock app response (Unpin, Ungroup and Attention included) play on a single Dock icon, with nothing
//! around it (`super::app_response`, `super::mini_dock`). The grid spans the whole row, under the
//! label, and the cards of a situation fit one line at the default Settings window. With Windows
//! animations off a single line under the label says so and each card shows its end state.
//!
//! **Row actions.** Like the rows of Objects and of the Theme editor, two glyph buttons always keep
//! their place at the end of the row: "↶ Undo unsaved change" when the value written at this level
//! differs from the saved one (it brings the saved one back, `EffectsDraft::undo_parameter`), and
//! "⛓" when the level has its own value (it removes it: the Effect default for the common value,
//! the common value for a surface override).
//!
//! **Color and Theme tokens.** A color goes through the Theme editor picker (trigger, plane,
//! alpha, code field, palette of the active Theme by sections: [`effect_palette`]). The swatches of
//! the tokens the setting can follow (`reference = true`, same Effect `kind`, bounds) carry their
//! reference: choosing one writes `{ "theme": "--token" }`
//! (`SettingsModel::pick_effect_param_token`), not the copied color; the trigger then shows the
//! token name and the row its place in the Theme ("↖ Primary · Attention"): the value follows
//! the Theme. A color chosen in the plane, the code field or a swatch without a reference writes a
//! free color.
//!
//! **Other Theme quantities.** A radius, a blur, a border or an opacity that can reference the
//! Theme (at least one compatible token in the active Theme) show an explicit choice
//! "Custom value" / "Theme token" (parity with the old Settings:
//! `effectThemeTokenSelect`). "Theme token" lists the compatible tokens, writes
//! `{ "theme": "--token" }` and shows the value the token has in the active Theme
//! ("Follows the Theme"). Everything goes through the model
//! ([`loof_settings_model::effect_tokens`]).

use gpui::{AnyElement, App, Entity, IntoElement, Rgba, SharedString, div, prelude::*, px};
use loof_gpui_kit::choice_cards::{Choice, ChoiceCards};
use loof_gpui_kit::color::{color_of, parse_color};
use loof_gpui_kit::color_picker::{ColorPicker, PaletteColor, swatch};
use loof_gpui_kit::ellipsis::Ellipsis;
use loof_gpui_kit::number::NumberSpec;
use loof_gpui_kit::number_field::NumberField;
use loof_gpui_kit::segmented::Segmented;
use loof_gpui_kit::select::Select;
use loof_gpui_kit::slider::Slider;
use loof_gpui_kit::switch::Switch;
use loof_gpui_kit::tokens::Tokens;
use loof_settings_model::SettingsModel;
use loof_settings_model::effect_tokens::{ParamSource, TokenChoice, is_theme_bound};
use loof_settings_model::effects::{
    Assignment, EffectInfo, ParamKind, ParamSpec, css_var_token, theme_token_of,
};
use loof_settings_model::engine::CARDS_MAX_OPTIONS;
use loof_settings_model::objects::loosely_equal;
use loof_settings_model::theme_editor::hierarchy::{label_of, parent_id_of};
use serde_json::Value;

use super::app_response::Previews;
use super::{demo, element_id};
use crate::app::Shell;
use crate::kinds::{KindWidget, widget_of_kind};

/// The gray the picker shows when the value follows the Theme with no readable fallback.
const NEUTRAL: u32 = 0x808080;

/// Two optional values equal for a row (`72` and `72.0` are the same value).
fn same_value(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => loosely_equal(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// Writes a setting into the Effects draft (preview and badge follow).
fn write(
    entity: &Entity<Shell>,
    effect: &str,
    surface: Option<&str>,
    name: &str,
    value: Value,
    cx: &mut App,
) {
    let (effect, surface, name) = (
        effect.to_owned(),
        surface.map(str::to_owned),
        name.to_owned(),
    );
    entity.update(cx, |shell, cx| {
        shell.edit_effects(cx, |draft| {
            draft.set_parameter(&effect, surface.as_deref(), &name, value);
        });
    });
}

/// The control of a setting at a level: `compact` for a row of Carve's column. With whether it needs
/// the width of the row, and whether it sits at the right of its label.
#[allow(clippy::too_many_arguments)]
fn param_control(
    effect: &EffectInfo,
    assignment: &Assignment,
    spec: &ParamSpec,
    surface: Option<&str>,
    model: &SettingsModel,
    entity: &Entity<Shell>,
    t: &Tokens,
    compact: bool,
) -> (AnyElement, bool, bool) {
    let value = assignment.value_of(surface, spec);
    let issue = model.effects().parameter_issue(&spec.name, &value, spec);
    let explicit = assignment.has_value(surface, &spec.name);
    let choices = model.effect_token_choices(spec);
    let linked = theme_token_of(&value).filter(|_| is_theme_bound(&value, &choices));
    let widget = widget_of_kind(spec.kind.registry_kind());
    let id = ParamId {
        effect: &effect.id,
        name: &spec.name,
        surface,
        compact,
    };
    let color = spec.kind == ParamKind::Color;
    // A `choice` whose every value has a preview is a grid of cards, across the row: the animations
    // of the six situations of Dock app response, each played on a small Dock icon, and the entrance, the
    // exit and the curves of Popup motion, played on a small Presentation.
    let visual = (spec.kind == ParamKind::Choice && linked.is_none())
        .then(|| Visual::of(effect, assignment, spec, surface, model, t))
        .flatten();
    // The grid that sits at the right of its row keeps its own width, like a switch.
    let at_end = visual.as_ref().is_some_and(Visual::at_end);
    let wide = visual.is_some() && !at_end;
    let control = match (&linked, widget) {
        // A color chooses its token in the picker itself: no choice of source.
        (_, Some(KindWidget::ColorPicker)) => color_control(
            &id,
            &value,
            linked.as_deref(),
            &choices,
            model,
            issue.is_some(),
            entity,
            t,
        ),
        (Some(token), _) => token_control(&id, token, &choices, issue.is_some(), entity, t),
        (None, Some(KindWidget::Switch)) => {
            switch_control(effect, spec, surface, &value, compact, entity)
        }
        (None, Some(KindWidget::Choice)) => {
            // The value the row takes without its own: the common value for a surface, the manifest
            // default at the common level.
            let inherited = match surface {
                Some(_) => assignment.value_of(None, spec),
                None => spec.default.clone(),
            };
            choice_control(
                &id,
                spec,
                &value,
                &inherited,
                parent_mark(model, surface),
                explicit,
                issue.is_some(),
                visual,
                entity,
            )
        }
        (None, Some(KindWidget::Slider)) => number_control(
            effect,
            spec,
            surface,
            &value,
            issue.is_some(),
            compact,
            entity,
        ),
        (None, Some(other)) => read_only(&value, other.name(), t),
        (None, None) => read_only(&value, "no widget for this kind", t),
    };
    // The source choice exists only if the active Theme offers a token for this setting (or if the
    // value already references one, so that it can be corrected); a color does it in its
    // picker.
    let control = if !color && (!choices.is_empty() || linked.is_some()) {
        div()
            .flex()
            .flex_col()
            .items_end()
            .gap(px(6.))
            .child(source_switch(&id, linked.is_some(), entity))
            .child(control)
            .into_any_element()
    } else {
        control
    };
    (control, wide, at_end)
}

/// What a row of Carve needs of a setting (`carve::options::effect`).
pub(crate) struct ParamLine {
    pub control: AnyElement,
    /// The control goes under the label, across the row.
    pub wide: bool,
    /// The control keeps its own width: a switch.
    pub keeps_width: bool,
    /// The control is a slider: its column grows with the page.
    pub slider: bool,
    pub explicit: bool,
    pub unsaved: bool,
    pub issue: Option<String>,
}

/// A setting for Carve's column: the same control as the page's, and what its row says.
pub(crate) fn param_line(
    effect: &EffectInfo,
    assignment: &Assignment,
    spec: &ParamSpec,
    surface: Option<&str>,
    model: &SettingsModel,
    entity: &Entity<Shell>,
    t: &Tokens,
) -> ParamLine {
    let value = assignment.value_of(surface, spec);
    let issue = model.effects().parameter_issue(&spec.name, &value, spec);
    let explicit = assignment.has_value(surface, &spec.name);
    let (control, wide, at_end) =
        param_control(effect, assignment, spec, surface, model, entity, t, true);
    let saved = model.effect_saved_parameter(&effect.id, surface, &spec.name);
    let unsaved = !same_value(assignment.written(surface, &spec.name), saved.as_ref());
    let keeps_width =
        at_end || widget_of_kind(spec.kind.registry_kind()) == Some(KindWidget::Switch);
    // A choice between a token and a value stacks two controls: the row's column is too narrow.
    let stacked = spec.kind != ParamKind::Color && !model.effect_token_choices(spec).is_empty();
    let slider = widget_of_kind(spec.kind.registry_kind()) == Some(KindWidget::Slider)
        && spec.has_bounded_range()
        && spec.min.is_some()
        && spec.max.is_some();
    ParamLine {
        control,
        wide: wide || stacked,
        keeps_width,
        slider,
        explicit,
        unsaved,
        issue,
    }
}

fn switch_control(
    effect: &EffectInfo,
    spec: &ParamSpec,
    surface: Option<&str>,
    value: &Value,
    compact: bool,
    entity: &Entity<Shell>,
) -> AnyElement {
    let on = value.as_bool().unwrap_or(false);
    let (entity, effect_id, surface, name) = (
        entity.clone(),
        effect.id.clone(),
        surface.map(str::to_owned),
        spec.name.clone(),
    );
    let switch = Switch::new(
        element_id(&[
            "param",
            &effect.id,
            &spec.name,
            surface.as_deref().unwrap_or("common"),
        ]),
        on,
    );
    let switch = if compact { switch.compact() } else { switch };
    switch
        .on_toggle(move |next, _, cx| {
            write(
                &entity,
                &effect_id,
                surface.as_deref(),
                &name,
                Value::Bool(next),
                cx,
            );
        })
        .into_any_element()
}

/// The `palette.*` colors of the active Theme (values resolved in its composed values), in order
/// and by sections, as the Theme editor offers them to its pickers. A color that is a token the
/// setting can follow (`tokens`, `SettingsModel::effect_token_choices`) carries its reference:
/// choosing it links the setting to the token. The other compatible tokens (outside `palette.*`)
/// follow, filed under their node; a swatch without a reference writes its color.
pub fn effect_palette(model: &SettingsModel, tokens: &[TokenChoice]) -> Vec<PaletteColor> {
    let registry = model.registry();
    let values = model.active_theme_values();
    let token_of = |id: &str| tokens.iter().find(|choice| choice.token.id == id);
    let mut entries: Vec<(String, PaletteColor)> = registry
        .params()
        .iter()
        .filter(|param| {
            param.document == "theme" && param.kind == "color" && param.id.starts_with("palette.")
        })
        .filter_map(|param| {
            let resolved =
                loof_settings_model::engine::resolve(registry, &values, &param.id).ok()?;
            let color = parse_color(&resolved.value).ok()?.color;
            let entry = crate::palette::palette_color(registry, param, color);
            Some((
                param.id.clone(),
                match token_of(&param.id) {
                    Some(choice) => entry.referencing(choice.token.name.clone()),
                    None => entry,
                },
            ))
        })
        .collect();
    crate::palette::order(&mut entries);
    for choice in tokens {
        if entries.iter().any(|(id, _)| *id == choice.token.id) {
            continue;
        }
        let Some(color) = color_of(&choice.value) else {
            continue;
        };
        let mut entry = PaletteColor::new(choice.token.label.clone(), color)
            .referencing(choice.token.name.clone());
        if let Some(parent) = parent_id_of(registry, &choice.token.id) {
            entry = entry.section(label_of(registry, &parent));
        }
        entries.push((choice.token.id.clone(), entry));
    }
    entries.into_iter().map(|(_, entry)| entry).collect()
}

/// The place of a token in the Theme, as the "↖ source" chip of the Theme editor names it:
/// the label of its node, then its own ("Primary · Attention").
fn token_path(model: &SettingsModel, choice: &TokenChoice) -> String {
    let registry = model.registry();
    match parent_id_of(registry, &choice.token.id) {
        Some(parent) => format!("{} · {}", label_of(registry, &parent), choice.token.label),
        None => choice.token.label.clone(),
    }
}

/// The color picker of the Theme editor (`theme/controls.rs`, `color_widget`): `parse`, the
/// Theme palette, `on_change_text` for a free color, `on_reference` for a token.
#[allow(clippy::too_many_arguments)]
fn color_control(
    id: &ParamId,
    value: &Value,
    linked: Option<&str>,
    choices: &[TokenChoice],
    model: &SettingsModel,
    invalid: bool,
    entity: &Entity<Shell>,
    t: &Tokens,
) -> AnyElement {
    let text = value.as_str().unwrap_or_default();
    let bound = linked.and_then(|token| choices.iter().find(|choice| choice.token.name == token));
    // Any literal notation (the core accepts any safe CSS): hexadecimal with or without alpha,
    // `rgb()`, `rgba()`, `oklch()`, written as the user chooses it.
    let literal = parse_color(text).ok();
    // A `var(--variable, fallback)` default that is not a compatible token: the fallback is shown.
    let fallback = css_var_token(text)
        .and_then(|(_, fallback)| fallback)
        .filter(|fallback| parse_color(fallback).is_ok());
    let source = match bound {
        // A followed token: its value in the active Theme.
        Some(choice) if parse_color(&choice.value).is_ok() => choice.value.clone(),
        _ if literal.is_some() => text.to_owned(),
        _ => fallback.unwrap_or_else(|| format!("#{NEUTRAL:06x}")),
    };
    let mut palette = effect_palette(model, choices);
    // The followed token always has its swatch, even with no readable color: the trigger takes its
    // name.
    if let Some(choice) = bound
        && !palette.iter().any(|entry| {
            entry
                .reference
                .as_ref()
                .is_some_and(|reference| AsRef::<str>::as_ref(reference) == choice.token.name)
        })
    {
        palette.push(
            PaletteColor::new(choice.token.label.clone(), gpui::rgb(NEUTRAL))
                .referencing(choice.token.name.clone()),
        );
    }
    let element = id.element("color");
    let open = demo::picker_open(id.effect, id.name, id.surface);
    let (text_entity, text_effect, text_surface, text_name) = (
        entity.clone(),
        id.effect.to_owned(),
        id.surface.map(str::to_owned),
        id.name.to_owned(),
    );
    let (token_entity, token_effect, token_surface, token_name) = (
        entity.clone(),
        id.effect.to_owned(),
        id.surface.map(str::to_owned),
        id.name.to_owned(),
    );
    let picker = ColorPicker::parse(element.clone(), &source)
        .unwrap_or_else(|_| ColorPicker::new(element, Rgba::default()))
        .initially_open(open)
        .palette(palette)
        .reference(linked.map(|token| SharedString::from(token.to_owned())))
        .error(invalid)
        .on_change_text(move |text, _, cx| {
            write(
                &text_entity,
                &text_effect,
                text_surface.as_deref(),
                &text_name,
                Value::String(text.to_owned()),
                cx,
            );
        })
        .on_reference(move |token, _, _, cx| {
            let (effect, surface, name, token) = (
                token_effect.clone(),
                token_surface.clone(),
                token_name.clone(),
                token.to_string(),
            );
            token_entity.update(cx, |shell, cx| {
                shell.edit_effects_model(cx, |model| {
                    model.pick_effect_param_token(&effect, surface.as_deref(), &name, &token);
                });
            });
        });
    // Under the picker: the place of the followed token in the Theme, an incompatible token as an
    // error, or the raw text of a value the picker does not read (`var()` to something other than a
    // token).
    let (caption, caption_color) = match (linked, bound) {
        (Some(_), Some(choice)) => (
            Some(format!("↖ {}", token_path(model, choice))),
            t.colors.text_muted,
        ),
        (Some(token), None) => (
            Some(format!("{token}: not a token this parameter can follow")),
            t.colors.danger,
        ),
        (None, _) => (
            (literal.is_none() && !text.is_empty()).then(|| text.to_owned()),
            t.colors.text_faint,
        ),
    };
    // In a row of Carve the picker fills the column of the row.
    let picker = if id.compact {
        picker.width(crate::carve::look::row_view::layout::CONTROL)
    } else {
        picker
    };
    // In a row of Carve a line does not repeat the Theme: its place goes in the tooltip.
    if id.compact
        && let Some(choice) = bound
    {
        return div()
            .id(id.element("color-place"))
            .tooltip(loof_gpui_kit::tooltip::tooltip_text(SharedString::from(
                token_path(model, choice),
            )))
            .child(picker)
            .into_any_element();
    }
    div()
        .flex()
        .flex_col()
        .items_end()
        .gap(px(3.))
        .child(picker)
        .children(caption.map(|caption| {
            // A place in the Theme reads like the "↖ source" chip of the Theme editor; a raw value
            // stays monospace.
            // In a column, a cap is no width: `ellipsis` would not know where to cut.
            let caption_div = div().max_w(px(220.)).truncate();
            let caption_div = if bound.is_some() {
                caption_div
            } else {
                caption_div.font_family(t.typography.mono.clone())
            };
            caption_div
                .text_size(px(t.typography.caption))
                .text_color(caption_color)
                .child(SharedString::from(caption))
        }))
        .into_any_element()
}

/// The line under the header of a grid of animated cards when Windows animations are off.
pub(crate) const REDUCED_MOTION: &str =
    "Windows animations are off: each card shows the end state.";

/// A closed choice (`kind = "choice"`): a grid of cards with a preview when every value has one
/// (`visual`), otherwise cards up to [`CARDS_MAX_OPTIONS`] values, a list beyond, like the
/// Objects choices. As long as the row inherits, the inherited option carries "(default)" (on an
/// illustrated card, `mark`: the level it comes from); choosing it removes the value written at this
/// level instead of copying it.
#[allow(clippy::too_many_arguments)]
fn choice_control(
    id: &ParamId,
    spec: &ParamSpec,
    value: &Value,
    inherited: &Value,
    mark: &'static str,
    explicit: bool,
    invalid: bool,
    visual: Option<Visual>,
    entity: &Entity<Shell>,
) -> AnyElement {
    let current = value.as_str().unwrap_or_default().to_owned();
    let inherited = inherited.as_str().unwrap_or_default().to_owned();
    // The card of the value the row returns to carries the mark.
    let marked = inherited.clone();
    let choices: Vec<Choice> = spec
        .choices
        .iter()
        .map(|choice| {
            let label = if !explicit && choice.value == inherited {
                format!("{} (default)", choice.label)
            } else {
                choice.label.clone()
            };
            let mut item = Choice::new(choice.value.clone(), label);
            if let Some(description) = &choice.description {
                item = item.description(description.clone());
            }
            item
        })
        .collect();
    let (entity, effect, surface, name) = (
        entity.clone(),
        id.effect.to_owned(),
        id.surface.map(str::to_owned),
        id.name.to_owned(),
    );
    let on_select = move |picked: &SharedString, _: &mut gpui::Window, cx: &mut App| {
        let (effect, surface, name, picked) = (
            effect.clone(),
            surface.clone(),
            name.clone(),
            picked.to_string(),
        );
        let inherited = Value::String(inherited.clone());
        entity.update(cx, |shell, cx| {
            shell.edit_effects(cx, |draft| {
                // Choosing the inherited value writes nothing for the choice itself; the settings
                // that go with a choice (the physics of a preset) take its values either way.
                draft.pick_choice(
                    &effect,
                    surface.as_deref(),
                    &name,
                    Value::String(picked),
                    &inherited,
                );
            });
        });
    };
    match visual {
        Some(visual) => {
            let mut cards = visual
                .cards(
                    id.element("cards"),
                    spec,
                    &current,
                    &marked,
                    mark,
                    crate::motion::reduced_motion(),
                )
                .error(invalid)
                .on_select(on_select);
            if let Some((card, elapsed, hover)) =
                demo::frozen(id.effect, id.name, spec).filter(|_| id.surface.is_none())
            {
                cards = cards.frozen(card, elapsed);
                if hover {
                    cards = cards.preview(loof_gpui_kit::interaction::ControlState::Hover, card);
                }
            }
            cards.into_any_element()
        }
        None if id.compact && spec.choices.len() <= CARDS_MAX_OPTIONS => {
            Segmented::new(id.element("choice"))
                .fill()
                .choices(choices)
                .selected(current)
                .on_select(on_select)
                .into_any_element()
        }
        None if id.compact => Select::new(id.element("choice"))
            .choices(choices)
            .selected(current.clone())
            .placeholder(format!("{current} (not a choice)"))
            .fill()
            .error(invalid)
            .on_select(on_select)
            .into_any_element(),
        None if spec.choices.len() <= CARDS_MAX_OPTIONS => ChoiceCards::new(id.element("choice"))
            .choices(choices)
            .selected(current)
            .error(invalid)
            .on_select(on_select)
            .into_any_element(),
        None => Select::new(id.element("choice"))
            .choices(choices)
            .selected(current.clone())
            .placeholder(format!("{current} (not a choice)"))
            .width(240.)
            .error(invalid)
            .on_select(on_select)
            .into_any_element(),
    }
}

/// The previews of a choice whose every value has one: what each Effect that has such cards draws.
enum Visual {
    /// One of the situations of Dock app response, played on a Dock icon.
    AppResponse(Previews),
    /// The character of the Liquid Effect, played on a row of Dock icons, then on a Presentation
    /// that opens and closes.
    Liquid(super::liquid::Previews),
}

impl Visual {
    fn of(
        effect: &EffectInfo,
        assignment: &Assignment,
        spec: &ParamSpec,
        surface: Option<&str>,
        model: &SettingsModel,
        t: &Tokens,
    ) -> Option<Self> {
        Previews::of(effect, assignment, spec, surface, model, t)
            .map(Self::AppResponse)
            .or_else(|| {
                super::liquid::Previews::of(effect, assignment, spec, surface).map(Self::Liquid)
            })
    }

    fn cards(
        &self,
        id: gpui::ElementId,
        spec: &ParamSpec,
        selected: &str,
        marked: &str,
        mark: &'static str,
        reduced: bool,
    ) -> loof_gpui_kit::preview_cards::PreviewCards {
        match self {
            Self::AppResponse(previews) => {
                previews.cards(id, spec, selected, marked, mark, reduced)
            }
            Self::Liquid(previews) => previews.cards(id, spec, selected, marked, mark, reduced),
        }
    }

    /// The grid sits at the right of the row, on the label's line, as the control of any row (the
    /// cards of the situations of an Effect fill the row, under its line, instead).
    fn at_end(&self) -> bool {
        matches!(self, Self::Liquid(_))
    }
}

/// The level the value of a row comes from while it inherits, as the badge of its card says it:
/// `Default` at the level of the Effect, the objects of its
/// kind (`All docks`) for an instance.
fn parent_mark(model: &SettingsModel, surface: Option<&str>) -> &'static str {
    let Some(surface) = surface else {
        return "Default";
    };
    let kind = model.effects().draft().surfaces.iter().find_map(|known| {
        (known.get("id").and_then(Value::as_str) == Some(surface))
            .then(|| known.get("kind").and_then(Value::as_str))
            .flatten()
    });
    match kind {
        Some("dock") => "All docks",
        Some("bar") => "All bars",
        _ => "All objects",
    }
}

// What identifies the control of a setting at a level (element ids, editing gestures).
struct ParamId<'a> {
    effect: &'a str,
    name: &'a str,
    /// `None`: the common value.
    surface: Option<&'a str>,
    /// In a row of Carve's column.
    compact: bool,
}

impl ParamId<'_> {
    fn element(&self, part: &str) -> gpui::ElementId {
        element_id(&[
            part,
            self.effect,
            self.name,
            self.surface.unwrap_or("common"),
        ])
    }
}

/// "Custom value" / "Theme token": where the setting takes its value from.
fn source_switch(id: &ParamId, linked: bool, entity: &Entity<Shell>) -> AnyElement {
    let (entity, effect, surface, name) = (
        entity.clone(),
        id.effect.to_owned(),
        id.surface.map(str::to_owned),
        id.name.to_owned(),
    );
    Segmented::new(id.element("source"))
        .choice(Choice::new("custom", "Custom value"))
        .choice(Choice::new("token", "Theme token"))
        .selected(if linked { "token" } else { "custom" })
        .on_select(move |picked, _, cx| {
            let source = if picked.as_ref() == "token" {
                ParamSource::ThemeToken
            } else {
                ParamSource::Custom
            };
            let (effect, surface, name) = (effect.clone(), surface.clone(), name.clone());
            entity.update(cx, |shell, cx| {
                shell.edit_effects_model(cx, |model| {
                    model.set_effect_param_source(&effect, surface.as_deref(), &name, source);
                });
            });
        })
        .into_any_element()
}

/// The "Theme token" mode: the list of compatible tokens of the active Theme, and the value the
/// chosen token has in that Theme. The value is not editable here: it follows the Theme.
fn token_control(
    id: &ParamId,
    token: &str,
    choices: &[TokenChoice],
    invalid: bool,
    entity: &Entity<Shell>,
    t: &Tokens,
) -> AnyElement {
    let current = choices.iter().find(|choice| choice.token.name == token);
    let (select_entity, effect, surface, name) = (
        entity.clone(),
        id.effect.to_owned(),
        id.surface.map(str::to_owned),
        id.name.to_owned(),
    );
    let mut select = Select::new(id.element("token"))
        .width(240.)
        .placeholder(format!("{token} (not compatible)"))
        .choices(choices.iter().map(|choice| {
            Choice::new(choice.token.name.clone(), choice.token.label.clone())
                .description(format!("{} · {}", choice.token.name, choice.value))
        }))
        .error(invalid)
        .on_select(move |picked, _, cx| {
            let (effect, surface, name, picked) = (
                effect.clone(),
                surface.clone(),
                name.clone(),
                picked.to_string(),
            );
            select_entity.update(cx, |shell, cx| {
                shell.edit_effects_model(cx, |model| {
                    model.bind_effect_param_token(&effect, surface.as_deref(), &name, &picked);
                });
            });
        });
    if current.is_some() {
        select = select.selected(token.to_owned());
    }
    let swatch = current
        .and_then(|choice| color_of(&choice.value))
        .map(|color| {
            swatch(color, 14., 4.)
                .border_1()
                .border_color(t.colors.border)
        });
    let caption = match current {
        Some(choice) => format!("Follows the Theme · {}", choice.value),
        None => "Not a token this parameter can follow".to_owned(),
    };
    div()
        .flex()
        .flex_col()
        .items_end()
        .gap(px(3.))
        .child(select)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .children(swatch)
                .child(
                    div()
                        .flex_none()
                        .max_w(px(220.))
                        .ellipsis()
                        .font_family(t.typography.mono.clone())
                        .text_size(px(t.typography.caption))
                        .text_color(if current.is_some() {
                            t.colors.text_faint
                        } else {
                            t.colors.danger
                        })
                        .child(SharedString::from(caption)),
                ),
        )
        .into_any_element()
}

fn number_control(
    effect: &EffectInfo,
    spec: &ParamSpec,
    surface: Option<&str>,
    value: &Value,
    invalid: bool,
    compact: bool,
    entity: &Entity<Shell>,
) -> AnyElement {
    let (entity, effect_id, surface_owned, name, owned_spec) = (
        entity.clone(),
        effect.id.clone(),
        surface.map(str::to_owned),
        spec.name.clone(),
        spec.clone(),
    );
    let id = element_id(&[
        "number",
        &effect.id,
        &spec.name,
        surface.unwrap_or("common"),
    ]);
    let number = spec
        .numeric_value(value)
        .unwrap_or_else(|| spec.min.unwrap_or(0.));
    let on_change = move |next: f64, _: &mut gpui::Window, cx: &mut App| {
        let written = owned_spec.write_number(next);
        write(
            &entity,
            &effect_id,
            surface_owned.as_deref(),
            &name,
            written,
            cx,
        );
    };
    let unit = spec.unit();
    let decimals = spec.decimals();
    let step = spec.step.unwrap_or(1.);
    if let (true, Some(min), Some(max)) = (spec.has_bounded_range(), spec.min, spec.max) {
        let slider = Slider::new(id, number)
            .range(min, max)
            .step(step)
            .decimals(decimals)
            .error(invalid)
            .on_change(on_change);
        let slider = if compact {
            slider
                .min_track(loof_gpui_kit::slider::ROW_TRACK_MIN)
                .plain_field()
                .field_width(loof_gpui_kit::slider::ROW_FIELD_WIDTH)
        } else {
            slider
        };
        return if unit.is_empty() {
            slider
        } else {
            slider.unit(unit)
        }
        .into_any_element();
    }
    let field = NumberField::new(id, number)
        .spec(
            NumberSpec::new(spec.min.unwrap_or(-1e9), spec.max.unwrap_or(1e9))
                .step(step)
                .decimals(decimals),
        )
        .width(120.)
        .stepper()
        .error(invalid)
        .on_change(on_change);
    if unit.is_empty() {
        field
    } else {
        field.unit(unit)
    }
    .into_any_element()
}

/// The read-only value with the reason why it is not editable here.
fn read_only(value: &Value, reason: &str, t: &Tokens) -> AnyElement {
    let shown = match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .font_family(t.typography.mono.clone())
                .text_size(px(t.typography.small))
                .text_color(t.colors.text)
                .child(SharedString::from(shown)),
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
    use super::*;
    use crate::kinds::{KindWidget, widget_of_kind};

    fn text(value: &Option<SharedString>) -> Option<&str> {
        value.as_ref().map(AsRef::as_ref)
    }

    fn demo_model() -> SettingsModel {
        let mut model = SettingsModel::new();
        let demo = crate::offline::demo_snapshot();
        model
            .adopt_snapshot(&loof_settings_model::Snapshot {
                revision: demo.revision,
                config: demo.config,
                registry: demo.registry,
                appearance: demo.appearance,
                effects: demo.effects,
            })
            .expect("the demo snapshot is valid");
        model
    }

    // Each Effect setting `kind` goes through the `kind` → widget table.
    #[test]
    fn every_manifest_kind_has_a_real_widget_in_the_kind_table() {
        let expected = [
            (ParamKind::Boolean, KindWidget::Switch),
            (ParamKind::Color, KindWidget::ColorPicker),
            (ParamKind::Number, KindWidget::Slider),
            (ParamKind::Length, KindWidget::Slider),
            (ParamKind::Radius, KindWidget::Slider),
            (ParamKind::Blur, KindWidget::Slider),
            (ParamKind::BorderWidth, KindWidget::Slider),
            (ParamKind::MaterialOpacity, KindWidget::Slider),
            (ParamKind::BorderOpacity, KindWidget::Slider),
            (ParamKind::ShadowOpacity, KindWidget::Slider),
            (ParamKind::Choice, KindWidget::Choice),
        ];
        for (kind, widget) in expected {
            assert_eq!(
                widget_of_kind(kind.registry_kind()),
                Some(widget),
                "{kind:?}"
            );
        }
    }

    // The palette that the picker of an Effect setting offers is that of the Theme editor: the
    // `palette.*` colors of the registry, resolved in the active Theme. With no
    // token to follow, no swatch carries a reference.
    #[test]
    fn the_effect_color_picker_offers_the_theme_palette() {
        let model = demo_model();
        let palette = effect_palette(&model, &[]);
        let expected = model
            .registry()
            .params()
            .iter()
            .filter(|param| {
                param.document == "theme"
                    && param.kind == "color"
                    && param.id.starts_with("palette.")
            })
            .count();
        assert!(expected >= 20, "the registry has a palette: {expected}");
        // Derived colors (`color-mix()`) are not literals: neither here nor in the editor.
        assert!(
            (30..=expected).contains(&palette.len()),
            "the literal palette colors are offered: {} of {expected}",
            palette.len()
        );
        assert!(palette.iter().all(|entry| entry.reference.is_none()));
        assert!(palette.iter().any(|entry| entry.label == "Attention"));
    }

    // For an Effect color, the swatches of the tokens it can follow carry their reference
    // (choosing "Attention" writes `{ "theme": "--primary-200" }`); aliases that are not
    // tokens (Accent…) stay colors; tokens outside `palette.*` follow, under their node.
    #[test]
    fn the_theme_tokens_of_a_color_are_references_in_its_palette() {
        let model = demo_model();
        let catalog = model.effects_catalog();
        let spec = catalog
            .effect("gloof-dock-app-response")
            .and_then(|effect| effect.param("color"))
            .expect("the demo Dock app response has a color");
        let tokens = model.effect_token_choices(spec);
        assert!(!tokens.is_empty());
        let palette = effect_palette(&model, &tokens);
        let attention = palette
            .iter()
            .find(|entry| entry.label == "Attention")
            .unwrap();
        assert_eq!(text(&attention.reference), Some("--primary-200"));
        assert_eq!(text(&attention.section), Some("Primary"));
        assert!(
            palette
                .iter()
                .filter(|entry| entry.reference.is_none())
                .count()
                > 0,
            "aliases stay plain colors"
        );
        for choice in &tokens {
            assert!(
                palette
                    .iter()
                    .any(|entry| text(&entry.reference) == Some(choice.token.name.as_str()))
                    || color_of(&choice.value).is_none(),
                "{} is offered",
                choice.token.name
            );
        }
        let choice = tokens
            .iter()
            .find(|choice| choice.token.name == "--primary-200")
            .unwrap();
        assert_eq!(token_path(&model, choice), "Primary · Attention");
    }
}
