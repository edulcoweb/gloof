//! The Effects: the typed catalog of installed Effects, their assignments
//! (scope, parameters, per-surface overrides), local validation and zone conflicts,
//! without GPUI.
//!
//! [`EffectsDraft`] keeps its items as open JSON: their shape belongs to the core
//! (`EffectSnapshotEntry`, `EffectAssignment`). This module gives a typed reading of them
//! ([`Catalog`], [`EffectInfo`], [`Assignment`]) and the page's editing gestures (enable, change
//! the scope, write a parameter, override a surface), which rewrite the assignment in the draft. A
//! gesture that brings an assignment back to its baseline restores it identically: the draft
//! becomes clean again, as after a Discard.
//!
//! Mapping to `settings.js` (Effects editor of the old Settings):
//!
//! | here                                  | JS                                   |
//! | ------------------------------------- | ------------------------------------ |
//! | [`Catalog::effect_surfaces`]          | `effectSurfaces`                     |
//! | [`conflicts`]                         | `effectConflicts`                    |
//! | [`parameter_issue`], [`parameter_issues`] | `effectParameterIssue(s)`        |
//! | [`ParamSpec::numeric_value`], [`ParamSpec::write_number`] | `effectNumericValue`, `normalizeEffectNumber` |
//! | [`EffectsDraft::set_effect_enabled`]… | `effectAssignment(create)`, `bindEffectsPage` handlers |
//! | [`rename_surface_references`]         | (absent from the JS: renaming migrated nothing) |
//!
//! Deliberate differences:
//!
//! - parameters come from the Effect manifest (what the core validates); the label and
//!   description come from the `effects.<id>.*` registry fragment when it exists (the five
//!   shipped Effects), otherwise from the parameter name;
//! - a reference to the Theme (`{ "theme": "--token" }`, or `var(--token, fallback)` for a color)
//!   is validated locally against the reference tokens of the received registry (`reference` and
//!   `effect_kind` of its parameters, see [`crate::effect_tokens`]), as the core will validate it;
//! - an inactive, empty assignment absent from the baseline is removed from the draft instead of
//!   staying `enabled = false` there: enabling then disabling an Effect leaves no change.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use loof_style::popup_motion::PresentationKind;
use serde_json::{Map, Number, Value};

use crate::drafts::{EffectsContent, EffectsDraft};
use crate::effect_tokens::ThemeToken;
use crate::registry::Registry;

// ---------------------------------------------------------------------------------------------
// Targets, surfaces
// ---------------------------------------------------------------------------------------------

/// What an Effect can target (`EffectTarget` of the core).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Target {
    Bar,
    Dock,
    NotificationPanel,
    /// The popup surfaces Flyout, Panel and Overlay, which the scope `presentations`
    /// chooses among.
    Surfaces,
}

impl Target {
    pub fn from_wire(name: &str) -> Option<Self> {
        match name {
            "bar" => Some(Self::Bar),
            "dock" => Some(Self::Dock),
            "notification_panel" => Some(Self::NotificationPanel),
            "surfaces" => Some(Self::Surfaces),
            _ => None,
        }
    }

    pub fn wire(self) -> &'static str {
        match self {
            Self::Bar => "bar",
            Self::Dock => "dock",
            Self::NotificationPanel => "notification_panel",
            Self::Surfaces => "surfaces",
        }
    }

    fn is_desktop_bar_or_dock(self) -> bool {
        matches!(self, Self::Bar | Self::Dock)
    }
}

/// A targetable runtime surface: a Bar or Dock instance (`surfaces` of the snapshot).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SurfaceInfo {
    pub id: String,
    pub kind: Target,
}

/// A surface that receives an Effect. `virtual_surface`: the notifications panel, which is not
/// a configuration instance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SurfaceRef {
    pub id: String,
    pub kind: Target,
    pub virtual_surface: bool,
}

// ---------------------------------------------------------------------------------------------
// Parameters
// ---------------------------------------------------------------------------------------------

/// The `kind` of a manifest parameter (`ParameterKind` of the core).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParamKind {
    Boolean,
    Number,
    Color,
    Length,
    Radius,
    Blur,
    BorderWidth,
    MaterialOpacity,
    BorderOpacity,
    ShadowOpacity,
    /// A closed choice among the manifest keywords ([`ParamSpec::choices`]).
    Choice,
}

impl ParamKind {
    pub fn from_wire(name: &str) -> Option<Self> {
        Some(match name {
            "boolean" => Self::Boolean,
            "number" => Self::Number,
            "color" => Self::Color,
            "length" => Self::Length,
            "radius" => Self::Radius,
            "blur" => Self::Blur,
            "border_width" => Self::BorderWidth,
            "material_opacity" => Self::MaterialOpacity,
            "border_opacity" => Self::BorderOpacity,
            "shadow_opacity" => Self::ShadowOpacity,
            "choice" => Self::Choice,
            _ => return None,
        })
    }

    /// The name of this `kind` on the wire, inverse of [`ParamKind::from_wire`].
    pub fn wire(self) -> &'static str {
        match self {
            Self::Boolean => "boolean",
            Self::Number => "number",
            Self::Color => "color",
            Self::Length => "length",
            Self::Radius => "radius",
            Self::Blur => "blur",
            Self::BorderWidth => "border_width",
            Self::MaterialOpacity => "material_opacity",
            Self::BorderOpacity => "border_opacity",
            Self::ShadowOpacity => "shadow_opacity",
            Self::Choice => "choice",
        }
    }

    /// The core accepts a Theme reference for this `kind` (`supports_theme` in `effects.rs`):
    /// colors and quantities that have a Theme foundation (radius, blur, border, opacities). A free
    /// `number` or `length` has none.
    pub fn supports_theme(self) -> bool {
        matches!(
            self,
            Self::Color
                | Self::Radius
                | Self::Blur
                | Self::BorderWidth
                | Self::MaterialOpacity
                | Self::BorderOpacity
                | Self::ShadowOpacity
        )
    }

    /// Plain number (`effectKindIsNumber`).
    pub fn is_number(self) -> bool {
        matches!(
            self,
            Self::Number | Self::MaterialOpacity | Self::BorderOpacity | Self::ShadowOpacity
        )
    }

    /// Length in `px` (`effectKindIsLength`).
    pub fn is_length(self) -> bool {
        matches!(
            self,
            Self::Length | Self::Radius | Self::Blur | Self::BorderWidth
        )
    }

    /// The registry `kind` whose widget edits this parameter: the page goes through
    /// the `kind` → application widget table, not through code specific to the Effect.
    pub fn registry_kind(self) -> &'static str {
        match self {
            Self::Boolean => "bool",
            Self::Color => "color",
            Self::Choice => "enum",
            Self::Length | Self::Radius | Self::Blur | Self::BorderWidth => "length",
            Self::Number | Self::MaterialOpacity | Self::BorderOpacity | Self::ShadowOpacity => {
                "number"
            }
        }
    }
}

/// A value of a `choice` parameter: the written keyword, its label, its description.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParamChoice {
    /// The manifest keyword (`poof`), written as is in the assignment.
    pub value: String,
    /// The registry label (`value_labels`), otherwise the manifest one (`labels`), otherwise the
    /// keyword capitalized.
    pub label: String,
    /// The registry description (`value_descriptions`), when the fragment gives one.
    pub description: Option<String>,
}

/// A parameter declared by an Effect.
#[derive(Clone, Debug, PartialEq)]
pub struct ParamSpec {
    /// The name in the manifest and in `parameters` of the assignment (`pickup_scale`).
    pub name: String,
    pub kind: ParamKind,
    pub default: Value,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub step: Option<f64>,
    /// The label of the registry fragment `effects.<id>.<name>`, otherwise the readable name.
    pub label: String,
    pub description: Option<String>,
    /// The parameter identifier in the registry, when the fragment exists.
    pub registry_id: Option<String>,
    /// The parameter is a percentage: the registry fragment declares its unit `%` (the three
    /// settings of Windy).
    pub percent: bool,
    /// `choice` only: the allowed values, in manifest order. Empty for the other
    /// `kind`s.
    pub choices: Vec<ParamChoice>,
}

/// A parameter name in words: `lift_duration_ms` → `lift duration ms` (`effectParameterLabel`).
pub fn humanize(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut separator = false;
    for character in name.chars() {
        if matches!(character, '.' | '_' | '-') {
            separator = true;
        } else {
            if separator {
                out.push(' ');
                separator = false;
            }
            out.push(character);
        }
    }
    if separator {
        out.push(' ');
    }
    out
}

/// `humanize`, first letter capitalized: the label when the registry gives none.
fn title_case(name: &str) -> String {
    let words = humanize(name);
    let mut characters = words.trim().chars();
    characters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(characters).collect()
    })
}

fn number_of_json(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        _ => None,
    }
}

/// A JSON number: integer if it is one, otherwise float. A non-finite float becomes `null`.
pub fn json_number(value: f64) -> Value {
    if value.fract() == 0. && value.abs() < 1e15 {
        Value::Number(Number::from(value as i64))
    } else {
        Number::from_f64(value).map_or(Value::Null, Value::Number)
    }
}

/// `12.5px` → `12.5`; `None` if the text does not have the form `^-?(\d+(\.\d*)?|\.\d+)px$`.
pub fn parse_px(text: &str) -> Option<f64> {
    let number = text.strip_suffix("px")?;
    let digits = number.strip_prefix('-').unwrap_or(number);
    let (whole, fraction) = match digits.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (digits, None),
    };
    let all_digits = |part: &str| part.chars().all(|character| character.is_ascii_digit());
    let valid = match fraction {
        None => !whole.is_empty() && all_digits(whole),
        Some(fraction) => {
            all_digits(whole) && all_digits(fraction) && !(whole.is_empty() && fraction.is_empty())
        }
    };
    if !valid {
        return None;
    }
    number.parse::<f64>().ok().filter(|value| value.is_finite())
}

fn decimals(value: f64) -> usize {
    let text = format!("{value}");
    text.split_once('.')
        .map_or(0, |(_, fraction)| fraction.len())
}

impl ParamSpec {
    /// The choice `value` of this `choice` parameter, if it is one.
    pub fn choice(&self, value: &str) -> Option<&ParamChoice> {
        self.choices.iter().find(|choice| choice.value == value)
    }

    /// Two distinct bounds: a slider is the main control (`effectHasBoundedRange`).
    pub fn has_bounded_range(&self) -> bool {
        (self.kind.is_number() || self.kind.is_length())
            && matches!((self.min, self.max), (Some(min), Some(max)) if min < max)
    }

    /// The numeric value of an assignment value; `12px` of a length reads as `12`.
    pub fn numeric_value(&self, value: &Value) -> Option<f64> {
        match value {
            Value::Number(number) => number.as_f64(),
            Value::String(text) => {
                if self.kind.is_length()
                    && let Some(pixels) = parse_px(text)
                {
                    return Some(pixels);
                }
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    trimmed
                        .parse::<f64>()
                        .ok()
                        .filter(|value| value.is_finite())
                }
            }
            _ => None,
        }
    }

    /// `normalizeBoundedNumber`: bounded, aligned to the step, without floating-point noise.
    pub fn normalize(&self, candidate: f64) -> f64 {
        let (Some(min), Some(max)) = (self.min, self.max) else {
            return candidate;
        };
        let mut normalized = candidate.clamp(min, max);
        if let Some(step) = self.step.filter(|step| *step > 0.) {
            let maximum_steps = ((max - min) / step + 1e-10).floor();
            let steps = ((normalized - min) / step).round().clamp(0., maximum_steps);
            normalized = min + steps * step;
            let precision = decimals(min).max(decimals(max)).max(decimals(step)).min(12);
            let factor = 10f64.powi(i32::try_from(precision).unwrap_or(12));
            normalized = (normalized * factor).round() / factor;
        }
        normalized
    }

    /// The value to write in the assignment for a number: normalized, with its `px` for a
    /// length (`setEffectParameter`).
    pub fn write_number(&self, raw: f64) -> Value {
        let value = self.normalize(if raw.is_finite() {
            raw
        } else {
            self.min.unwrap_or(0.)
        });
        if self.kind.is_length() {
            Value::String(format!("{}px", crate::effects::format_number(value)))
        } else {
            json_number(value)
        }
    }

    /// The decimals to display: those of the step, the minimum and the maximum (`0.05`: two).
    pub fn decimals(&self) -> usize {
        [self.min, self.max, self.step]
            .into_iter()
            .flatten()
            .map(decimals)
            .max()
            .unwrap_or(0)
            .min(6)
    }

    /// The unit displayed next to the field: `px` for a length, `ms` for a time, which the manifests
    /// write as a number named so (`duration`, `period`, `lift_duration_ms`).
    pub fn unit(&self) -> &'static str {
        let name = self.name.as_str();
        if self.kind.is_length() {
            "px"
        } else if self.kind == ParamKind::Number
            && (name.ends_with("_ms") || name.ends_with("duration") || name.ends_with("period"))
        {
            "ms"
        } else if self.kind == ParamKind::Number && self.percent {
            "%"
        } else {
            ""
        }
    }
}

/// A number without unnecessary decimals: `1`, `0.05`, `-4.5`.
pub fn format_number(value: f64) -> String {
    if (value - value.round()).abs() < 1e-9 {
        return format!("{:.0}", value.round());
    }
    let text = format!("{value:.6}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// The message that makes a number invalid for this parameter (`effectNumberIssue`).
fn number_issue(label: &str, value: Option<f64>, spec: &ParamSpec) -> Option<String> {
    let Some(value) = value.filter(|value| value.is_finite()) else {
        return Some(format!("Enter a number for {label}."));
    };
    let below = spec.min.is_some_and(|min| value < min);
    let above = spec.max.is_some_and(|max| value > max);
    if below || above {
        return Some(match (spec.min, spec.max) {
            (Some(min), Some(max)) => format!(
                "{label} must be between {} and {}.",
                format_number(min),
                format_number(max)
            ),
            (Some(min), None) => format!("{label} must be at least {}.", format_number(min)),
            (None, Some(max)) => format!("{label} must be at most {}.", format_number(max)),
            (None, None) => String::new(),
        });
    }
    if let Some(step) = spec.step {
        let origin = spec.min.unwrap_or(0.);
        let units = (value - origin) / step;
        if (units - units.round()).abs() > 1e-8 {
            return Some(format!(
                "{label} must use increments of {}.",
                format_number(step)
            ));
        }
    }
    None
}

/// The Theme token name of a parameter value: `{ "theme": "--token" }`, or
/// `var(--token, fallback)` (`effectThemeTokenName`).
pub fn theme_token_of(value: &Value) -> Option<String> {
    match value {
        Value::Object(map) => map.get("theme").and_then(Value::as_str).map(str::to_owned),
        Value::String(text) => css_var_token(text).map(|(token, _)| token),
        _ => None,
    }
}

/// `var(--primary-200, #dab9df)` → (`--primary-200`, Some(`#dab9df`)).
pub fn css_var_token(text: &str) -> Option<(String, Option<String>)> {
    let inner = text.trim().strip_prefix("var(")?.strip_suffix(')')?;
    let (name, fallback) = match inner.split_once(',') {
        Some((name, fallback)) => (name.trim(), Some(fallback.trim().to_owned())),
        None => (inner.trim(), None),
    };
    let valid = name.starts_with("--")
        && name.len() > 2
        && name[2..]
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '-');
    valid.then(|| {
        (
            name.to_owned(),
            fallback.filter(|fallback| !fallback.is_empty()),
        )
    })
}

/// [`parameter_issue`] against the Theme tokens a parameter can reference (`tokens`, see
/// [`crate::effect_tokens::theme_tokens`]). A `{ "theme": "--token" }` reference to a token absent
/// from the list or of another `kind`, or outside the parameter's bounds, is rejected ("references
/// an incompatible Theme token"), as the core would reject it. `tokens = None`: the list is
/// unknown, the core decides. A `var(--token, fallback)` text is not checked: for the core it is
/// free CSS (manifest defaults contain some, pointing to variables that are not tokens).
pub fn parameter_issue_in(
    name: &str,
    value: &Value,
    spec: Option<&ParamSpec>,
    tokens: Option<&[ThemeToken]>,
) -> Option<String> {
    let label = humanize(name);
    let Some(spec) = spec else {
        return Some(format!("{label} is no longer declared by this Effect."));
    };
    if let Some(reference) = theme_token_of(value) {
        let compatible = !value.is_object()
            || tokens.is_none_or(|tokens| {
                tokens
                    .iter()
                    .any(|token| token.name == reference && spec.accepts_token(token))
            });
        return (!compatible).then(|| format!("{label} references an incompatible Theme token."));
    }
    if value.is_object() {
        return Some(format!("{label} has an invalid Theme value."));
    }
    if spec.kind == ParamKind::Boolean {
        return (!value.is_boolean()).then(|| format!("{label} must be enabled or disabled."));
    }
    if spec.kind == ParamKind::Choice {
        let known = value
            .as_str()
            .is_some_and(|value| spec.choice(value).is_some());
        return (!known).then(|| {
            let values: Vec<&str> = spec
                .choices
                .iter()
                .map(|choice| choice.value.as_str())
                .collect();
            format!("{label} must be one of {}.", values.join(", "))
        });
    }
    if spec.kind.is_number() {
        return number_issue(&label, number_of_json(value), spec);
    }
    let Some(text) = value.as_str() else {
        return Some(format!("Enter a valid {label} value."));
    };
    if text.trim().is_empty()
        || text.chars().count() > 128
        || text.contains([';', '{', '}', '\n', '\r'])
    {
        return Some(format!("Enter a valid {label} value."));
    }
    if spec.kind.is_length() {
        return match parse_px(text) {
            Some(pixels) => number_issue(&label, Some(pixels), spec),
            None => Some(format!("{label} must use px.")),
        };
    }
    None
}

// ---------------------------------------------------------------------------------------------
// Installed Effects
// ---------------------------------------------------------------------------------------------

/// An installed Effect, read from the normalized manifest of the snapshot.
#[derive(Clone, Debug, PartialEq)]
pub struct EffectInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: Option<String>,
    pub description: Option<String>,
    pub targets: Vec<Target>,
    /// The zones the Effect owns: two Effects do not own the same zone on the same
    /// surface.
    pub zones: Vec<String>,
    pub module_hooks: Vec<String>,
    pub related_modules: Vec<String>,
    pub params: Vec<ParamSpec>,
    /// Shipped with gloof: it can be disabled, it cannot be deleted.
    pub protected: bool,
    pub deletable: bool,
}

/// The Effect whose `character` is a preset of the parameters that follow it.
pub const LIQUID: &str = "gloof-liquid";

/// The parameters a choice writes along with itself: choosing the character of the Effect Liquid
/// writes the four physics settings of that character (stiffness, wave speed, damping, viscosity)
/// and the wake of its pointer,
/// which can then be edited one by one. The share of the water's motion that the icons take stays
/// the character's, so a custom physics keeps the strength it was chosen with. Nothing for any
/// other choice.
pub fn preset_companions(effect_id: &str, name: &str, value: &Value) -> Vec<(&'static str, Value)> {
    if effect_id != LIQUID || name != "character" {
        return Vec::new();
    }
    let Some(character) = value
        .as_str()
        .and_then(|word| serde_json::from_value::<loof_style::DockLiquid>(Value::from(word)).ok())
    else {
        return Vec::new();
    };
    let preset = loof_style::fluid::SurfaceParams::of(character);
    let (wake_strength, wake_width) = loof_style::liquid::preset_wake(character);
    // As written in decimal: an `f32` widened as it is (1.8 is 1.7999999523) would miss the step of
    // its setting.
    let number = |value: f32| Value::from((f64::from(value) * 10_000.).round() / 10_000.);
    vec![
        ("stiffness", number(preset.stiffness)),
        ("wave_speed", number(preset.wave_speed().round())),
        ("damping", number(preset.damping)),
        ("viscosity", number(preset.smoothing)),
        ("wake_strength", number(wake_strength)),
        ("wake_width", number(wake_width)),
    ]
}

/// Do the physics settings of `assignment` at this level still say the preset of its character? A
/// card of the preset is shown as chosen only then: once one of the four settings was edited, the
/// character keeps giving the icons their share of the motion, but no preset is the one in use.
/// Always true for a choice that has no preset.
pub fn preset_applies(
    effect: &EffectInfo,
    assignment: &Assignment,
    surface: Option<&str>,
    name: &str,
) -> bool {
    let Some(spec) = effect.param(name) else {
        return true;
    };
    preset_companions(&effect.id, name, &assignment.value_of(surface, spec))
        .iter()
        .all(|(companion, preset)| {
            effect
                .param(companion)
                .is_none_or(|spec| same_number(&assignment.value_of(surface, spec), preset))
        })
}

/// Writes the settings that go with a choice (see [`preset_companions`]) at one level.
fn write_companions(
    assignment: &mut Assignment,
    effect: &EffectInfo,
    surface: Option<&str>,
    companions: Vec<(&'static str, Value)>,
) {
    match surface {
        Some(surface) => {
            let parameters = &mut assignment
                .overrides
                .entry(surface.to_owned())
                .or_default()
                .parameters;
            // An override writes the whole preset: the common level may say otherwise.
            for (companion, value) in companions {
                parameters.insert(companion.to_owned(), value);
            }
        }
        None => {
            // At the common level a value the Effect has by default is no value written.
            for (companion, value) in companions {
                let default = effect
                    .param(companion)
                    .map(|spec| &spec.default)
                    .filter(|default| same_number(default, &value));
                if default.is_some() {
                    assignment.parameters.remove(companion);
                } else {
                    assignment.parameters.insert(companion.to_owned(), value);
                }
            }
        }
    }
}

fn same_number(a: &Value, b: &Value) -> bool {
    matches!((a.as_f64(), b.as_f64()), (Some(a), Some(b)) if (a - b).abs() < 1e-9)
}

/// The short identifier of the Effect in the registry (`effect_short_id` of the core): the six
/// shipped Effects have an explicit name there, any other is filed under its own id.
pub fn registry_short_id(effect_id: &str) -> &str {
    match effect_id {
        "gloof-dock-organic-motion" => "dock-organic-motion",
        "gloof-dock-app-response" => "dock-app-response",
        "gloof-systray-organic-drag" => "systray-drag",
        other => other.strip_prefix("gloof-").unwrap_or(other),
    }
}

/// The values of a `choice` parameter of the normalized manifest (`values`, `labels`), dressed up
/// by the registry fragment when it exists (`value_labels`, `value_descriptions`).
fn parse_choices(spec: &Value, declared: Option<&crate::registry::Param>) -> Vec<ParamChoice> {
    let labels = spec.get("labels").and_then(Value::as_object);
    let from_registry = |pairs: Option<&Vec<(String, String)>>, value: &str| {
        pairs
            .and_then(|pairs| pairs.iter().find(|(key, _)| key == value))
            .map(|(_, text)| text.clone())
    };
    spec.get("values")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|value| ParamChoice {
            value: value.to_owned(),
            label: from_registry(
                declared.and_then(|param| param.value_labels.as_ref()),
                value,
            )
            .or_else(|| {
                labels
                    .and_then(|labels| labels.get(value))
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| title_case(value)),
            description: from_registry(
                declared.and_then(|param| param.value_descriptions.as_ref()),
                value,
            ),
        })
        .collect()
}

impl EffectInfo {
    fn parse(value: &Value, registry: Option<&Registry>) -> Option<Self> {
        let id = value.get("id")?.as_str()?.to_owned();
        let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
        let list = |key: &str| -> Vec<String> {
            value
                .get(key)
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default()
        };
        let mut targets: Vec<Target> = list("targets")
            .iter()
            .filter_map(|name| Target::from_wire(name))
            .collect();
        targets.sort();
        targets.dedup();
        let short = registry_short_id(&id).to_owned();
        let mut params = Vec::new();
        if let Some(parameters) = value.get("parameters").and_then(Value::as_object) {
            for (name, spec) in parameters {
                let Some(kind) = spec
                    .get("kind")
                    .and_then(Value::as_str)
                    .and_then(ParamKind::from_wire)
                else {
                    continue;
                };
                let registry_id = format!("effects.{short}.{}", name.replace('_', "-"));
                let declared = registry.and_then(|registry| registry.param(&registry_id));
                let choices = if kind == ParamKind::Choice {
                    parse_choices(spec, declared)
                } else {
                    Vec::new()
                };
                params.push(ParamSpec {
                    name: name.clone(),
                    kind,
                    default: spec.get("default").cloned().unwrap_or(Value::Null),
                    min: spec.get("min").and_then(number_of_json),
                    max: spec.get("max").and_then(number_of_json),
                    step: spec.get("step").and_then(number_of_json),
                    label: declared
                        .map(|param| param.label.clone())
                        .filter(|label| !label.is_empty())
                        .unwrap_or_else(|| title_case(name)),
                    description: declared.and_then(|param| param.description.clone()),
                    registry_id: declared.map(|param| param.id.clone()),
                    percent: declared.is_some_and(|param| param.unit.as_deref() == Some("%")),
                    choices,
                });
            }
        }
        Some(Self {
            name: text("name").unwrap_or_else(|| id.clone()),
            version: text("version").unwrap_or_default(),
            author: text("author"),
            description: text("description"),
            targets,
            zones: list("zones"),
            module_hooks: list("module_hooks"),
            related_modules: list("related_modules"),
            params,
            protected: value
                .get("protected")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            deletable: value
                .get("deletable")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            id,
        })
    }

    pub fn param(&self, name: &str) -> Option<&ParamSpec> {
        self.params.iter().find(|param| param.name == name)
    }

    pub fn targets_kind(&self, target: Target) -> bool {
        self.targets.contains(&target)
    }

    /// The Effect also targets the notifications panel: for it only, "surface" remains the right
    /// word for the scope (a Bar or a Dock is called by its name).
    pub fn targets_popups(&self) -> bool {
        self.targets_kind(Target::NotificationPanel)
    }

    /// The Effect targets the popup surfaces (Flyouts, Panels and Overlays): its scope chooses
    /// among them ([`ScopeKind::Presentations`]).
    pub fn targets_presentations(&self) -> bool {
        self.targets_kind(Target::Surfaces)
    }

    fn targets_bar_or_dock(&self) -> bool {
        self.targets
            .iter()
            .any(|target| target.is_desktop_bar_or_dock())
    }

    /// The Effect targets the popup surfaces beside Bars or Docks (the bundled Liquid): its
    /// scope keeps saying which Bars and Docks, and the popups are chosen apart
    /// ([`Assignment::presentations`]). Either may be none.
    pub fn pairs_presentations(&self) -> bool {
        self.targets_presentations() && self.targets_bar_or_dock()
    }

    /// "No Dock", "No Bar", "No Bar or Dock": the scope of such an Effect given to the popups alone.
    pub fn no_surface_label(&self) -> &'static str {
        match (
            self.targets_kind(Target::Bar),
            self.targets_kind(Target::Dock),
        ) {
            (true, false) => "No Bar",
            (false, true) => "No Dock",
            _ => "No Bar or Dock",
        }
    }

    fn targets_bar_and_dock(&self) -> bool {
        self.targets_kind(Target::Bar) && self.targets_kind(Target::Dock)
    }

    /// The Effect says which Bars and which Docks it applies to apart, each with its own
    /// `Applies to` (the bundled Liquid): it targets both beside the popups.
    pub fn chooses_kinds_apart(&self) -> bool {
        self.pairs_presentations() && self.targets_bar_and_dock()
    }

    /// The scope choices of the Effect, in page order (`effectScopeOptions`).
    pub fn scope_options(&self) -> Vec<ScopeKind> {
        let mut options = Vec::new();
        if self.targets_kind(Target::Bar) {
            options.push(ScopeKind::AllBars);
        }
        if self.targets_kind(Target::Dock) {
            options.push(ScopeKind::AllDocks);
        }
        if self.targets_popups() {
            options.push(ScopeKind::AllNotificationPanels);
        }
        // Beside Bars or Docks the popups are a second axis, not one more scope.
        if self.targets_presentations() && !self.pairs_presentations() {
            options.push(ScopeKind::Presentations);
        }
        if self.targets_bar_and_dock() {
            options.push(ScopeKind::AllSurfaces);
        }
        if self.targets_bar_or_dock() {
            options.push(ScopeKind::Specific);
        }
        options
    }

    /// The label of a scope for this Effect. The word "surface" is only used if there is something
    /// other than a Bar or a Dock to designate.
    pub fn scope_label(&self, kind: ScopeKind) -> &'static str {
        let module_scoped = !self.module_hooks.is_empty();
        match kind {
            ScopeKind::AllBars if module_scoped => "All Bars · matching Modules",
            ScopeKind::AllBars => "All Bars",
            ScopeKind::AllDocks => "All Docks",
            ScopeKind::AllNotificationPanels => "Notification panel",
            ScopeKind::Presentations => "Flyouts, Panels and Overlays",
            ScopeKind::AllSurfaces => "All Bars and Docks",
            ScopeKind::Specific | ScopeKind::PerKind => "Specific Bars and Docks",
        }
    }
}

/// What an Effect that [`EffectInfo::chooses_kinds_apart`] reaches of one kind, Bars or Docks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KindScope {
    /// Every one of that kind, those to come included.
    All,
    /// The instances listed, by identifier; never empty (none is [`KindScope::None`]).
    Specific(BTreeSet<String>),
    None,
}

/// The choice of one `Applies to` of a kind, without its instances.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KindChoice {
    All,
    Specific,
    None,
}

impl KindChoice {
    pub const ALL: [Self; 3] = [Self::All, Self::Specific, Self::None];

    pub fn wire(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Specific => "specific",
            Self::None => "none",
        }
    }

    pub fn from_wire(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|choice| choice.wire() == name)
    }

    /// `All Docks`, `Specific Bars`, `No Dock`: the same words for both kinds, but for the noun.
    pub fn label(self, kind: Target) -> &'static str {
        match (self, kind) {
            (Self::All, Target::Bar) => "All Bars",
            (Self::Specific, Target::Bar) => "Specific Bars",
            (Self::None, Target::Bar) => "No Bar",
            (Self::All, _) => "All Docks",
            (Self::Specific, _) => "Specific Docks",
            (Self::None, _) => "No Dock",
        }
    }
}

impl KindScope {
    pub fn choice(&self) -> KindChoice {
        match self {
            Self::All => KindChoice::All,
            Self::Specific(_) => KindChoice::Specific,
            Self::None => KindChoice::None,
        }
    }

    fn of(ids: BTreeSet<String>) -> Self {
        if ids.is_empty() {
            Self::None
        } else {
            Self::Specific(ids)
        }
    }
}

/// The scope that says `docks` and `bars`, in the plainest words the core reads: `all_docks`
/// while no Bar is chosen, as a profile that never chose one has it; `per_kind` only for every
/// one of a kind beside some of the other.
pub(crate) fn scope_of_kinds(docks: &KindScope, bars: &KindScope) -> Scope {
    let ids = |scope: &KindScope| match scope {
        KindScope::Specific(ids) => ids.clone(),
        _ => BTreeSet::new(),
    };
    match (docks, bars) {
        (KindScope::All, KindScope::All) => Scope::AllSurfaces,
        (KindScope::All, KindScope::None) => Scope::AllDocks,
        (KindScope::None, KindScope::All) => Scope::AllBars,
        (KindScope::All, specific) => Scope::PerKind {
            all: BTreeSet::from([Target::Dock]),
            ids: ids(specific),
        },
        (specific, KindScope::All) => Scope::PerKind {
            all: BTreeSet::from([Target::Bar]),
            ids: ids(specific),
        },
        (docks, bars) => Scope::Surfaces(ids(docks).union(&ids(bars)).cloned().collect()),
    }
}

// ---------------------------------------------------------------------------------------------
// Assignments
// ---------------------------------------------------------------------------------------------

/// The kind of a scope, without its surfaces (`scope.kind` of the core).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScopeKind {
    AllBars,
    AllDocks,
    AllSurfaces,
    AllNotificationPanels,
    /// Chosen Presentations: Flyouts, Panels, Overlays (`presentations` of the core).
    Presentations,
    /// Chosen instances (`surfaces` of the core).
    Specific,
    /// Every one of a kind beside chosen instances of the other (`per_kind` of the core):
    /// written by the `Applies to` of each kind, never offered as a choice of its own.
    PerKind,
}

impl ScopeKind {
    pub fn from_wire(name: &str) -> Option<Self> {
        Some(match name {
            "all_bars" => Self::AllBars,
            "all_docks" => Self::AllDocks,
            "all_surfaces" => Self::AllSurfaces,
            "all_notification_panels" => Self::AllNotificationPanels,
            "presentations" => Self::Presentations,
            "surfaces" => Self::Specific,
            "per_kind" => Self::PerKind,
            _ => return None,
        })
    }

    pub fn wire(self) -> &'static str {
        match self {
            Self::AllBars => "all_bars",
            Self::AllDocks => "all_docks",
            Self::AllSurfaces => "all_surfaces",
            Self::AllNotificationPanels => "all_notification_panels",
            Self::Presentations => "presentations",
            Self::Specific => "surfaces",
            Self::PerKind => "per_kind",
        }
    }
}

/// Which surfaces the Effect applies to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    AllBars,
    AllDocks,
    /// All the Bars and Docks the Effect targets.
    AllSurfaces,
    AllNotificationPanels,
    /// The popup surfaces of the kinds listed (Flyouts, Panels, Overlays); none is a valid choice.
    Presentations(BTreeSet<PresentationKind>),
    /// Specific instances, by identifier, sorted.
    Surfaces(BTreeSet<String>),
    /// Every Bar or every Dock (`all`), plus the instances in `ids`.
    PerKind {
        all: BTreeSet<Target>,
        ids: BTreeSet<String>,
    },
}

impl Scope {
    pub fn kind(&self) -> ScopeKind {
        match self {
            Self::AllBars => ScopeKind::AllBars,
            Self::AllDocks => ScopeKind::AllDocks,
            Self::AllSurfaces => ScopeKind::AllSurfaces,
            Self::AllNotificationPanels => ScopeKind::AllNotificationPanels,
            Self::Presentations(_) => ScopeKind::Presentations,
            Self::Surfaces(_) => ScopeKind::Specific,
            Self::PerKind { .. } => ScopeKind::PerKind,
        }
    }

    /// The instances the scope names one by one.
    pub fn named_ids(&self) -> Option<&BTreeSet<String>> {
        match self {
            Self::Surfaces(ids) | Self::PerKind { ids, .. } => Some(ids),
            _ => None,
        }
    }

    /// Does the scope reach every Bar (`Target::Bar`) or every Dock (`Target::Dock`)?
    fn takes_all(&self, kind: Target) -> bool {
        match self {
            Self::AllBars => kind == Target::Bar,
            Self::AllDocks => kind == Target::Dock,
            Self::AllSurfaces => kind.is_desktop_bar_or_dock(),
            Self::PerKind { all, .. } => all.contains(&kind),
            _ => false,
        }
    }

    /// What the scope reaches of `kind`, Bars or Docks; `surfaces` tell the kind of a named one.
    pub fn of_kind(&self, kind: Target, surfaces: &[SurfaceInfo]) -> KindScope {
        if self.takes_all(kind) {
            return KindScope::All;
        }
        let ids = self.named_ids().map_or_else(BTreeSet::new, |ids| {
            surfaces
                .iter()
                .filter(|surface| surface.kind == kind && ids.contains(&surface.id))
                .map(|surface| surface.id.clone())
                .collect()
        });
        KindScope::of(ids)
    }

    fn parse(value: &Value) -> Option<Self> {
        Some(match value.get("kind")?.as_str()? {
            "all_bars" => Self::AllBars,
            "all_docks" => Self::AllDocks,
            "all_surfaces" => Self::AllSurfaces,
            "all_notification_panels" => Self::AllNotificationPanels,
            "presentations" => Self::Presentations(
                value
                    .get("kinds")
                    .and_then(Value::as_array)
                    .map(|kinds| {
                        kinds
                            .iter()
                            .filter_map(|kind| {
                                serde_json::from_value::<PresentationKind>(kind.clone()).ok()
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
            ),
            "surfaces" => Self::Surfaces(ids_of(value)),
            "per_kind" => Self::PerKind {
                all: value
                    .get("all")
                    .and_then(Value::as_array)
                    .map(|kinds| {
                        kinds
                            .iter()
                            .filter_map(|kind| kind.as_str().and_then(Target::from_wire))
                            .collect()
                    })
                    .unwrap_or_default(),
                ids: ids_of(value),
            },
            _ => return None,
        })
    }

    fn to_value(&self) -> Value {
        let mut map = Map::new();
        map.insert("kind".into(), Value::String(self.kind().wire().into()));
        if let Self::Surfaces(ids) = self {
            map.insert(
                "ids".into(),
                Value::Array(ids.iter().cloned().map(Value::String).collect()),
            );
        }
        // As the core writes it: an empty list is left out.
        if let Self::PerKind { all, ids } = self {
            if !all.is_empty() {
                map.insert(
                    "all".into(),
                    Value::Array(
                        all.iter()
                            .map(|kind| Value::String(kind.wire().to_owned()))
                            .collect(),
                    ),
                );
            }
            if !ids.is_empty() {
                map.insert(
                    "ids".into(),
                    Value::Array(ids.iter().cloned().map(Value::String).collect()),
                );
            }
        }
        if let Self::Presentations(kinds) = self {
            map.insert(
                "kinds".into(),
                Value::Array(
                    kinds
                        .iter()
                        .map(|kind| Value::String(kind.name().to_owned()))
                        .collect(),
                ),
            );
        }
        Value::Object(map)
    }
}

/// The `ids` of a scope, sorted.
fn ids_of(scope: &Value) -> BTreeSet<String> {
    scope
        .get("ids")
        .and_then(Value::as_array)
        .map(|ids| {
            ids.iter()
                .filter_map(|id| id.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// What an instance changes about the Effect: its activation and its values.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SurfaceOverride {
    /// `None`: the common activation applies.
    pub enabled: Option<bool>,
    pub parameters: BTreeMap<String, Value>,
}

/// The assignment of an Effect: activation, scope, common values and per-instance overrides
/// (`EffectAssignment` of the core).
#[derive(Clone, Debug, PartialEq)]
pub struct Assignment {
    pub effect: String,
    pub enabled: bool,
    pub scope: Scope,
    pub parameters: BTreeMap<String, Value>,
    pub overrides: BTreeMap<String, SurfaceOverride>,
    /// The popup surfaces the Effect also applies to, beside its scope of Bars and Docks
    /// (`presentations` of the core): for an Effect that
    /// [`EffectInfo::pairs_presentations`]. Empty for any other.
    pub presentations: BTreeSet<PresentationKind>,
}

/// "Flyouts", "Panels", "Overlays".
pub fn presentation_plural(kind: PresentationKind) -> &'static str {
    match kind {
        PresentationKind::Flyout => "Flyouts",
        PresentationKind::Panel => "Panels",
        PresentationKind::Overlay => "Overlays",
    }
}

fn parameters_of(value: Option<&Value>) -> BTreeMap<String, Value> {
    value
        .and_then(Value::as_object)
        .map(|map| {
            map.iter()
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect()
        })
        .unwrap_or_default()
}

impl Assignment {
    /// Reads an assignment from the snapshot; `None` if it has no readable Effect or scope.
    pub fn parse(value: &Value) -> Option<Self> {
        let overrides = value
            .get("overrides")
            .and_then(Value::as_object)
            .map(|map| {
                map.iter()
                    .map(|(surface, override_)| {
                        (
                            surface.clone(),
                            SurfaceOverride {
                                enabled: override_.get("enabled").and_then(Value::as_bool),
                                parameters: parameters_of(override_.get("parameters")),
                            },
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(Self {
            effect: value.get("effect")?.as_str()?.to_owned(),
            enabled: value
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            scope: Scope::parse(value.get("scope")?)?,
            parameters: parameters_of(value.get("parameters")),
            overrides,
            presentations: value
                .get("presentations")
                .and_then(Value::as_array)
                .map(|kinds| {
                    kinds
                        .iter()
                        .filter_map(|kind| {
                            serde_json::from_value::<PresentationKind>(kind.clone()).ok()
                        })
                        .collect()
                })
                .unwrap_or_default(),
        })
    }

    /// The popup surfaces the assignment names, by its scope or beside it.
    pub fn popup_kinds(&self) -> &BTreeSet<PresentationKind> {
        match &self.scope {
            Scope::Presentations(kinds) => kinds,
            _ => &self.presentations,
        }
    }

    /// Is the Effect on, and do the popup surfaces it names take in `kind` (a Flyout, a Panel, an
    /// Overlay)? What decides whether an Effect on the popup surfaces moves that Presentation.
    pub fn applies_to_presentation(&self, kind: PresentationKind) -> bool {
        self.enabled && self.popup_kinds().contains(&kind)
    }

    /// The shape the core reads and writes: `parameters` and `overrides` only appear if they are
    /// non-empty, as in its responses.
    pub fn to_value(&self) -> Value {
        let mut map = Map::new();
        map.insert("effect".into(), Value::String(self.effect.clone()));
        map.insert("enabled".into(), Value::Bool(self.enabled));
        map.insert("scope".into(), self.scope.to_value());
        if !self.parameters.is_empty() {
            map.insert(
                "parameters".into(),
                Value::Object(self.parameters.clone().into_iter().collect()),
            );
        }
        if !self.overrides.is_empty() {
            let overrides: Map<String, Value> = self
                .overrides
                .iter()
                .map(|(surface, override_)| {
                    let mut entry = Map::new();
                    if let Some(enabled) = override_.enabled {
                        entry.insert("enabled".into(), Value::Bool(enabled));
                    }
                    if !override_.parameters.is_empty() {
                        entry.insert(
                            "parameters".into(),
                            Value::Object(override_.parameters.clone().into_iter().collect()),
                        );
                    }
                    (surface.clone(), Value::Object(entry))
                })
                .collect();
            map.insert("overrides".into(), Value::Object(overrides));
        }
        if !self.presentations.is_empty() {
            map.insert(
                "presentations".into(),
                Value::Array(
                    self.presentations
                        .iter()
                        .map(|kind| Value::String(kind.name().to_owned()))
                        .collect(),
                ),
            );
        }
        Value::Object(map)
    }

    /// A new, inactive assignment, with the scope the core proposes based on the Effect's
    /// targets (`effectAssignment(create)`).
    pub fn new_inactive(effect: &EffectInfo, surfaces: &[SurfaceInfo]) -> Self {
        // Beside Bars or Docks the popups are chosen apart and start empty (as the core seeds it);
        // such an Effect starts on its Docks alone, and is given a Bar only when one is chosen.
        let pairs = effect.pairs_presentations();
        let targets: Vec<Target> = effect
            .targets
            .iter()
            .copied()
            .filter(|target| !(pairs && *target == Target::Surfaces))
            .filter(|target| {
                !(pairs && effect.targets_kind(Target::Dock) && *target == Target::Bar)
            })
            .collect();
        let scope = match targets.as_slice() {
            [Target::Bar] => Scope::AllBars,
            [Target::Dock] => Scope::AllDocks,
            [Target::NotificationPanel] => Scope::AllNotificationPanels,
            [Target::Surfaces] => Scope::Presentations(PresentationKind::ALL.into_iter().collect()),
            _ if !targets.is_empty()
                && targets.iter().all(|target| target.is_desktop_bar_or_dock()) =>
            {
                Scope::AllSurfaces
            }
            _ => Scope::Surfaces(
                surfaces
                    .iter()
                    .filter(|surface| targets.contains(&surface.kind))
                    .map(|surface| surface.id.clone())
                    .collect(),
            ),
        };
        Self {
            effect: effect.id.clone(),
            enabled: false,
            scope,
            parameters: BTreeMap::new(),
            overrides: BTreeMap::new(),
            presentations: BTreeSet::new(),
        }
    }

    /// The activation on a surface: the override wins over the common activation.
    pub fn enabled_on(&self, surface: &str) -> bool {
        self.overrides
            .get(surface)
            .and_then(|override_| override_.enabled)
            .unwrap_or(self.enabled)
    }

    /// The effective value of a parameter: the surface's override, otherwise the common value,
    /// otherwise the manifest default (`effectParameterValue`).
    pub fn value_of(&self, surface: Option<&str>, spec: &ParamSpec) -> Value {
        if let Some(surface) = surface
            && let Some(value) = self
                .overrides
                .get(surface)
                .and_then(|override_| override_.parameters.get(&spec.name))
        {
            return value.clone();
        }
        self.parameters
            .get(&spec.name)
            .cloned()
            .unwrap_or_else(|| spec.default.clone())
    }

    /// The value is written at this level (common or surface), not inherited.
    pub fn has_value(&self, surface: Option<&str>, name: &str) -> bool {
        self.written(surface, name).is_some()
    }

    /// The value written at this level (common or a surface), `None` when the level inherits.
    pub fn written(&self, surface: Option<&str>, name: &str) -> Option<&Value> {
        match surface {
            Some(surface) => self
                .overrides
                .get(surface)
                .and_then(|override_| override_.parameters.get(name)),
            None => self.parameters.get(name),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The catalog
// ---------------------------------------------------------------------------------------------

/// Where an Effect stands: applied somewhere, enabled with no surface to apply it to, or inactive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffectState {
    /// Enabled, and its scope designates at least one surface.
    Applied {
        surfaces: usize,
    },
    /// Enabled, but no surface matches the scope: nothing is painted.
    EnabledWithoutSurface,
    Inactive,
}

impl EffectState {
    pub fn is_applied(self) -> bool {
        matches!(self, Self::Applied { .. })
    }
}

/// An Effect package the core set aside at load time: it does not apply, its possible
/// assignment stays inert, the other Effects continue. Settings shows it with its
/// reason and, unless it ships with gloof, offers to delete it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvalidEffect {
    /// The package folder name: the Effect id when the package is well-formed.
    pub id: String,
    pub reason: String,
    pub deletable: bool,
}

/// The start of the core's reason for a package of an older manifest format (a log line, with
/// its `[values]`), and what Settings says instead (design review of 5 Dec).
const LEGACY_FORMAT_REASON: &str = "legacy CSS Effects are no longer supported";
pub const LEGACY_FORMAT_TEXT: &str =
    "Made for an older gloof: this Effect needs updating by its author.";

/// The reason of the core as the user reads it: a plain sentence for what the core says in its
/// own words, the reason itself otherwise.
fn readable_reason(reason: &str) -> String {
    if reason.starts_with(LEGACY_FORMAT_REASON) {
        LEGACY_FORMAT_TEXT.to_owned()
    } else {
        reason.to_owned()
    }
}

impl InvalidEffect {
    fn parse(value: &Value) -> Option<Self> {
        Some(Self {
            id: value.get("id")?.as_str()?.to_owned(),
            reason: readable_reason(
                value
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
            ),
            deletable: value
                .get("deletable")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        })
    }
}

/// A problem in a saved assignment (`assignment_issues` of the core). It only degrades what
/// applies: a rejected value falls back to the default value, an unusable scope or a missing
/// package apply nowhere, the second Effect of a contested zone is discarded on that surface. It
/// does not block Save as long as the draft does not touch it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssignmentIssue {
    pub effect: String,
    /// `surface`, `parameter`, `scope`, `override`, `missing` or `conflict`.
    pub kind: String,
    pub surface: Option<String>,
    pub parameter: Option<String>,
    pub message: String,
}

impl AssignmentIssue {
    fn parse(value: &Value) -> Option<Self> {
        let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
        Some(Self {
            effect: text("effect")?,
            kind: text("kind").unwrap_or_default(),
            surface: text("surface"),
            parameter: text("parameter"),
            message: text("message").unwrap_or_default(),
        })
    }
}

/// The value that `assignments` gives to `name` of `effect`, common (`surface = None`) or
/// overridden.
fn stored_value<'a>(
    assignments: &'a [Assignment],
    effect: &str,
    surface: Option<&str>,
    name: &str,
) -> Option<&'a Value> {
    let assignment = assignments.iter().find(|a| a.effect == effect)?;
    match surface {
        None => assignment.parameters.get(name),
        Some(surface) => assignment.overrides.get(surface)?.parameters.get(name),
    }
}

/// The installed Effects and the targetable surfaces, as the draft carries them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Catalog {
    pub effects: Vec<EffectInfo>,
    pub surfaces: Vec<SurfaceInfo>,
}

impl Catalog {
    /// Reads the content of a draft. `registry` brings labels and descriptions from the
    /// `effects.<id>.*` fragment.
    pub fn parse(content: &EffectsContent, registry: Option<&Registry>) -> Self {
        Self {
            effects: content
                .effects
                .iter()
                .filter_map(|effect| EffectInfo::parse(effect, registry))
                .collect(),
            surfaces: content
                .surfaces
                .iter()
                .filter_map(|surface| {
                    Some(SurfaceInfo {
                        id: surface.get("id")?.as_str()?.to_owned(),
                        kind: Target::from_wire(surface.get("kind")?.as_str()?)?,
                    })
                })
                .collect(),
        }
    }

    pub fn effect(&self, id: &str) -> Option<&EffectInfo> {
        self.effects.iter().find(|effect| effect.id == id)
    }

    /// The runtime surfaces the Effect can target.
    pub fn eligible_surfaces(&self, effect: &EffectInfo) -> Vec<&SurfaceInfo> {
        self.surfaces
            .iter()
            .filter(|surface| effect.targets.contains(&surface.kind))
            .collect()
    }

    /// The surfaces that receive the Effect based on its scope (`effectSurfaces`). The
    /// notifications panel is not an instance: it appears there as a virtual surface.
    pub fn effect_surfaces(&self, effect: &EffectInfo, assignment: &Assignment) -> Vec<SurfaceRef> {
        let eligible = self.eligible_surfaces(effect);
        let real = |surface: &&SurfaceInfo| SurfaceRef {
            id: surface.id.clone(),
            kind: surface.kind,
            virtual_surface: false,
        };
        // The three share the PopupHost and are no instance: each one chosen is a virtual
        // surface, named in the plural (`flyouts`, `panels`, `overlays`) as the status line says it.
        let popups = |kinds: &BTreeSet<PresentationKind>| -> Vec<SurfaceRef> {
            kinds
                .iter()
                .map(|kind| SurfaceRef {
                    id: format!("{}s", kind.name()),
                    kind: Target::Surfaces,
                    virtual_surface: true,
                })
                .collect()
        };
        let mut surfaces: Vec<SurfaceRef> = match &assignment.scope {
            Scope::AllBars => eligible
                .iter()
                .filter(|surface| surface.kind == Target::Bar)
                .map(real)
                .collect(),
            Scope::AllDocks => eligible
                .iter()
                .filter(|surface| surface.kind == Target::Dock)
                .map(real)
                .collect(),
            Scope::AllSurfaces => eligible
                .iter()
                .filter(|surface| surface.kind.is_desktop_bar_or_dock())
                .map(real)
                .collect(),
            Scope::AllNotificationPanels => {
                if effect.targets_popups() {
                    vec![SurfaceRef {
                        id: "notification-panel".to_owned(),
                        kind: Target::NotificationPanel,
                        virtual_surface: true,
                    }]
                } else {
                    Vec::new()
                }
            }
            Scope::Presentations(kinds) => {
                if effect.targets_presentations() {
                    popups(kinds)
                } else {
                    Vec::new()
                }
            }
            Scope::Surfaces(ids) => eligible
                .iter()
                .filter(|surface| ids.contains(&surface.id))
                .map(real)
                .collect(),
            Scope::PerKind { all, ids } => eligible
                .iter()
                .filter(|surface| {
                    (surface.kind.is_desktop_bar_or_dock() && all.contains(&surface.kind))
                        || ids.contains(&surface.id)
                })
                .map(real)
                .collect(),
        };
        // The popups chosen beside the scope of Bars and Docks.
        if effect.pairs_presentations() && !matches!(assignment.scope, Scope::Presentations(_)) {
            surfaces.extend(popups(&assignment.presentations));
        }
        surfaces
    }

    /// The state of an Effect for the list: applied when it is enabled and its scope designates at
    /// least one surface (`effectLibraryCard`).
    pub fn state(&self, effect: &EffectInfo, assignment: Option<&Assignment>) -> EffectState {
        let Some(assignment) = assignment.filter(|assignment| assignment.enabled) else {
            return EffectState::Inactive;
        };
        match self.effect_surfaces(effect, assignment).len() {
            0 => EffectState::EnabledWithoutSurface,
            surfaces => EffectState::Applied { surfaces },
        }
    }
}

/// Migrates the references to the instance `from` to `to` in the content of an Effects draft: the
/// `ids` of a `surfaces` scope (sorted, without duplicates: the core's `BTreeSet`) and the key
/// `overrides.<name>` of an assignment. If a reference changed, the `surfaces` entry (list of
/// targetable instances) follows too, so the Effects page stays consistent with the draft. Returns
/// true if the content changed: without a reference, it stays identical to its baseline (the
/// Effects draft stays clean). Called by an instance rename, then in the other direction by its
/// undo.
///
/// The core validates this draft against the surfaces of the candidate configuration of the same
/// `settings.save`: the save that renames an instance and migrates its references
/// succeeds without a prior restart.
pub fn rename_surface_references(content: &mut EffectsContent, from: &str, to: &str) -> bool {
    if from == to {
        return false;
    }
    let mut changed = false;
    for assignment in &mut content.assignments {
        let Some(assignment) = assignment.as_object_mut() else {
            continue;
        };
        if let Some(ids) = assignment
            .get_mut("scope")
            .filter(|scope| scope.get("kind").and_then(Value::as_str) == Some("surfaces"))
            .and_then(|scope| scope.get_mut("ids"))
            .and_then(Value::as_array_mut)
            && ids.iter().any(|id| id.as_str() == Some(from))
        {
            let mut renamed: BTreeSet<String> = ids
                .iter()
                .filter_map(|id| id.as_str().map(str::to_owned))
                .collect();
            renamed.remove(from);
            renamed.insert(to.to_owned());
            *ids = renamed.into_iter().map(Value::String).collect();
            changed = true;
        }
        if let Some(overrides) = assignment
            .get_mut("overrides")
            .and_then(Value::as_object_mut)
            && let Some(moved) = overrides.remove(from)
        {
            // An override already written under the new name (stale reference) keeps priority.
            overrides.entry(to.to_owned()).or_insert(moved);
            changed = true;
        }
    }
    if changed {
        for surface in &mut content.surfaces {
            if surface.get("id").and_then(Value::as_str) == Some(from) {
                surface["id"] = Value::String(to.to_owned());
            }
        }
    }
    changed
}

/// What an instance deletion removed from the Effects draft: enough to restore it
/// ([`restore_surface_references`]) when the deletion is undone.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PurgedReferences {
    /// The touched assignments, in order: original position and content from before. `removed`:
    /// the assignment no longer targeted any instance, it was removed.
    assignments: Vec<PurgedAssignment>,
    /// The entry of the targetable instances list: position and content.
    surface: Option<(usize, Value)>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct PurgedAssignment {
    index: usize,
    original: Value,
    removed: bool,
}

/// Removes the references to the deleted instance `name` from the content of an Effects draft: its
/// `id` in the `surfaces` scopes and its `overrides.<name>` override. A `surfaces` scope that no
/// longer targets anything is invalid for the core (`ids = []`): the assignment is removed, the
/// Effect goes back to having no assignment. The `surfaces` entry (targetable instances) follows.
/// `None` if nothing referenced the instance: the draft stays identical to its baseline. Symmetric
/// to [`rename_surface_references`]; without it, a stale reference saved along with the deletion
/// could no longer be fixed from Settings.
pub fn purge_surface_references(
    content: &mut EffectsContent,
    name: &str,
) -> Option<PurgedReferences> {
    let mut purged = Vec::new();
    let mut kept = Vec::with_capacity(content.assignments.len());
    for (index, mut assignment) in std::mem::take(&mut content.assignments)
        .into_iter()
        .enumerate()
    {
        let original = assignment.clone();
        let mut changed = false;
        let mut emptied = false;
        if let Some(object) = assignment.as_object_mut() {
            if let Some(ids) = object
                .get_mut("scope")
                .filter(|scope| scope.get("kind").and_then(Value::as_str) == Some("surfaces"))
                .and_then(|scope| scope.get_mut("ids"))
                .and_then(Value::as_array_mut)
                && ids.iter().any(|id| id.as_str() == Some(name))
            {
                ids.retain(|id| id.as_str() != Some(name));
                emptied = ids.is_empty();
                changed = true;
            }
            if let Some(overrides) = object.get_mut("overrides").and_then(Value::as_object_mut)
                && overrides.remove(name).is_some()
            {
                changed = true;
            }
        }
        if changed {
            purged.push(PurgedAssignment {
                index,
                original,
                removed: emptied,
            });
        }
        if !emptied {
            kept.push(assignment);
        }
    }
    content.assignments = kept;
    if purged.is_empty() {
        return None;
    }
    let surface = content
        .surfaces
        .iter()
        .position(|surface| surface.get("id").and_then(Value::as_str) == Some(name))
        .map(|position| (position, content.surfaces.remove(position)));
    Some(PurgedReferences {
        assignments: purged,
        surface,
    })
}

/// Restores what [`purge_surface_references`] removed for `name`. Idempotent: on content that has
/// already regained these references (Discard of the Effects section in the meantime), nothing
/// changes.
pub fn restore_surface_references(
    content: &mut EffectsContent,
    name: &str,
    purged: &PurgedReferences,
) {
    let effect_of = |value: &Value| {
        value
            .get("effect")
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    for entry in &purged.assignments {
        let effect = effect_of(&entry.original);
        let existing = content
            .assignments
            .iter_mut()
            .find(|assignment| effect_of(assignment) == effect);
        let Some(existing) = existing else {
            let at = entry.index.min(content.assignments.len());
            content.assignments.insert(at, entry.original.clone());
            continue;
        };
        let Some(object) = existing.as_object_mut() else {
            continue;
        };
        let was_scoped = entry
            .original
            .pointer("/scope/ids")
            .and_then(Value::as_array)
            .is_some_and(|ids| ids.iter().any(|id| id.as_str() == Some(name)));
        if was_scoped
            && let Some(ids) = object
                .get_mut("scope")
                .filter(|scope| scope.get("kind").and_then(Value::as_str) == Some("surfaces"))
                .and_then(|scope| scope.get_mut("ids"))
                .and_then(Value::as_array_mut)
        {
            let mut restored: BTreeSet<String> = ids
                .iter()
                .filter_map(|id| id.as_str().map(str::to_owned))
                .collect();
            restored.insert(name.to_owned());
            *ids = restored.into_iter().map(Value::String).collect();
        }
        if let Some(value) = entry.original.pointer(&format!("/overrides/{name}")) {
            let overrides = object
                .entry("overrides")
                .or_insert_with(|| Value::Object(Map::new()));
            if let Some(overrides) = overrides.as_object_mut() {
                overrides
                    .entry(name.to_owned())
                    .or_insert_with(|| value.clone());
            }
        }
    }
    if let Some((position, surface)) = &purged.surface
        && !content
            .surfaces
            .iter()
            .any(|existing| existing.get("id").and_then(Value::as_str) == Some(name))
    {
        let at = (*position).min(content.surfaces.len());
        content.surfaces.insert(at, surface.clone());
    }
}

/// A zone that two active Effects contest on the same surface (`effect_conflicts` of the core).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZoneConflict {
    pub surface: String,
    pub zone: String,
    pub first_effect: String,
    pub second_effect: String,
}

impl ZoneConflict {
    /// The kind of popup the zone is contested for, when it is one: the popup surfaces are
    /// arbitrated kind by kind, each a virtual surface of the catalog.
    pub fn presentation(&self) -> Option<PresentationKind> {
        PresentationKind::ALL
            .into_iter()
            .find(|kind| self.surface == format!("{}s", kind.name()))
    }

    pub fn message(&self) -> String {
        let place = self
            .presentation()
            .map_or(self.surface.as_str(), |kind| presentation_plural(kind));
        format!(
            "{} and {} both own {} on {}.",
            self.first_effect, self.second_effect, self.zone, place
        )
    }
}

/// The zone conflicts of a set of assignments (`effectConflicts`): an active Effect on a
/// surface owns its zones, a second active Effect on the same zone is a conflict. An
/// override that disables the Effect on a surface lifts the conflict on that surface.
///
/// The popup surfaces are arbitrated kind by kind, as the core does (`surface_effects`): each kind
/// an assignment names is a surface of its own here ([`Catalog::effect_surfaces`]), so Liquid on
/// Flyouts and Popup motion on Panels do not conflict, and an overlap names its kind. The Effects
/// are taken by id, the order in which the core gives a zone to the first.
pub fn conflicts(catalog: &Catalog, assignments: &[Assignment]) -> Vec<ZoneConflict> {
    let mut owners: BTreeMap<(String, String), String> = BTreeMap::new();
    let mut found = Vec::new();
    let mut assignments: Vec<&Assignment> = assignments.iter().collect();
    assignments.sort_by(|a, b| a.effect.cmp(&b.effect));
    for assignment in assignments {
        let Some(effect) = catalog.effect(&assignment.effect) else {
            continue;
        };
        for surface in catalog.effect_surfaces(effect, assignment) {
            if !assignment.enabled_on(&surface.id) {
                continue;
            }
            for zone in &effect.zones {
                let key = (surface.id.clone(), zone.clone());
                match owners.get(&key) {
                    Some(first) => found.push(ZoneConflict {
                        surface: surface.id.clone(),
                        zone: zone.clone(),
                        first_effect: first.clone(),
                        second_effect: effect.id.clone(),
                    }),
                    None => {
                        owners.insert(key, effect.id.clone());
                    }
                }
            }
        }
    }
    found
}

/// A parameter whose value is rejected, with its location.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParameterIssue {
    pub effect: String,
    pub effect_name: String,
    pub name: String,
    /// `None`: the common value; otherwise the overridden surface.
    pub surface: Option<String>,
    pub message: String,
}

impl ParameterIssue {
    /// "Dock magnification · main-dock: Influence must be between…": the banner line.
    pub fn message_with_location(&self) -> String {
        match &self.surface {
            Some(surface) => format!("{} · {surface}: {}", self.effect_name, self.message),
            None => format!("{}: {}", self.effect_name, self.message),
        }
    }
}

/// [`parameter_issues`] against the referenceable Theme tokens (see [`parameter_issue_in`]).
pub fn parameter_issues_in(
    catalog: &Catalog,
    assignments: &[Assignment],
    tokens: Option<&[ThemeToken]>,
) -> Vec<ParameterIssue> {
    let mut issues = Vec::new();
    for assignment in assignments {
        let Some(effect) = catalog.effect(&assignment.effect) else {
            continue;
        };
        let mut inspect = |values: &BTreeMap<String, Value>, surface: Option<&str>| {
            for (name, value) in values {
                if let Some(message) = parameter_issue_in(name, value, effect.param(name), tokens) {
                    issues.push(ParameterIssue {
                        effect: effect.id.clone(),
                        effect_name: effect.name.clone(),
                        name: name.clone(),
                        surface: surface.map(str::to_owned),
                        message,
                    });
                }
            }
        };
        inspect(&assignment.parameters, None);
        for (surface, override_) in &assignment.overrides {
            inspect(&override_.parameters, Some(surface));
        }
    }
    issues
}

/// Everything that blocks saving the draft, before any call to the core.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EffectsIssues {
    pub conflicts: Vec<ZoneConflict>,
    pub parameters: Vec<ParameterIssue>,
}

impl EffectsIssues {
    /// The banner lines, one per problem.
    pub fn messages(&self) -> Vec<String> {
        self.parameters
            .iter()
            .map(ParameterIssue::message_with_location)
            .chain(self.conflicts.iter().map(ZoneConflict::message))
            .collect()
    }
}

// ---------------------------------------------------------------------------------------------
// Draft editing gestures
// ---------------------------------------------------------------------------------------------

impl EffectsDraft {
    /// The draft catalog (`registry`: labels from the `effects.<id>.*` fragment).
    pub fn catalog(&self, registry: Option<&Registry>) -> Catalog {
        Catalog::parse(self.draft(), registry)
    }

    /// The packages set aside by the core, based on the saved state.
    pub fn invalid_effects(&self) -> Vec<InvalidEffect> {
        self.baseline()
            .invalid
            .iter()
            .filter_map(InvalidEffect::parse)
            .collect()
    }

    /// The set-aside package that carries this id.
    pub fn invalid_effect(&self, id: &str) -> Option<InvalidEffect> {
        self.invalid_effects()
            .into_iter()
            .find(|invalid| invalid.id == id)
    }

    /// The draft assignments, readable.
    pub fn assignments(&self) -> Vec<Assignment> {
        self.draft()
            .assignments
            .iter()
            .filter_map(Assignment::parse)
            .collect()
    }

    pub fn assignment(&self, effect_id: &str) -> Option<Assignment> {
        self.draft()
            .assignments
            .iter()
            .filter_map(Assignment::parse)
            .find(|assignment| assignment.effect == effect_id)
    }

    /// The draft problems: out-of-bounds values and contested zones. A problem already
    /// saved (same value at the same place, same conflict) is not one: the core tolerates it
    /// and it is shown by [`EffectsDraft::stored_issues`]. Only what the draft
    /// introduces blocks Save.
    pub fn issues(&self) -> EffectsIssues {
        if !self.is_dirty() {
            return EffectsIssues::default();
        }
        let catalog = self.catalog(None);
        let assignments = self.assignments();
        let stored = self.baseline_assignments();
        let stored_conflicts = conflicts(&Catalog::parse(self.baseline(), None), &stored);
        let same_pair = |a: &ZoneConflict, b: &ZoneConflict| {
            a.surface == b.surface
                && a.zone == b.zone
                && ((a.first_effect == b.first_effect && a.second_effect == b.second_effect)
                    || (a.first_effect == b.second_effect && a.second_effect == b.first_effect))
        };
        EffectsIssues {
            conflicts: conflicts(&catalog, &assignments)
                .into_iter()
                .filter(|conflict| !stored_conflicts.iter().any(|old| same_pair(old, conflict)))
                .collect(),
            parameters: parameter_issues_in(&catalog, &assignments, self.theme_tokens())
                .into_iter()
                .filter(|issue| {
                    let place = |list| {
                        stored_value(list, &issue.effect, issue.surface.as_deref(), &issue.name)
                    };
                    place(&stored).is_none() || place(&stored) != place(&assignments)
                })
                .collect(),
        }
    }

    fn baseline_assignments(&self) -> Vec<Assignment> {
        self.baseline()
            .assignments
            .iter()
            .filter_map(Assignment::parse)
            .collect()
    }

    /// The problems of the saved assignments that the draft keeps as they are: a rejected value
    /// it did not change, an assignment it did not touch. What it fixes
    /// disappears at once, even before Save.
    pub fn stored_issues(&self) -> Vec<AssignmentIssue> {
        let stored = self.baseline_assignments();
        let drafted = self.assignments();
        self.baseline()
            .issues
            .iter()
            .filter_map(AssignmentIssue::parse)
            .filter(|issue| match &issue.parameter {
                Some(name) => {
                    let place =
                        |list| stored_value(list, &issue.effect, issue.surface.as_deref(), name);
                    place(&stored) == place(&drafted)
                }
                None => {
                    let find = |list: &[Assignment]| {
                        list.iter().find(|a| a.effect == issue.effect).cloned()
                    };
                    find(&stored) == find(&drafted)
                }
            })
            .collect()
    }

    /// Removes from the draft the rejected values that [`EffectsDraft::stored_issues`] reports for
    /// `effect_id`: the common or default value takes their place. `false` if there were none.
    pub fn clear_refused_values(&mut self, effect_id: &str) -> bool {
        let refused: Vec<(Option<String>, String)> = self
            .stored_issues()
            .into_iter()
            .filter(|issue| issue.effect == effect_id)
            .filter_map(|issue| Some((issue.surface, issue.parameter?)))
            .collect();
        let mut changed = false;
        for (surface, name) in refused {
            changed |= self.clear_parameter(effect_id, surface.as_deref(), &name);
        }
        changed
    }

    /// Applies `change` to the Effect's assignment, created if it does not exist. `false` if
    /// the Effect is not installed.
    fn edit_assignment(
        &mut self,
        effect_id: &str,
        change: impl FnOnce(&mut Assignment, &EffectInfo),
    ) -> bool {
        let catalog = self.catalog(None);
        let Some(effect) = catalog.effect(effect_id) else {
            return false;
        };
        let position = self.draft().assignments.iter().position(|value| {
            value.get("effect").and_then(Value::as_str) == Some(effect_id)
                && Assignment::parse(value).is_some()
        });
        let existing =
            position.and_then(|index| Assignment::parse(&self.draft().assignments[index]));
        let mut assignment =
            existing.unwrap_or_else(|| Assignment::new_inactive(effect, &catalog.surfaces));
        change(&mut assignment, effect);
        let baseline = self
            .baseline()
            .assignments
            .iter()
            .find(|value| value.get("effect").and_then(Value::as_str) == Some(effect_id))
            .cloned();
        // Enabled then disabled with no other setting: the Effect never had an assignment.
        let empty_and_off = !assignment.enabled
            && assignment.parameters.is_empty()
            && assignment.overrides.is_empty()
            && assignment.presentations.is_empty();
        let drop_it = empty_and_off && baseline.is_none();
        let written = assignment.to_value();
        self.edit(|content| match (position, drop_it) {
            (Some(index), true) => {
                content.assignments.remove(index);
            }
            (Some(index), false) => content.assignments[index] = written,
            (None, true) => {}
            (None, false) => content.assignments.push(written),
        });
        true
    }

    /// Enables or disables an Effect in the live draft: the preview is immediate,
    /// Save keeps, Discard returns to the saved state.
    pub fn set_effect_enabled(&mut self, effect_id: &str, enabled: bool) -> bool {
        self.edit_assignment(effect_id, |assignment, _| assignment.enabled = enabled)
    }

    /// "Reset settings" of an Effect: its common values and overrides are cleared and its
    /// scope goes back to the default one; it stays on or off. An Effect off with nothing left is
    /// then no longer customized: it leaves the composition at the next visit.
    pub fn reset_effect(&mut self, effect_id: &str) -> bool {
        let surfaces = self.catalog(None).surfaces;
        self.edit_assignment(effect_id, |assignment, effect| {
            assignment.scope = Assignment::new_inactive(effect, &surfaces).scope;
            assignment.presentations.clear();
            assignment.parameters.clear();
            assignment.overrides.clear();
        })
    }

    /// Changes the scope kind. The overrides are dropped, as in the old Settings editor: they
    /// targeted surfaces that are no longer necessarily targeted.
    pub fn set_scope_kind(&mut self, effect_id: &str, kind: ScopeKind) -> bool {
        let surfaces = self.catalog(None).surfaces;
        self.edit_assignment(effect_id, |assignment, effect| {
            if !effect.scope_options().contains(&kind) || assignment.scope.kind() == kind {
                return;
            }
            assignment.scope = match kind {
                ScopeKind::AllBars => Scope::AllBars,
                ScopeKind::AllDocks => Scope::AllDocks,
                ScopeKind::AllSurfaces => Scope::AllSurfaces,
                ScopeKind::AllNotificationPanels => Scope::AllNotificationPanels,
                ScopeKind::Presentations => {
                    Scope::Presentations(PresentationKind::ALL.into_iter().collect())
                }
                // Beside the popups, none chosen is "No Dock": Specific starts from them all.
                ScopeKind::Specific if effect.pairs_presentations() => Scope::Surfaces(
                    surfaces
                        .iter()
                        .filter(|surface| effect.targets.contains(&surface.kind))
                        .map(|surface| surface.id.clone())
                        .collect(),
                ),
                // Never offered: the `Applies to` of each kind writes it (`set_kind_scope`).
                ScopeKind::Specific | ScopeKind::PerKind => Scope::Surfaces(BTreeSet::new()),
            };
            assignment.overrides.clear();
        })
    }

    /// "No Dock": gives an Effect that [`EffectInfo::pairs_presentations`] no Bar and no Dock, so
    /// that it applies to its popups alone. Nothing for any other Effect, whose scope may not be
    /// empty.
    pub fn set_scope_none(&mut self, effect_id: &str) -> bool {
        self.edit_assignment(effect_id, |assignment, effect| {
            if effect.pairs_presentations() {
                assignment.scope = Scope::Surfaces(BTreeSet::new());
                assignment.overrides.clear();
            }
        })
    }

    /// The `Applies to` of one kind, Bars or Docks, of an Effect that
    /// [`EffectInfo::chooses_kinds_apart`]: the other kind keeps what it had. `Specific`
    /// starts from every instance of the kind, so that it is told from `None`. An instance of the
    /// kind left out loses its own settings. Nothing for any other Effect.
    pub fn set_kind_scope(&mut self, effect_id: &str, kind: Target, choice: KindChoice) -> bool {
        let surfaces = self.catalog(None).surfaces;
        self.edit_assignment(effect_id, |assignment, effect| {
            if !effect.chooses_kinds_apart() || !kind.is_desktop_bar_or_dock() {
                return;
            }
            let current = assignment.scope.of_kind(kind, &surfaces);
            if current.choice() == choice {
                return;
            }
            let chosen = match choice {
                KindChoice::All => KindScope::All,
                KindChoice::None => KindScope::None,
                KindChoice::Specific => KindScope::of(
                    surfaces
                        .iter()
                        .filter(|surface| surface.kind == kind)
                        .map(|surface| surface.id.clone())
                        .collect(),
                ),
            };
            let other = if kind == Target::Bar {
                Target::Dock
            } else {
                Target::Bar
            };
            let kept = assignment.scope.of_kind(other, &surfaces);
            assignment.scope = if kind == Target::Bar {
                scope_of_kinds(&kept, &chosen)
            } else {
                scope_of_kinds(&chosen, &kept)
            };
            let reached = |id: &str| match &chosen {
                KindScope::All => true,
                KindScope::Specific(ids) => ids.contains(id),
                KindScope::None => false,
            };
            assignment.overrides.retain(|surface, _| {
                surfaces
                    .iter()
                    .find(|known| known.id == *surface)
                    .is_none_or(|known| known.kind != kind || reached(surface))
            });
        })
    }

    /// Adds or removes an instance from the "chosen instances" scope. Removing an instance
    /// removes its override.
    pub fn set_scope_surface(&mut self, effect_id: &str, surface_id: &str, included: bool) -> bool {
        let surfaces = self.catalog(None).surfaces;
        self.edit_assignment(effect_id, |assignment, effect| {
            let ids = match &mut assignment.scope {
                Scope::Surfaces(ids) | Scope::PerKind { ids, .. } => ids,
                _ => return,
            };
            if included {
                ids.insert(surface_id.to_owned());
            } else {
                ids.remove(surface_id);
                assignment.overrides.remove(surface_id);
            }
            // Said again in the plainest words: the last Bar unticked beside every Dock is
            // `all_docks` again.
            if effect.chooses_kinds_apart() {
                assignment.scope = scope_of_kinds(
                    &assignment.scope.of_kind(Target::Dock, &surfaces),
                    &assignment.scope.of_kind(Target::Bar, &surfaces),
                );
            }
        })
    }

    /// Adds or removes a Presentation (Flyout, Panel, Overlay) from the `presentations` scope, or
    /// from the popups an Effect names beside its scope of Bars and Docks. None at all is a valid
    /// choice: the Effect then applies to no popup. Nothing is taken from another Effect: Liquid
    /// makes a popup's material liquid (zone `surfaces.body`) while Popup motion still opens and
    /// closes it.
    pub fn set_scope_presentation(
        &mut self,
        effect_id: &str,
        kind: PresentationKind,
        included: bool,
    ) -> bool {
        self.edit_assignment(effect_id, |assignment, effect| {
            let kinds = match &mut assignment.scope {
                Scope::Presentations(kinds) => kinds,
                _ if effect.pairs_presentations() => &mut assignment.presentations,
                _ => return,
            };
            if included {
                kinds.insert(kind);
            } else {
                kinds.remove(&kind);
            }
        })
    }

    /// Writes a parameter, common (`surface = None`) or of an overridden surface.
    pub fn set_parameter(
        &mut self,
        effect_id: &str,
        surface: Option<&str>,
        name: &str,
        value: Value,
    ) -> bool {
        self.edit_assignment(effect_id, |assignment, effect| {
            if effect.param(name).is_none() {
                return;
            }
            let companions = preset_companions(&effect.id, name, &value);
            match surface {
                Some(surface) => {
                    assignment
                        .overrides
                        .entry(surface.to_owned())
                        .or_default()
                        .parameters
                        .insert(name.to_owned(), value);
                }
                None => {
                    assignment.parameters.insert(name.to_owned(), value);
                }
            }
            write_companions(assignment, effect, surface, companions);
        })
    }

    /// The gesture of a card of a closed choice: `picked` is written, unless it is the value the
    /// row inherits (`inherited`), which is then no value written. Either way the settings that go
    /// with the choice (the physics of a preset) take its own values: coming back to the default
    /// preset must not leave the values of the one that was chosen before.
    pub fn pick_choice(
        &mut self,
        effect_id: &str,
        surface: Option<&str>,
        name: &str,
        picked: Value,
        inherited: &Value,
    ) -> bool {
        if &picked != inherited {
            return self.set_parameter(effect_id, surface, name, picked);
        }
        self.edit_assignment(effect_id, |assignment, effect| {
            match surface {
                Some(surface) => {
                    if let Some(override_) = assignment.overrides.get_mut(surface) {
                        override_.parameters.remove(name);
                    }
                }
                None => {
                    assignment.parameters.remove(name);
                }
            }
            let companions = preset_companions(&effect.id, name, &picked);
            write_companions(assignment, effect, surface, companions);
        })
    }

    /// Removes the value written at this level: the parameter takes the common value (for a
    /// surface) or the Effect default again.
    pub fn clear_parameter(&mut self, effect_id: &str, surface: Option<&str>, name: &str) -> bool {
        self.edit_assignment(effect_id, |assignment, _| match surface {
            Some(surface) => {
                if let Some(override_) = assignment.overrides.get_mut(surface) {
                    override_.parameters.remove(name);
                }
            }
            None => {
                assignment.parameters.remove(name);
            }
        })
    }

    /// The value the saved assignment writes at this level (common or a surface), `None` when the
    /// level inherits there or the Effect has no saved assignment: what « ↶ Undo unsaved change »
    /// brings a parameter row back to.
    pub fn saved_parameter(
        &self,
        effect_id: &str,
        surface: Option<&str>,
        name: &str,
    ) -> Option<Value> {
        self.baseline()
            .assignments
            .iter()
            .filter_map(Assignment::parse)
            .find(|assignment| assignment.effect == effect_id)?
            .written(surface, name)
            .cloned()
    }

    /// « ↶ Undo unsaved change »: the parameter takes back the value Save last stored at this level,
    /// or inherits again when nothing was stored there.
    pub fn undo_parameter(&mut self, effect_id: &str, surface: Option<&str>, name: &str) -> bool {
        match self.saved_parameter(effect_id, surface, name) {
            Some(saved) => self.set_parameter(effect_id, surface, name, saved),
            None => self.clear_parameter(effect_id, surface, name),
        }
    }

    /// Creates or removes the override of a surface (the "Dock override" toggle).
    pub fn set_override(&mut self, effect_id: &str, surface: &str, active: bool) -> bool {
        self.edit_assignment(effect_id, |assignment, _| {
            if active {
                assignment.overrides.entry(surface.to_owned()).or_default();
            } else {
                assignment.overrides.remove(surface);
            }
        })
    }

    /// Enables, disables, or returns to the common activation (`None`) the Effect on an overridden
    /// surface.
    pub fn set_override_enabled(
        &mut self,
        effect_id: &str,
        surface: &str,
        enabled: Option<bool>,
    ) -> bool {
        self.edit_assignment(effect_id, |assignment, _| {
            if let Some(override_) = assignment.overrides.get_mut(surface) {
                override_.enabled = enabled;
            }
        })
    }
}

/// What [`crate::state::SettingsModel::effects_catalog`] last read, and from what.
#[derive(Debug)]
struct Memo {
    registry: u64,
    effects: Vec<Value>,
    surfaces: Vec<Value>,
    catalog: Arc<Catalog>,
}

/// The Effects catalog kept between two reads; a copy of the model starts without it.
#[derive(Debug, Default)]
pub struct CatalogMemo(std::cell::RefCell<Option<Memo>>);

impl Clone for CatalogMemo {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl crate::state::SettingsModel {
    /// The Effects catalog of the draft, with the labels of the `effects.<id>.*` registry
    /// fragment received from the core.
    ///
    /// Read once and kept as long as the installed Effects, the surfaces and the registry stay
    /// the same: a page of Settings asks for it dozens of times per frame, and reading
    /// it is the bulk of what drawing a page of an Effect costs.
    pub fn effects_catalog(&self) -> Arc<Catalog> {
        let content = self.effects().draft();
        let serial = self.registry_serial();
        let mut memo = self.catalog_memo.0.borrow_mut();
        if let Some(kept) = memo.as_ref().filter(|kept| {
            kept.registry == serial
                && kept.effects == content.effects
                && kept.surfaces == content.surfaces
        }) {
            return kept.catalog.clone();
        }
        let catalog = Arc::new(self.read_effects_catalog());
        *memo = Some(Memo {
            registry: serial,
            effects: content.effects.clone(),
            surfaces: content.surfaces.clone(),
            catalog: catalog.clone(),
        });
        catalog
    }

    fn read_effects_catalog(&self) -> Catalog {
        let mut catalog = self.effects().catalog(Some(self.registry()));
        // The settings of an Effect the Theme carries are keys of the Theme: a parameter
        // the registry has no key for has nowhere to be written and nothing reads it
        // (`source_opacity` of the systray drag). Its page shows no row for it.
        for effect in &mut catalog.effects {
            if let Some(node) = self.theme_effect_node(&effect.id) {
                effect.params.retain(|spec| {
                    self.registry()
                        .param(&crate::theme_effects::theme_key(&node, &spec.name))
                        .is_some()
                });
            }
        }
        catalog
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_package_of_an_older_format_is_set_aside_in_a_plain_sentence() {
        let old = json!({ "id": "old-trail", "deletable": true,
            "reason": "legacy CSS Effects are no longer supported; this package needs format 3 `[values]`" });
        let effect = InvalidEffect::parse(&old).expect("parsed");
        assert_eq!(effect.reason, LEGACY_FORMAT_TEXT);
        assert!(!effect.reason.contains('`'));
        let other = json!({ "id": "broken", "reason": "effect.toml is missing" });
        assert_eq!(
            InvalidEffect::parse(&other).expect("parsed").reason,
            "effect.toml is missing"
        );
    }

    #[test]
    fn the_catalog_is_read_once_and_again_when_the_installed_effects_change() {
        let mut model = crate::state::SettingsModel::default();
        model.adopt_effects(&json!({
            "available": true, "revision": "r", "effects": [magnification()],
            "assignments": [], "surfaces": [{ "id": "dock", "kind": "dock" }],
        }));
        let first = model.effects_catalog();
        assert_eq!(first.effects.len(), 1);
        assert!(
            Arc::ptr_eq(&first, &model.effects_catalog()),
            "nothing changed: the same catalog"
        );
        // An edit of a setting leaves the installed Effects as they are.
        model.effects_mut().set_parameter(
            "gloof-dock-magnification",
            None,
            "magnification",
            json!(1.5),
        );
        assert!(Arc::ptr_eq(&first, &model.effects_catalog()));
        // Other installed Effects, other surfaces: read again.
        model.adopt_effects(&json!({
            "available": true, "revision": "r2", "effects": [magnification(), response()],
            "assignments": [], "surfaces": [],
        }));
        let second = model.effects_catalog();
        assert_eq!(second.effects.len(), 2);
        assert!(second.surfaces.is_empty());
        // A copy of the model reads its own.
        let copy = model.clone();
        assert_eq!(*copy.effects_catalog(), *second);
    }

    fn magnification() -> Value {
        json!({
            "id": "gloof-dock-magnification", "name": "Dock magnification", "version": "1.0.0",
            "targets": ["dock"], "zones": ["dock.icon.transform"],
            "parameters": {
                "magnification": { "kind": "number", "default": 2.0, "min": 1.0, "max": 3.0, "step": 0.05 },
                "influence": { "kind": "length", "default": "100px", "min": 20.0, "max": 240.0, "step": 5.0 }
            },
            "protected": true, "deletable": false
        })
    }

    fn systray() -> Value {
        json!({
            "id": "gloof-systray-organic-drag", "name": "Bar systray drag motion", "version": "1.2.0",
            "targets": ["bar", "dock"], "zones": ["module.systray.drag"],
            "module_hooks": ["systray.drag"],
            "parameters": {
                "ghost_background": { "kind": "color", "default": "var(--chip, rgba(255,255,255,.055))" },
                "pickup_scale": { "kind": "number", "default": 1.22, "min": 1.0, "max": 1.6, "step": 0.01 },
                "snap": { "kind": "boolean", "default": false }
            }
        })
    }

    fn liquid() -> Value {
        json!({
            "id": "gloof-liquid", "name": "Liquid", "version": "1.0.0",
            "targets": ["dock"], "zones": ["dock.icon.float"],
            "parameters": {
                "character": { "kind": "choice", "default": "water",
                    "values": ["water", "honey", "mercury"] },
                "amount": { "kind": "number", "default": 1.0, "min": 0.0, "max": 8.0, "step": 0.05 },
                "stiffness": { "kind": "number", "default": 280.0, "min": 20.0, "max": 6000.0, "step": 10.0 },
                "wave_speed": { "kind": "number", "default": 380.0, "min": 50.0, "max": 1200.0, "step": 10.0 },
                "damping": { "kind": "number", "default": 7.0, "min": 1.0, "max": 60.0, "step": 1.0 },
                "viscosity": { "kind": "number", "default": 300.0, "min": 0.0, "max": 3000.0, "step": 25.0 }
            }
        })
    }

    #[test]
    fn choosing_a_character_writes_its_physics_and_the_physics_stays_editable() {
        let mut draft = EffectsDraft::adopt(&json!({
            "available": true, "revision": "sha256:effects",
            "effects": [liquid()], "assignments": [],
            "surfaces": [{ "id": "dock", "kind": "dock" }]
        }));
        let id = LIQUID;
        draft.set_effect_enabled(id, true);
        let written = |draft: &EffectsDraft, name: &str| {
            draft
                .assignment(id)
                .and_then(|a| a.parameters.get(name).cloned())
        };
        // Honey: the four settings are its own, the amount is untouched.
        assert!(draft.set_parameter(id, None, "character", json!("honey")));
        assert_eq!(written(&draft, "character"), Some(json!("honey")));
        assert_eq!(written(&draft, "stiffness"), Some(json!(120.)));
        assert_eq!(written(&draft, "wave_speed"), Some(json!(200.)));
        assert_eq!(written(&draft, "damping"), Some(json!(30.)));
        assert_eq!(written(&draft, "viscosity"), Some(json!(1500.)));
        assert_eq!(written(&draft, "amount"), None);
        // Editing one of them keeps the character.
        assert!(draft.set_parameter(id, None, "stiffness", json!(500.)));
        assert_eq!(written(&draft, "character"), Some(json!("honey")));
        assert_eq!(written(&draft, "stiffness"), Some(json!(500.)));
        assert_eq!(written(&draft, "damping"), Some(json!(30.)));
        // Back to Water: its values are the Effect's own, so nothing of them stays written.
        assert!(draft.set_parameter(id, None, "character", json!("water")));
        for name in ["stiffness", "wave_speed", "damping", "viscosity"] {
            assert_eq!(written(&draft, name), None, "{name}");
        }
        // An override writes the whole preset at its own level, whatever the common level says.
        assert!(draft.set_parameter(id, Some("dock"), "character", json!("mercury")));
        let override_ = &draft.assignment(id).unwrap().overrides["dock"].parameters;
        assert_eq!(override_.get("stiffness"), Some(&json!(2400.)));
        assert_eq!(override_.get("wave_speed"), Some(&json!(800.)));
        // Any other choice of any other Effect writes only itself.
        assert!(
            preset_companions("gloof-dock-app-response", "character", &json!("honey")).is_empty()
        );
        assert!(preset_companions(id, "amount", &json!(2.)).is_empty());
        assert!(preset_companions(id, "character", &json!("oil")).is_empty());
    }

    #[test]
    fn picking_a_preset_card_always_sets_its_physics_even_the_default_one() {
        let mut draft = EffectsDraft::adopt(&json!({
            "available": true, "revision": "sha256:effects",
            "effects": [liquid()], "assignments": [],
            "surfaces": [{ "id": "dock", "kind": "dock" }]
        }));
        let id = LIQUID;
        draft.set_effect_enabled(id, true);
        let water = json!("water");
        let physics = |draft: &EffectsDraft, surface: Option<&str>| -> Vec<Option<Value>> {
            let catalog = draft.catalog(None);
            let effect = catalog.effect(id).unwrap();
            let assignment = draft.assignment(id).unwrap();
            ["stiffness", "wave_speed", "damping", "viscosity"]
                .iter()
                .map(|name| Some(assignment.value_of(surface, effect.param(name).unwrap())))
                .collect()
        };
        let water_physics = [280., 380., 7., 300.].map(|value| Some(json!(value)));
        // Honey, then the default card (Water): the four values are Water's again.
        assert!(draft.pick_choice(id, None, "character", json!("honey"), &water));
        assert_ne!(physics(&draft, None), water_physics);
        assert!(draft.pick_choice(id, None, "character", water.clone(), &water));
        assert_eq!(physics(&draft, None), water_physics);
        let assignment = draft.assignment(id).unwrap();
        assert_eq!(
            assignment.parameters.get("character"),
            None,
            "inherits again"
        );
        assert!(!assignment.parameters.contains_key("stiffness"));
        // The same after the physics was edited by hand.
        assert!(draft.pick_choice(id, None, "character", json!("mercury"), &water));
        assert!(draft.set_parameter(id, None, "damping", json!(20.)));
        assert!(draft.pick_choice(id, None, "character", water.clone(), &water));
        assert_eq!(physics(&draft, None), water_physics);
        // On an override, the card of the common value writes that preset's physics there.
        assert!(draft.set_parameter(id, None, "character", json!("honey")));
        assert!(draft.pick_choice(
            id,
            Some("dock"),
            "character",
            json!("mercury"),
            &json!("honey")
        ));
        assert!(draft.pick_choice(
            id,
            Some("dock"),
            "character",
            json!("honey"),
            &json!("honey")
        ));
        assert_eq!(
            physics(&draft, Some("dock")),
            [120., 200., 30., 1500.].map(|value| Some(json!(value)))
        );
    }

    #[test]
    fn a_preset_applies_only_while_the_physics_are_its_own() {
        let mut draft = EffectsDraft::adopt(&json!({
            "available": true, "revision": "sha256:effects",
            "effects": [liquid()], "assignments": [],
            "surfaces": [{ "id": "dock", "kind": "dock" }]
        }));
        let id = LIQUID;
        draft.set_effect_enabled(id, true);
        let applies = |draft: &EffectsDraft| {
            let catalog = draft.catalog(None);
            preset_applies(
                catalog.effect(id).unwrap(),
                &draft.assignment(id).unwrap(),
                None,
                "character",
            )
        };
        assert!(applies(&draft), "the defaults are Water's");
        draft.set_parameter(id, None, "character", json!("honey"));
        assert!(applies(&draft));
        draft.set_parameter(id, None, "stiffness", json!(500.));
        assert!(!applies(&draft), "an edited physics is no preset");
        draft.set_parameter(id, None, "stiffness", json!(120.));
        assert!(applies(&draft), "back to the preset's value");
        draft.set_parameter(id, None, "amount", json!(6.));
        assert!(applies(&draft), "the amount is no part of a preset");
    }

    #[test]
    fn the_presets_written_are_the_ones_the_dock_reads_and_are_within_the_bounds() {
        use loof_style::fluid::{SurfaceParams, bounds};
        for (word, character) in [
            ("water", loof_style::DockLiquid::Water),
            ("honey", loof_style::DockLiquid::Honey),
            ("mercury", loof_style::DockLiquid::Mercury),
        ] {
            let companions = preset_companions(LIQUID, "character", &json!(word));
            let get = |name: &str| {
                companions
                    .iter()
                    .find(|(key, _)| *key == name)
                    .unwrap()
                    .1
                    .as_f64()
                    .unwrap() as f32
            };
            let preset = SurfaceParams::of(character);
            assert_eq!(get("stiffness"), preset.stiffness);
            assert_eq!(get("wave_speed"), preset.wave_speed());
            assert_eq!(get("damping"), preset.damping);
            assert_eq!(get("viscosity"), preset.smoothing);
            let (strength, width) = loof_style::liquid::preset_wake(character);
            assert_eq!(get("wake_strength"), strength);
            assert_eq!(get("wake_width"), width);
            assert!((0.0..=loof_style::liquid::WAKE_STRENGTH_MAX).contains(&strength));
            assert!(
                (loof_style::liquid::WAKE_WIDTH_MIN..=loof_style::liquid::WAKE_WIDTH_MAX)
                    .contains(&width)
            );
            for (name, (low, high)) in [
                ("stiffness", bounds::STIFFNESS),
                ("wave_speed", bounds::WAVE_SPEED),
                ("damping", bounds::DAMPING),
                ("viscosity", bounds::VISCOSITY),
            ] {
                assert!((low..=high).contains(&get(name)), "{word} {name}");
            }
        }
    }

    /// The number settings of the shipped Liquid manifest, read from its TOML: name, then each
    /// `key = number` of its table.
    fn shipped_liquid() -> Value {
        let manifest = include_str!("../../loof-core/assets/effects/gloof-liquid/effect.toml");
        let mut parameters = serde_json::Map::new();
        parameters.insert(
            "character".into(),
            json!({ "kind": "choice", "default": "water", "values": ["water", "honey", "mercury"] }),
        );
        let mut current: Option<String> = None;
        for line in manifest.lines().map(str::trim) {
            if let Some(name) = line
                .strip_prefix("[parameters.")
                .and_then(|rest| rest.strip_suffix(']'))
            {
                current = (name != "character").then(|| name.to_owned());
                continue;
            }
            if line.starts_with('[') {
                current = None;
            }
            let Some(name) = &current else { continue };
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let (key, value) = (key.trim(), value.trim());
            let entry = parameters
                .entry(name.clone())
                .or_insert_with(|| json!({ "kind": "number" }));
            if let Ok(number) = value.parse::<f64>() {
                entry[key] = json!(number);
            }
        }
        json!({
            "id": "gloof-liquid", "name": "Liquid", "version": "1.0.0",
            "targets": ["dock"], "zones": ["dock.icon.float"], "parameters": parameters
        })
    }

    #[test]
    fn every_preset_passes_the_checks_of_the_settings_it_writes() {
        let draft = EffectsDraft::adopt(&json!({
            "available": true, "revision": "sha256:effects",
            "effects": [shipped_liquid()], "assignments": [],
            "surfaces": [{ "id": "dock", "kind": "dock" }]
        }));
        let catalog = draft.catalog(None);
        let effect = catalog.effect(LIQUID).unwrap();
        for word in ["water", "honey", "mercury"] {
            let companions = preset_companions(LIQUID, "character", &json!(word));
            assert_eq!(companions.len(), 6, "{word}");
            for (name, value) in companions {
                let spec = effect
                    .param(name)
                    .unwrap_or_else(|| panic!("{name} is shipped"));
                assert!(spec.step.is_some(), "{name} has a step to keep");
                assert_eq!(
                    parameter_issue(name, &value, Some(spec)),
                    None,
                    "{word} writes {name} = {value}"
                );
            }
        }
    }

    fn rival() -> Value {
        json!({
            "id": "rival", "name": "Rival", "version": "1.0.0",
            "targets": ["dock"], "zones": ["dock.icon.transform"], "parameters": {}
        })
    }

    fn panel() -> Value {
        json!({
            "id": "glass", "name": "Glass", "version": "1.0.0",
            "targets": ["notification_panel"], "zones": ["notification.material"], "parameters": {}
        })
    }

    fn draft() -> EffectsDraft {
        EffectsDraft::adopt(&json!({
            "available": true,
            "revision": "sha256:effects",
            "effects": [magnification(), systray(), rival(), panel()],
            "assignments": [],
            "surfaces": [
                { "id": "bar", "kind": "bar" },
                { "id": "dock", "kind": "dock" },
                { "id": "side-dock", "kind": "dock" }
            ]
        }))
    }

    fn catalog(draft: &EffectsDraft) -> Catalog {
        draft.catalog(None)
    }

    /// [`parameter_issue_in`] with the list of Theme tokens unknown.
    fn parameter_issue(name: &str, value: &Value, spec: Option<&ParamSpec>) -> Option<String> {
        parameter_issue_in(name, value, spec, None)
    }

    #[test]
    fn the_catalog_reads_manifests_surfaces_and_labels() {
        let draft = draft();
        let catalog = catalog(&draft);
        assert_eq!(catalog.effects.len(), 4);
        let magnification = catalog.effect("gloof-dock-magnification").unwrap();
        assert!(magnification.protected && !magnification.deletable);
        assert_eq!(magnification.targets, [Target::Dock]);
        assert_eq!(magnification.param("influence").unwrap().label, "Influence");
        assert_eq!(catalog.surfaces.len(), 3);
        let systray = catalog.effect("gloof-systray-organic-drag").unwrap();
        assert_eq!(systray.param("pickup_scale").unwrap().label, "Pickup scale");
    }

    #[test]
    fn registry_fragment_names_the_parameters_of_a_shipped_effect() {
        let registry = Registry::from_value(&json!({
            "params": [{ "id": "effects.dock-magnification.influence", "kind": "length",
                         "label": "Wave reach", "description": "How far the wave spreads.",
                         "document": "theme" }]
        }))
        .unwrap();
        let catalog = draft().catalog(Some(&registry));
        let influence = catalog
            .effect("gloof-dock-magnification")
            .unwrap()
            .param("influence")
            .unwrap()
            .clone();
        assert_eq!(influence.label, "Wave reach");
        assert_eq!(
            influence.description.as_deref(),
            Some("How far the wave spreads.")
        );
        assert_eq!(
            influence.registry_id.as_deref(),
            Some("effects.dock-magnification.influence")
        );
        // Without a fragment: the name in words, capitalized.
        let magnification = catalog
            .effect("gloof-dock-magnification")
            .unwrap()
            .param("magnification")
            .unwrap();
        assert_eq!(magnification.label, "Magnification");
        assert_eq!(magnification.registry_id, None);
        assert_eq!(
            registry_short_id("gloof-systray-organic-drag"),
            "systray-drag"
        );
        assert_eq!(registry_short_id("gloof-custom"), "custom");
        assert_eq!(registry_short_id("outline"), "outline");
    }

    #[test]
    fn parameter_kinds_map_to_registry_kinds_for_the_widget_table() {
        assert_eq!(ParamKind::Boolean.registry_kind(), "bool");
        assert_eq!(ParamKind::Color.registry_kind(), "color");
        for kind in [
            ParamKind::Length,
            ParamKind::Radius,
            ParamKind::Blur,
            ParamKind::BorderWidth,
        ] {
            assert_eq!(kind.registry_kind(), "length");
            assert!(kind.is_length() && !kind.is_number());
        }
        for kind in [
            ParamKind::Number,
            ParamKind::MaterialOpacity,
            ParamKind::BorderOpacity,
            ParamKind::ShadowOpacity,
        ] {
            assert_eq!(kind.registry_kind(), "number");
            assert!(kind.is_number() && !kind.is_length());
        }
        assert_eq!(ParamKind::from_wire("hologram"), None);
    }

    #[test]
    fn enabling_an_effect_creates_an_assignment_with_the_scope_its_targets_imply() {
        let mut draft = draft();
        assert!(draft.set_effect_enabled("gloof-dock-magnification", true));
        assert!(draft.is_dirty());
        let assignment = draft.assignment("gloof-dock-magnification").unwrap();
        assert!(assignment.enabled);
        assert_eq!(assignment.scope, Scope::AllDocks);
        assert!(draft.set_effect_enabled("gloof-systray-organic-drag", true));
        assert_eq!(
            draft
                .assignment("gloof-systray-organic-drag")
                .unwrap()
                .scope,
            Scope::AllSurfaces
        );
        assert!(draft.set_effect_enabled("glass", true));
        assert_eq!(
            draft.assignment("glass").unwrap().scope,
            Scope::AllNotificationPanels
        );
        assert!(!draft.set_effect_enabled("missing", true), "unknown Effect");
    }

    #[test]
    fn an_effect_with_mixed_targets_starts_on_the_matching_surfaces() {
        let effect = EffectInfo {
            targets: vec![Target::Dock, Target::NotificationPanel],
            ..EffectInfo::parse(&magnification(), None).unwrap()
        };
        let surfaces = vec![
            SurfaceInfo {
                id: "dock".into(),
                kind: Target::Dock,
            },
            SurfaceInfo {
                id: "bar".into(),
                kind: Target::Bar,
            },
        ];
        assert_eq!(
            Assignment::new_inactive(&effect, &surfaces).scope,
            Scope::Surfaces(BTreeSet::from(["dock".to_owned()]))
        );
    }

    #[test]
    fn enabling_then_disabling_an_effect_leaves_no_change() {
        let mut draft = draft();
        draft.set_effect_enabled("gloof-dock-magnification", true);
        assert!(draft.is_dirty());
        draft.set_effect_enabled("gloof-dock-magnification", false);
        assert!(
            !draft.is_dirty(),
            "a never-saved, inactive, empty assignment is dropped"
        );
        assert!(draft.assignment("gloof-dock-magnification").is_none());
    }

    #[test]
    fn reset_settings_clears_values_overrides_and_scope_but_keeps_the_switch() {
        let mut draft = draft();
        let id = "gloof-dock-magnification";
        draft.set_effect_enabled(id, true);
        draft.set_parameter(id, None, "magnification", json!(2.5));
        draft.set_scope_kind(id, ScopeKind::Specific);
        assert!(draft.reset_effect(id));
        let assignment = draft.assignment(id).unwrap();
        assert!(assignment.enabled, "Reset settings does not turn it off");
        assert!(assignment.parameters.is_empty() && assignment.overrides.is_empty());
        assert_eq!(
            assignment.scope,
            Scope::AllDocks,
            "the default scope of a Dock Effect"
        );
        assert!(!draft.reset_effect("missing"), "unknown Effect");
    }

    #[test]
    fn toggling_a_saved_effect_back_to_its_saved_state_is_clean() {
        let mut draft = EffectsDraft::adopt(&json!({
            "available": true, "revision": "r",
            "effects": [magnification()],
            "assignments": [{ "effect": "gloof-dock-magnification", "enabled": true,
                              "scope": { "kind": "all_docks" }, "parameters": { "magnification": 2.5 } }],
            "surfaces": [{ "id": "dock", "kind": "dock" }]
        }));
        assert!(!draft.is_dirty());
        draft.set_effect_enabled("gloof-dock-magnification", false);
        assert!(draft.is_dirty());
        assert_eq!(
            draft
                .assignment("gloof-dock-magnification")
                .unwrap()
                .parameters["magnification"],
            json!(2.5),
            "disabling keeps the saved values"
        );
        draft.set_effect_enabled("gloof-dock-magnification", true);
        assert!(
            !draft.is_dirty(),
            "back to the saved assignment, byte for byte"
        );
    }

    #[test]
    fn parameters_are_written_at_their_level_and_cleared_back_to_the_default() {
        let mut draft = draft();
        let id = "gloof-dock-magnification";
        draft.set_effect_enabled(id, true);
        draft.set_parameter(id, None, "magnification", json!(2.5));
        assert_eq!(
            draft.assignment(id).unwrap().parameters["magnification"],
            json!(2.5)
        );
        draft.set_parameter(id, None, "undeclared", json!(1));
        assert!(
            !draft
                .assignment(id)
                .unwrap()
                .parameters
                .contains_key("undeclared"),
            "a parameter the Effect does not declare is not written"
        );
        draft.set_override(id, "dock", true);
        draft.set_parameter(id, Some("dock"), "influence", json!("120px"));
        let assignment = draft.assignment(id).unwrap();
        let catalog = catalog(&draft);
        let effect = catalog.effect(id).unwrap();
        assert_eq!(
            assignment.value_of(Some("dock"), effect.param("influence").unwrap()),
            json!("120px")
        );
        assert_eq!(
            assignment.value_of(Some("side-dock"), effect.param("influence").unwrap()),
            json!("100px"),
            "default"
        );
        assert_eq!(
            assignment.value_of(Some("dock"), effect.param("magnification").unwrap()),
            json!(2.5),
            "common value"
        );
        assert!(assignment.has_value(Some("dock"), "influence"));
        assert!(!assignment.has_value(None, "influence"));
        draft.clear_parameter(id, Some("dock"), "influence");
        draft.clear_parameter(id, None, "magnification");
        let assignment = draft.assignment(id).unwrap();
        assert!(assignment.parameters.is_empty());
        assert!(assignment.overrides["dock"].parameters.is_empty());
    }

    #[test]
    fn changing_the_scope_drops_the_overrides_and_removing_a_surface_drops_its_own() {
        let mut draft = draft();
        let id = "gloof-systray-organic-drag";
        draft.set_effect_enabled(id, true);
        draft.set_scope_kind(id, ScopeKind::Specific);
        draft.set_scope_surface(id, "bar", true);
        draft.set_scope_surface(id, "dock", true);
        draft.set_override(id, "bar", true);
        draft.set_override(id, "dock", true);
        assert_eq!(
            draft.assignment(id).unwrap().scope,
            Scope::Surfaces(BTreeSet::from(["bar".to_owned(), "dock".to_owned()]))
        );
        draft.set_scope_surface(id, "bar", false);
        let assignment = draft.assignment(id).unwrap();
        assert!(!assignment.overrides.contains_key("bar"));
        assert!(assignment.overrides.contains_key("dock"));
        draft.set_scope_kind(id, ScopeKind::AllBars);
        let assignment = draft.assignment(id).unwrap();
        assert_eq!(assignment.scope, Scope::AllBars);
        assert!(assignment.overrides.is_empty());
        // A scope the Effect does not offer is rejected with no effect.
        draft.set_scope_kind(id, ScopeKind::AllNotificationPanels);
        assert_eq!(draft.assignment(id).unwrap().scope, Scope::AllBars);
    }

    #[test]
    fn scope_options_follow_the_targets_and_never_call_a_bar_or_dock_a_surface() {
        let draft = draft();
        let catalog = catalog(&draft);
        let dock = catalog.effect("gloof-dock-magnification").unwrap();
        assert_eq!(
            dock.scope_options(),
            [ScopeKind::AllDocks, ScopeKind::Specific]
        );
        assert_eq!(
            dock.scope_label(ScopeKind::Specific),
            "Specific Bars and Docks"
        );
        let both = catalog.effect("gloof-systray-organic-drag").unwrap();
        assert_eq!(
            both.scope_options(),
            [
                ScopeKind::AllBars,
                ScopeKind::AllDocks,
                ScopeKind::AllSurfaces,
                ScopeKind::Specific
            ]
        );
        assert_eq!(
            both.scope_label(ScopeKind::AllBars),
            "All Bars · matching Modules"
        );
        assert_eq!(
            both.scope_label(ScopeKind::AllSurfaces),
            "All Bars and Docks"
        );
        let glass = catalog.effect("glass").unwrap();
        assert_eq!(glass.scope_options(), [ScopeKind::AllNotificationPanels]);
        assert!(!glass.targets_bar_or_dock() && glass.targets_popups());
        for label in [
            both.scope_label(ScopeKind::AllSurfaces),
            both.scope_label(ScopeKind::AllBars),
            dock.scope_label(ScopeKind::AllDocks),
            dock.scope_label(ScopeKind::Specific),
        ] {
            assert!(!label.to_lowercase().contains("surface"), "{label}");
        }
    }

    #[test]
    fn the_surfaces_that_receive_an_effect_follow_its_scope() {
        let mut draft = draft();
        let id = "gloof-systray-organic-drag";
        draft.set_effect_enabled(id, true);
        let catalog = catalog(&draft);
        let effect = catalog.effect(id).unwrap();
        let ids = |scope: Scope| -> Vec<String> {
            let mut assignment = draft.assignment(id).unwrap();
            assignment.scope = scope;
            catalog
                .effect_surfaces(effect, &assignment)
                .into_iter()
                .map(|surface| surface.id)
                .collect()
        };
        assert_eq!(ids(Scope::AllBars), ["bar"]);
        assert_eq!(ids(Scope::AllDocks), ["dock", "side-dock"]);
        assert_eq!(ids(Scope::AllSurfaces), ["bar", "dock", "side-dock"]);
        assert_eq!(
            ids(Scope::Surfaces(BTreeSet::from([
                "side-dock".to_owned(),
                "gone".to_owned()
            ]))),
            ["side-dock"]
        );
        assert!(
            ids(Scope::AllNotificationPanels).is_empty(),
            "this Effect has no panel target"
        );
        let glass = catalog.effect("glass").unwrap();
        let mut assignment = Assignment::new_inactive(glass, &catalog.surfaces);
        assignment.enabled = true;
        let surfaces = catalog.effect_surfaces(glass, &assignment);
        assert_eq!(surfaces.len(), 1);
        assert!(surfaces[0].virtual_surface);
    }

    #[test]
    fn the_state_tells_applied_from_enabled_without_surface_and_inactive() {
        let mut draft = draft();
        let id = "gloof-dock-magnification";
        let catalog = catalog(&draft);
        let effect = catalog.effect(id).unwrap();
        assert_eq!(catalog.state(effect, None), EffectState::Inactive);
        draft.set_effect_enabled(id, true);
        assert_eq!(
            catalog.state(effect, draft.assignment(id).as_ref()),
            EffectState::Applied { surfaces: 2 }
        );
        draft.set_scope_kind(id, ScopeKind::Specific);
        assert_eq!(
            catalog.state(effect, draft.assignment(id).as_ref()),
            EffectState::EnabledWithoutSurface
        );
        draft.set_effect_enabled(id, false);
        assert_eq!(
            catalog.state(effect, draft.assignment(id).as_ref()),
            EffectState::Inactive
        );
        assert!(EffectState::Applied { surfaces: 1 }.is_applied());
    }

    // settings.js `effectConflicts`: two active Effects on the same zone and the same surface.
    #[test]
    fn two_active_effects_owning_a_zone_on_the_same_dock_conflict() {
        let mut draft = draft();
        draft.set_effect_enabled("gloof-dock-magnification", true);
        assert!(draft.issues().messages().is_empty());
        draft.set_effect_enabled("rival", true);
        let issues = draft.issues();
        let names: Vec<(&str, &str, &str, &str)> = issues
            .conflicts
            .iter()
            .map(|conflict| {
                (
                    conflict.surface.as_str(),
                    conflict.zone.as_str(),
                    conflict.first_effect.as_str(),
                    conflict.second_effect.as_str(),
                )
            })
            .collect();
        assert_eq!(
            names,
            [
                (
                    "dock",
                    "dock.icon.transform",
                    "gloof-dock-magnification",
                    "rival"
                ),
                (
                    "side-dock",
                    "dock.icon.transform",
                    "gloof-dock-magnification",
                    "rival"
                ),
            ]
        );
        assert_eq!(
            issues.messages()[0],
            "gloof-dock-magnification and rival both own dock.icon.transform on dock."
        );
        assert_eq!(issues.messages().len(), 2);
    }

    #[test]
    fn a_per_surface_override_that_disables_an_effect_lifts_the_conflict_there() {
        let mut draft = draft();
        draft.set_effect_enabled("gloof-dock-magnification", true);
        draft.set_effect_enabled("rival", true);
        draft.set_override("rival", "dock", true);
        draft.set_override_enabled("rival", "dock", Some(false));
        let remaining: Vec<String> = draft
            .issues()
            .conflicts
            .into_iter()
            .map(|conflict| conflict.surface)
            .collect();
        assert_eq!(remaining, ["side-dock"]);
        draft.set_override_enabled("rival", "dock", None);
        assert_eq!(
            draft.issues().conflicts.len(),
            2,
            "the common setting applies again"
        );
    }

    #[test]
    fn a_disabled_effect_owns_no_zone() {
        let mut draft = draft();
        draft.set_effect_enabled("gloof-dock-magnification", true);
        draft.set_effect_enabled("rival", true);
        draft.set_effect_enabled("rival", false);
        assert!(draft.issues().messages().is_empty());
    }

    // settings.js `effectParameterIssue`.
    #[test]
    fn number_parameters_are_checked_against_bounds_and_step() {
        let spec = EffectInfo::parse(&magnification(), None)
            .unwrap()
            .param("magnification")
            .unwrap()
            .clone();
        let issue = |value: Value| parameter_issue("magnification", &value, Some(&spec));
        assert_eq!(issue(json!(2.5)), None);
        assert_eq!(issue(json!(1)), None, "the bound itself");
        assert_eq!(issue(json!(3)), None);
        assert_eq!(
            issue(json!(0.5)).unwrap(),
            "magnification must be between 1 and 3."
        );
        assert_eq!(
            issue(json!(3.5)).unwrap(),
            "magnification must be between 1 and 3."
        );
        assert_eq!(
            issue(json!(2.52)).unwrap(),
            "magnification must use increments of 0.05."
        );
        assert_eq!(
            issue(json!("")).unwrap(),
            "Enter a number for magnification."
        );
        assert_eq!(
            issue(json!("2")).unwrap(),
            "Enter a number for magnification."
        );
        assert_eq!(
            issue(Value::Null).unwrap(),
            "Enter a number for magnification."
        );
        assert_eq!(
            parameter_issue("lift_duration_ms", &json!(5), None).unwrap(),
            "lift duration ms is no longer declared by this Effect."
        );
        assert_eq!(
            issue(json!({ "x": 1 })).unwrap(),
            "magnification has an invalid Theme value."
        );
    }

    #[test]
    fn one_sided_bounds_have_their_own_wording() {
        let mut spec = EffectInfo::parse(&magnification(), None)
            .unwrap()
            .param("magnification")
            .unwrap()
            .clone();
        spec.step = None;
        spec.max = None;
        assert_eq!(
            parameter_issue("magnification", &json!(0), Some(&spec)).unwrap(),
            "magnification must be at least 1."
        );
        spec.min = None;
        spec.max = Some(3.);
        assert_eq!(
            parameter_issue("magnification", &json!(4), Some(&spec)).unwrap(),
            "magnification must be at most 3."
        );
    }

    #[test]
    fn length_parameters_must_use_px_and_stay_in_range() {
        let spec = EffectInfo::parse(&magnification(), None)
            .unwrap()
            .param("influence")
            .unwrap()
            .clone();
        let issue = |value: Value| parameter_issue("influence", &value, Some(&spec));
        assert_eq!(issue(json!("100px")), None);
        assert_eq!(issue(json!("20.0px")), None);
        assert_eq!(issue(json!("100")).unwrap(), "influence must use px.");
        assert_eq!(issue(json!("100em")).unwrap(), "influence must use px.");
        assert_eq!(
            issue(json!("10px")).unwrap(),
            "influence must be between 20 and 240."
        );
        assert_eq!(
            issue(json!("102px")).unwrap(),
            "influence must use increments of 5."
        );
        assert_eq!(
            issue(json!("1;0px")).unwrap(),
            "Enter a valid influence value."
        );
        assert_eq!(
            issue(json!("  ")).unwrap(),
            "Enter a valid influence value."
        );
        assert_eq!(
            issue(json!("9".repeat(129))).unwrap(),
            "Enter a valid influence value."
        );
        assert_eq!(issue(json!(100)).unwrap(), "Enter a valid influence value.");
    }

    #[test]
    fn boolean_and_color_parameters_and_theme_references() {
        let draft = draft();
        let catalog = catalog(&draft);
        let effect = catalog.effect("gloof-systray-organic-drag").unwrap();
        let snap = effect.param("snap");
        assert_eq!(parameter_issue("snap", &json!(true), snap), None);
        assert_eq!(
            parameter_issue("snap", &json!("yes"), snap).unwrap(),
            "snap must be enabled or disabled."
        );
        let color = effect.param("ghost_background");
        assert_eq!(
            parameter_issue("ghost_background", &json!("#336699"), color),
            None
        );
        assert_eq!(
            parameter_issue(
                "ghost_background",
                &json!("var(--primary-200, #dab9df)"),
                color
            ),
            None,
            "a Theme reference is kept, the core validates it"
        );
        assert_eq!(
            parameter_issue(
                "ghost_background",
                &json!({ "theme": "--primary-200" }),
                color
            ),
            None
        );
        assert_eq!(
            parameter_issue("ghost_background", &json!({ "color": 1 }), color).unwrap(),
            "ghost background has an invalid Theme value."
        );
        assert_eq!(
            theme_token_of(&json!("var(--chip, rgba(1,2,3,.5))")).as_deref(),
            Some("--chip")
        );
        assert_eq!(theme_token_of(&json!("#fff")), None);
        assert_eq!(
            css_var_token("var(--primary-200, #dab9df)"),
            Some(("--primary-200".into(), Some("#dab9df".into())))
        );
        assert_eq!(css_var_token("var(--ok)"), Some(("--ok".into(), None)));
        assert_eq!(css_var_token("var(oops)"), None);
    }

    #[test]
    fn invalid_values_block_the_save_and_the_preview_until_fixed() {
        use crate::save::SaveBlocker;
        let mut model = crate::SettingsModel::new();
        model.adopt_effects(&json!({
            "available": true, "revision": "r", "effects": [magnification()],
            "assignments": [], "surfaces": [{ "id": "dock", "kind": "dock" }]
        }));
        let id = "gloof-dock-magnification";
        model.effects_mut().set_effect_enabled(id, true);
        model
            .effects_mut()
            .set_parameter(id, None, "magnification", json!(9));
        assert_eq!(
            model.effects().local_issues(),
            ["Dock magnification: magnification must be between 1 and 3."]
        );
        assert!(
            model.effects_preview_params().is_none(),
            "no preview of an invalid draft"
        );
        let error = model.build_save(crate::SaveScope::All).unwrap_err();
        assert_eq!(
            error.blockers,
            [SaveBlocker::EffectsInvalid(vec![
                "Dock magnification: magnification must be between 1 and 3.".into()
            ])]
        );
        model
            .effects_mut()
            .set_parameter(id, None, "magnification", json!(2.5));
        assert!(model.effects().local_issues().is_empty());
        assert!(model.effects_preview_params().is_some());
        assert!(model.build_save(crate::SaveScope::All).is_ok());
    }

    /// What the core already stores and tolerates never blocks Save; only what the draft
    /// introduces does, and the stored problems are listed until the draft fixes them.
    #[test]
    fn stored_problems_are_shown_but_only_new_ones_block_the_save() {
        let id = "gloof-dock-magnification";
        let mut model = crate::SettingsModel::new();
        model.adopt_effects(&json!({
            "available": true, "revision": "r",
            "effects": [magnification(), rival(), systray()],
            "assignments": [
                { "effect": id, "enabled": true, "scope": { "kind": "all_docks" },
                  "parameters": { "magnification": 9, "gone": 1 } },
                { "effect": "rival", "enabled": true, "scope": { "kind": "all_docks" } },
                { "effect": "missing", "enabled": true, "scope": { "kind": "all_docks" } }
            ],
            "surfaces": [{ "id": "dock", "kind": "dock" }],
            "assignment_issues": [
                { "effect": id, "kind": "parameter", "parameter": "gone",
                  "message": "Effect `gloof-dock-magnification` has no parameter `gone`" },
                { "effect": id, "kind": "parameter", "parameter": "magnification",
                  "message": "parameter `magnification` is outside its bounds" },
                { "effect": "rival", "kind": "conflict", "surface": "dock",
                  "message": "Effects `gloof-dock-magnification` and `rival` both own `dock.icon.transform` on `dock`; `rival` is left out there" },
                { "effect": "missing", "kind": "missing",
                  "message": "assigned Effect `missing` is not installed; its assignment applies nowhere" }
            ]
        }));
        assert_eq!(model.effects().stored_issues().len(), 4);

        // An unrelated edit: the stored value and conflict stay, nothing blocks.
        model
            .effects_mut()
            .set_effect_enabled("gloof-systray-organic-drag", true);
        assert!(model.effects().is_dirty());
        assert!(
            model.effects().local_issues().is_empty(),
            "{:?}",
            model.effects().local_issues()
        );
        assert!(model.effects_preview_params().is_some());
        assert!(model.build_save(crate::SaveScope::All).is_ok());
        assert_eq!(model.effects().stored_issues().len(), 4);

        // Clearing the refused values fixes them: their stored issues disappear before Save.
        assert!(model.effects_mut().clear_refused_values(id));
        assert!(model.effects().local_issues().is_empty());
        let left: Vec<String> = model
            .effects()
            .stored_issues()
            .into_iter()
            .map(|issue| issue.kind)
            .collect();
        assert_eq!(left, ["conflict", "missing"]);
        assert!(!model.effects_mut().clear_refused_values(id));

        // A new refused value blocks, like before.
        model
            .effects_mut()
            .set_parameter(id, None, "magnification", json!(8));
        assert_eq!(
            model.effects().local_issues(),
            ["Dock magnification: magnification must be between 1 and 3."]
        );
    }

    #[test]
    fn issues_name_the_overridden_surface() {
        let mut draft = draft();
        let id = "gloof-dock-magnification";
        draft.set_effect_enabled(id, true);
        draft.set_override(id, "dock", true);
        draft.set_parameter(id, Some("dock"), "influence", json!("9px"));
        let issues = draft.issues();
        assert_eq!(issues.parameters.len(), 1);
        assert_eq!(issues.parameters[0].surface.as_deref(), Some("dock"));
        assert_eq!(
            issues.messages(),
            ["Dock magnification · dock: influence must be between 20 and 240."]
        );
    }

    #[test]
    fn numbers_are_normalized_to_bounds_and_step_and_lengths_keep_their_px() {
        let draft = draft();
        let catalog = catalog(&draft);
        let effect = catalog.effect("gloof-dock-magnification").unwrap();
        let scale = effect.param("magnification").unwrap();
        assert_eq!(scale.write_number(2.5), json!(2.5));
        assert_eq!(
            scale.write_number(2.5200000001),
            json!(2.5),
            "snapped to the step"
        );
        assert_eq!(scale.write_number(9.), json!(3), "clamped");
        assert_eq!(scale.write_number(0.), json!(1));
        assert_eq!(
            scale.write_number(f64::NAN),
            json!(1),
            "not a number: the minimum"
        );
        assert_eq!(
            scale.write_number(1.1500000000000001),
            json!(1.15),
            "no float noise"
        );
        let influence = effect.param("influence").unwrap();
        assert_eq!(influence.write_number(102.), json!("100px"));
        assert_eq!(influence.write_number(500.), json!("240px"));
        assert_eq!(influence.numeric_value(&json!("125px")), Some(125.));
        assert_eq!(influence.numeric_value(&json!(125)), Some(125.));
        assert_eq!(influence.numeric_value(&json!("")), None);
        assert_eq!(scale.decimals(), 2);
        assert_eq!(influence.decimals(), 0);
        assert_eq!(influence.unit(), "px");
        assert_eq!(scale.unit(), "");
        let share = ParamSpec {
            percent: true,
            ..scale.clone()
        };
        assert_eq!(share.unit(), "%");
        for name in ["duration", "attention_period", "lift_duration_ms"] {
            let time = ParamSpec {
                name: name.to_owned(),
                ..scale.clone()
            };
            assert_eq!(time.unit(), "ms", "{name}");
        }
        assert!(scale.has_bounded_range() && influence.has_bounded_range());
        let flag = ParamSpec {
            kind: ParamKind::Boolean,
            ..scale.clone()
        };
        assert!(!flag.has_bounded_range());
    }

    #[test]
    fn px_values_follow_the_registered_pattern() {
        assert_eq!(parse_px("12px"), Some(12.));
        assert_eq!(parse_px("-4.5px"), Some(-4.5));
        assert_eq!(parse_px(".5px"), Some(0.5));
        assert_eq!(parse_px("5.px"), Some(5.));
        assert_eq!(parse_px("px"), None);
        assert_eq!(parse_px("."), None);
        assert_eq!(parse_px(".px"), None);
        assert_eq!(parse_px("+5px"), None);
        assert_eq!(parse_px("5 px"), None);
        assert_eq!(parse_px("5%"), None);
        assert_eq!(parse_px("1e3px"), None);
        assert_eq!(humanize("lift_duration-ms.x"), "lift duration ms x");
        assert_eq!(title_case("pickup_scale"), "Pickup scale");
        assert_eq!(format_number(0.05), "0.05");
        assert_eq!(format_number(240.), "240");
        assert_eq!(json_number(2.), json!(2));
        assert_eq!(json_number(2.5), json!(2.5));
    }

    #[test]
    fn assignments_round_trip_exactly_the_cores_serialisation() {
        for value in [
            json!({ "effect": "a", "enabled": true, "scope": { "kind": "all_docks" } }),
            json!({ "effect": "a", "enabled": false, "scope": { "kind": "surfaces", "ids": ["a", "b"] },
                    "parameters": { "x": 1.5, "c": { "theme": "--ok" } },
                    "overrides": { "a": { "enabled": false, "parameters": { "x": 2 } }, "b": {} } }),
        ] {
            assert_eq!(Assignment::parse(&value).unwrap().to_value(), value);
        }
        assert!(
            Assignment::parse(&json!({ "effect": "a", "scope": { "kind": "all_bars" } }))
                .unwrap()
                .enabled,
            "enabled defaults to true, like the core"
        );
        assert!(Assignment::parse(&json!({ "effect": "a" })).is_none());
        assert!(
            Assignment::parse(&json!({ "effect": "a", "scope": { "kind": "everywhere" } }))
                .is_none()
        );
    }

    #[test]
    fn discard_restores_the_saved_assignments_and_clears_the_issues() {
        let mut draft = draft();
        draft.set_effect_enabled("gloof-dock-magnification", true);
        draft.set_parameter("gloof-dock-magnification", None, "magnification", json!(7));
        assert!(!draft.issues().messages().is_empty());
        draft.discard();
        assert!(!draft.is_dirty());
        assert!(draft.issues().messages().is_empty());
        assert!(draft.assignments().is_empty());
    }

    // « ↶ Undo unsaved change » on a parameter row: back to the value saved at that level (common
    // or a surface), or to inheriting when Save stored nothing there; the other rows keep their edits.
    #[test]
    fn undo_brings_one_parameter_back_to_its_saved_level() {
        const MAGNIFICATION: &str = "gloof-dock-magnification";
        let mut draft = EffectsDraft::adopt(&json!({
            "available": true, "revision": "r", "effects": [magnification()],
            "assignments": [{
                "effect": MAGNIFICATION, "enabled": true, "scope": { "kind": "all_docks" },
                "parameters": { "magnification": 2.5 },
                "overrides": { "dock": { "parameters": { "influence": "80px" } } }
            }],
            "surfaces": [{ "id": "dock", "kind": "dock" }]
        }));
        assert_eq!(
            draft.saved_parameter(MAGNIFICATION, None, "magnification"),
            Some(json!(2.5))
        );
        assert_eq!(
            draft.saved_parameter(MAGNIFICATION, Some("dock"), "influence"),
            Some(json!("80px"))
        );
        assert_eq!(
            draft.saved_parameter(MAGNIFICATION, None, "influence"),
            None
        );
        assert_eq!(draft.saved_parameter("unknown", None, "influence"), None);

        draft.set_parameter(MAGNIFICATION, None, "magnification", json!(1.5));
        draft.set_parameter(MAGNIFICATION, None, "influence", json!("60px"));
        draft.clear_parameter(MAGNIFICATION, Some("dock"), "influence");
        assert!(draft.undo_parameter(MAGNIFICATION, None, "magnification"));
        assert!(draft.undo_parameter(MAGNIFICATION, Some("dock"), "influence"));
        let assignment = draft.assignment(MAGNIFICATION).unwrap();
        assert_eq!(assignment.written(None, "magnification"), Some(&json!(2.5)));
        assert_eq!(
            assignment.written(Some("dock"), "influence"),
            Some(&json!("80px"))
        );
        assert_eq!(
            assignment.written(None, "influence"),
            Some(&json!("60px")),
            "another row keeps its edit"
        );
        assert!(draft.undo_parameter(MAGNIFICATION, None, "influence"));
        assert!(
            !draft
                .assignment(MAGNIFICATION)
                .unwrap()
                .has_value(None, "influence")
        );
        assert!(!draft.is_dirty(), "every row is back to the saved document");
    }

    fn response() -> Value {
        json!({
            "id": "gloof-dock-app-response", "name": "Dock app response", "version": "1.3.0",
            "targets": ["dock"], "zones": ["dock.icon.unpin"],
            "parameters": {
                "unpin": { "kind": "choice", "default": "poof",
                           "values": ["fade", "poof", "burn"],
                           "labels": { "poof": "Puff of smoke", "burn": "Burn" } },
                "particles": { "kind": "number", "default": 7.0, "min": 3.0, "max": 14.0, "step": 1.0 }
            },
            "protected": true, "deletable": false
        })
    }

    // `kind = "choice"`: the manifest keywords in its order, labeled by the registry, otherwise
    // by the manifest, otherwise capitalized; a value outside the list is rejected like the others.
    #[test]
    fn choice_parameters_read_their_values_and_labels_and_refuse_strangers() {
        let mut draft = EffectsDraft::adopt(&json!({
            "available": true, "revision": "r", "effects": [response()], "assignments": [],
            "surfaces": [{ "id": "dock", "kind": "dock" }]
        }));
        let registry = Registry::from_value(&json!({
            "params": [{ "id": "effects.dock-app-response.unpin", "kind": "enum", "label": "Unpin",
                         "document": "effect", "values": ["fade", "poof", "burn"],
                         "value_labels": [["burn", "Flames"]],
                         "value_descriptions": [["burn", "The icon goes up in flames."]] }]
        }))
        .unwrap();
        let catalog = draft.catalog(Some(&registry));
        let spec = catalog
            .effect("gloof-dock-app-response")
            .unwrap()
            .param("unpin")
            .unwrap()
            .clone();
        assert_eq!(spec.kind, ParamKind::Choice);
        assert_eq!(spec.kind.wire(), "choice");
        assert_eq!(ParamKind::from_wire("choice"), Some(ParamKind::Choice));
        assert_eq!(spec.kind.registry_kind(), "enum");
        assert!(!spec.supports_theme() && !spec.kind.is_number() && !spec.kind.is_length());
        assert_eq!(spec.label, "Unpin");
        let shown: Vec<(&str, &str, Option<&str>)> = spec
            .choices
            .iter()
            .map(|choice| {
                (
                    choice.value.as_str(),
                    choice.label.as_str(),
                    choice.description.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                ("fade", "Fade", None),
                ("poof", "Puff of smoke", None),
                ("burn", "Flames", Some("The icon goes up in flames.")),
            ]
        );
        assert!(!spec.has_bounded_range());
        let particles = catalog
            .effect("gloof-dock-app-response")
            .unwrap()
            .param("particles")
            .unwrap();
        assert!(particles.choices.is_empty());

        assert_eq!(parameter_issue("unpin", &json!("burn"), Some(&spec)), None);
        for stranger in [json!("zap"), json!("Burn"), json!(1), json!(true)] {
            assert_eq!(
                parameter_issue("unpin", &stranger, Some(&spec)).unwrap(),
                "unpin must be one of fade, poof, burn.",
                "{stranger}"
            );
        }
        assert_eq!(
            parameter_issue("unpin", &json!({ "theme": "--primary-200" }), Some(&spec)),
            None,
            "a reference is judged by the token list, which a choice never offers"
        );

        // Read and write: the keyword goes out as is, Reset restores the default.
        let id = "gloof-dock-app-response";
        draft.set_effect_enabled(id, true);
        let assignment = draft.assignment(id).unwrap();
        assert_eq!(assignment.value_of(None, &spec), json!("poof"));
        draft.set_parameter(id, None, "unpin", json!("burn"));
        let assignment = draft.assignment(id).unwrap();
        assert_eq!(assignment.value_of(None, &spec), json!("burn"));
        assert_eq!(assignment.to_value()["parameters"]["unpin"], json!("burn"));
        assert!(draft.issues().messages().is_empty());
        draft.set_parameter(id, None, "unpin", json!("explode"));
        assert_eq!(
            draft.issues().messages(),
            ["Dock app response: unpin must be one of fade, poof, burn."]
        );
        draft.clear_parameter(id, None, "unpin");
        assert_eq!(
            draft.assignment(id).unwrap().value_of(None, &spec),
            json!("poof")
        );
        assert!(draft.issues().messages().is_empty());
    }

    // --- The popup surfaces: Popup motion's target and its `presentations` scope ---

    fn surface_motion() -> Value {
        json!({
            "id": "gloof-surface-motion", "name": "Popup motion", "version": "1.0.0",
            "targets": ["surfaces"], "zones": ["surfaces.motion.enter", "surfaces.motion.exit"],
            "parameters": {
                "enter": {
                    "kind": "choice", "default": "zoom",
                    "values": ["none", "fade", "zoom", "grow", "spring", "slide"]
                }
            }
        })
    }

    fn draft_with_surface_motion(assignments: Value) -> EffectsDraft {
        EffectsDraft::adopt(&json!({
            "available": true,
            "revision": "sha256:effects",
            "effects": [surface_motion(), magnification()],
            "assignments": assignments,
            "surfaces": [{ "id": "dock", "kind": "dock" }]
        }))
    }

    #[test]
    fn the_surfaces_target_and_the_presentations_scope_have_their_wire_names() {
        assert_eq!(Target::from_wire("surfaces"), Some(Target::Surfaces));
        assert_eq!(Target::Surfaces.wire(), "surfaces");
        assert_eq!(
            Target::from_wire("notification_panel"),
            Some(Target::NotificationPanel)
        );
        assert_eq!(
            ScopeKind::from_wire("presentations"),
            Some(ScopeKind::Presentations)
        );
        assert_eq!(ScopeKind::Presentations.wire(), "presentations");
        let scope = Scope::parse(&json!({ "kind": "presentations", "kinds": ["panel", "flyout"] }))
            .unwrap();
        assert_eq!(
            scope,
            Scope::Presentations(BTreeSet::from([
                PresentationKind::Flyout,
                PresentationKind::Panel
            ]))
        );
        assert_eq!(scope.kind(), ScopeKind::Presentations);
        // Written back sorted, as the core does; an unknown kind is not read.
        assert_eq!(
            scope.to_value(),
            json!({ "kind": "presentations", "kinds": ["flyout", "panel"] })
        );
        assert_eq!(
            Scope::parse(&json!({ "kind": "presentations", "kinds": [] })),
            Some(Scope::Presentations(BTreeSet::new()))
        );
        assert_eq!(
            Scope::parse(&json!({ "kind": "presentations", "kinds": ["toast", "overlay"] })),
            Some(Scope::Presentations(BTreeSet::from([
                PresentationKind::Overlay
            ])))
        );
    }

    #[test]
    fn an_effect_on_the_surfaces_target_reads_offers_and_applies_to_presentations() {
        let draft = draft_with_surface_motion(json!([
            {
                "effect": "gloof-surface-motion", "enabled": true,
                "scope": { "kind": "presentations", "kinds": ["flyout", "overlay"] },
                "parameters": { "enter": "slide" }
            }
        ]));
        let catalog = draft.catalog(None);
        let effect = catalog.effect("gloof-surface-motion").unwrap();
        assert_eq!(effect.targets, [Target::Surfaces]);
        assert!(effect.targets_presentations() && !effect.targets_popups());
        assert_eq!(effect.scope_options(), [ScopeKind::Presentations]);
        assert_eq!(
            effect.scope_label(ScopeKind::Presentations),
            "Flyouts, Panels and Overlays"
        );
        // It is on, and where: the popup surfaces, which are not Bars or Docks of the configuration.
        let assignment = draft.assignment("gloof-surface-motion").unwrap();
        assert_eq!(assignment.parameters["enter"], json!("slide"));
        let surfaces = catalog.effect_surfaces(effect, &assignment);
        assert_eq!(
            surfaces.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            ["flyouts", "overlays"],
            "one place per Presentation chosen, in the order of the scope"
        );
        assert!(
            surfaces
                .iter()
                .all(|s| s.virtual_surface && s.kind == Target::Surfaces)
        );
        assert!(catalog.eligible_surfaces(effect).is_empty());
        // No Presentation chosen: it applies nowhere, which is a choice and not an error.
        let none = Assignment {
            scope: Scope::Presentations(BTreeSet::new()),
            ..assignment.clone()
        };
        assert!(catalog.effect_surfaces(effect, &none).is_empty());
        // An Effect on the Docks does not take the scope.
        let magnification = catalog.effect("gloof-dock-magnification").unwrap();
        assert!(
            !magnification
                .scope_options()
                .contains(&ScopeKind::Presentations)
        );
        assert!(
            catalog
                .effect_surfaces(magnification, &assignment)
                .is_empty(),
            "a scope the Effect does not target selects nothing"
        );
    }

    #[test]
    fn enabling_such_an_effect_starts_on_every_presentation() {
        let mut draft = draft_with_surface_motion(json!([]));
        assert!(draft.set_effect_enabled("gloof-surface-motion", true));
        assert_eq!(
            draft.assignment("gloof-surface-motion").unwrap().scope,
            Scope::Presentations(PresentationKind::ALL.into_iter().collect())
        );
        // A scope the Effect does not offer is ignored.
        draft.set_scope_kind("gloof-surface-motion", ScopeKind::AllDocks);
        assert_eq!(
            draft
                .assignment("gloof-surface-motion")
                .unwrap()
                .scope
                .kind(),
            ScopeKind::Presentations
        );
    }

    /// "Applies to": Flyouts, Panels and Overlays are chosen one by one, none is a valid choice, and an
    /// Effect that is off applies to none of them.
    #[test]
    fn the_presentations_are_added_to_and_removed_from_the_scope_one_by_one() {
        let id = "gloof-surface-motion";
        let mut draft = draft_with_surface_motion(json!([
            {
                "effect": id, "enabled": true,
                "scope": { "kind": "presentations", "kinds": ["flyout", "panel", "overlay"] }
            }
        ]));
        assert!(draft.set_scope_presentation(id, PresentationKind::Panel, false));
        let assignment = draft.assignment(id).unwrap();
        assert_eq!(
            assignment.scope,
            Scope::Presentations(BTreeSet::from([
                PresentationKind::Flyout,
                PresentationKind::Overlay
            ]))
        );
        assert_eq!(
            assignment.scope.to_value(),
            json!({ "kind": "presentations", "kinds": ["flyout", "overlay"] })
        );
        let applies = |assignment: &Assignment| {
            PresentationKind::ALL.map(|kind| assignment.applies_to_presentation(kind))
        };
        assert_eq!(applies(&assignment), [true, false, true]);
        // Adding it back works, and adding twice changes nothing.
        draft.set_scope_presentation(id, PresentationKind::Panel, true);
        draft.set_scope_presentation(id, PresentationKind::Panel, true);
        assert_eq!(applies(&draft.assignment(id).unwrap()), [true; 3]);
        // None at all: allowed, and the Effect then applies to no popup.
        for kind in PresentationKind::ALL {
            draft.set_scope_presentation(id, kind, false);
        }
        let none = draft.assignment(id).unwrap();
        assert_eq!(none.scope, Scope::Presentations(BTreeSet::new()));
        assert_eq!(applies(&none), [false; 3]);
        assert!(draft.catalog(None).effect(id).is_some());
        // Off, it applies to no Presentation even when its scope names them.
        draft.set_scope_presentation(id, PresentationKind::Flyout, true);
        draft.set_effect_enabled(id, false);
        assert_eq!(applies(&draft.assignment(id).unwrap()), [false; 3]);
        // Another scope has no Presentation to choose: the scope stays what it was.
        let mut docks = draft_with_surface_motion(json!([]));
        docks.set_effect_enabled("gloof-dock-magnification", true);
        docks.set_scope_presentation("gloof-dock-magnification", PresentationKind::Flyout, true);
        assert_eq!(
            docks
                .assignment("gloof-dock-magnification")
                .unwrap()
                .scope
                .kind(),
            ScopeKind::AllDocks
        );
    }
    // ── Liquid on the Docks and on the popups ──

    /// Liquid as it ships: the Docks and the popup surfaces, the zones of both.
    fn liquid_everywhere() -> Value {
        let mut effect = liquid();
        effect["targets"] = json!(["dock", "surfaces"]);
        effect["zones"] = json!(["dock.icon.float", "surfaces.body"]);
        effect
    }

    /// Liquid seeded as the core does (off, on every Dock) and Popup motion on every popup.
    fn draft_with_liquid(liquid_assignment: Value) -> EffectsDraft {
        EffectsDraft::adopt(&json!({
            "available": true,
            "revision": "sha256:effects",
            "effects": [liquid_everywhere(), surface_motion(), magnification()],
            "assignments": [
                liquid_assignment,
                { "effect": "gloof-surface-motion", "enabled": true,
                  "scope": { "kind": "presentations", "kinds": ["flyout", "panel", "overlay"] } }
            ],
            "surfaces": [{ "id": "dock", "kind": "dock" }, { "id": "side-dock", "kind": "dock" }]
        }))
    }

    fn seeded_liquid() -> Value {
        json!({ "effect": LIQUID, "enabled": false, "scope": { "kind": "all_docks" } })
    }

    const MOTION: &str = "gloof-surface-motion";

    fn kinds_of(draft: &EffectsDraft, effect: &str) -> Vec<PresentationKind> {
        draft
            .assignment(effect)
            .unwrap()
            .popup_kinds()
            .iter()
            .copied()
            .collect()
    }

    #[test]
    fn the_popups_beside_a_scope_round_trip_the_cores_serialisation() {
        let wire = json!({
            "effect": LIQUID, "enabled": true,
            "scope": { "kind": "all_docks" },
            "presentations": ["flyout", "overlay"]
        });
        let assignment = Assignment::parse(&wire).unwrap();
        assert_eq!(assignment.scope, Scope::AllDocks);
        assert_eq!(
            assignment.presentations,
            BTreeSet::from([PresentationKind::Flyout, PresentationKind::Overlay])
        );
        assert_eq!(assignment.to_value(), wire);
        assert!(assignment.applies_to_presentation(PresentationKind::Flyout));
        assert!(!assignment.applies_to_presentation(PresentationKind::Panel));
        // None is not written, as the core skips it.
        let plain = Assignment::parse(&seeded_liquid()).unwrap();
        assert!(plain.presentations.is_empty());
        assert_eq!(plain.to_value(), seeded_liquid());
    }

    #[test]
    fn an_effect_on_docks_and_popups_chooses_them_apart() {
        let mut draft = draft_with_liquid(seeded_liquid());
        let catalog = catalog(&draft);
        let liquid = catalog.effect(LIQUID).unwrap().clone();
        assert!(liquid.pairs_presentations());
        assert!(!catalog.effect(MOTION).unwrap().pairs_presentations());
        assert_eq!(liquid.no_surface_label(), "No Dock");
        // The popups are no scope of the list: they have their own switches.
        assert_eq!(
            liquid.scope_options(),
            vec![ScopeKind::AllDocks, ScopeKind::Specific]
        );
        // New, it starts on the Docks alone, as the core seeds it.
        let fresh = Assignment::new_inactive(&liquid, &catalog.surfaces);
        assert_eq!(
            (fresh.scope.clone(), fresh.presentations.len()),
            (Scope::AllDocks, 0)
        );

        draft.set_effect_enabled(LIQUID, true);
        draft.set_scope_presentation(LIQUID, PresentationKind::Panel, true);
        let assignment = draft.assignment(LIQUID).unwrap();
        assert_eq!(
            assignment.scope,
            Scope::AllDocks,
            "the scope keeps saying which Docks"
        );
        let ids = |assignment: &Assignment| -> Vec<String> {
            catalog
                .effect_surfaces(&liquid, assignment)
                .into_iter()
                .map(|surface| surface.id)
                .collect()
        };
        assert_eq!(ids(&assignment), ["dock", "side-dock", "panels"]);
        assert_eq!(
            catalog.state(&liquid, Some(&assignment)),
            EffectState::Applied { surfaces: 3 }
        );
        // No Dock: the popups alone. Then Specific starts from every Dock, so that it is told from
        // No Dock, and unticking them all is No Dock again.
        draft.set_scope_none(LIQUID);
        let assignment = draft.assignment(LIQUID).unwrap();
        assert_eq!(assignment.scope, Scope::Surfaces(BTreeSet::new()));
        assert_eq!(ids(&assignment), ["panels"]);
        assert_eq!(
            assignment.to_value(),
            json!({ "effect": LIQUID, "enabled": true,
                    "scope": { "kind": "surfaces", "ids": [] }, "presentations": ["panel"] })
        );
        draft.set_scope_kind(LIQUID, ScopeKind::AllDocks);
        draft.set_scope_kind(LIQUID, ScopeKind::Specific);
        assert_eq!(
            ids(&draft.assignment(LIQUID).unwrap()),
            ["dock", "side-dock", "panels"]
        );
        // An Effect of the Docks alone has no "No Dock", and its Specific still starts empty.
        assert!(draft.set_scope_none("gloof-dock-magnification"));
        assert!(draft.assignment("gloof-dock-magnification").is_none());
        // Reset: back on the Docks alone.
        draft.reset_effect(LIQUID);
        let assignment = draft.assignment(LIQUID).unwrap();
        assert_eq!(
            (assignment.scope, assignment.presentations.len()),
            (Scope::AllDocks, 0)
        );
    }

    /// Liquid makes the popups it is given liquid; Popup motion still opens and closes them. A
    /// kind of popup turned on in Liquid is taken from nobody, and nothing is contested.
    #[test]
    fn turning_a_kind_of_popup_on_in_liquid_leaves_surface_motion_as_it_is() {
        let mut draft = draft_with_liquid(seeded_liquid());
        draft.set_effect_enabled(LIQUID, true);
        draft.set_scope_presentation(LIQUID, PresentationKind::Flyout, true);
        draft.set_scope_presentation(LIQUID, PresentationKind::Panel, true);
        assert_eq!(
            kinds_of(&draft, LIQUID),
            [PresentationKind::Flyout, PresentationKind::Panel]
        );
        assert_eq!(
            kinds_of(&draft, MOTION).len(),
            3,
            "Popup motion keeps them all"
        );
        assert!(draft.issues().conflicts.is_empty());
        assert!(conflicts(&catalog(&draft), &draft.assignments()).is_empty());
        // Turned off again, nothing else changes either.
        draft.set_scope_presentation(LIQUID, PresentationKind::Flyout, false);
        assert_eq!(kinds_of(&draft, LIQUID), [PresentationKind::Panel]);
        assert_eq!(kinds_of(&draft, MOTION).len(), 3);
        // Saved with both on the same kinds (as the first take may have left a profile):
        // no conflict either.
        let both = draft_with_liquid(json!({
            "effect": LIQUID, "enabled": true, "scope": { "kind": "all_docks" },
            "presentations": ["flyout", "panel", "overlay"]
        }));
        assert!(conflicts(&catalog(&both), &both.assignments()).is_empty());
    }

    // ── Liquid on the Bars ──

    /// Liquid as it ships now: Bars, Docks and the popups.
    fn liquid_with_bars() -> Value {
        let mut effect = liquid();
        effect["targets"] = json!(["bar", "dock", "surfaces"]);
        effect["zones"] = json!(["bar.body", "dock.icon.float", "surfaces.body"]);
        effect
    }

    fn draft_with_bars(liquid_assignment: Value) -> EffectsDraft {
        EffectsDraft::adopt(&json!({
            "available": true,
            "revision": "sha256:effects",
            "effects": [liquid_with_bars(), surface_motion()],
            "assignments": [liquid_assignment],
            "surfaces": [
                { "id": "top", "kind": "bar" }, { "id": "bottom", "kind": "bar" },
                { "id": "dock", "kind": "dock" }, { "id": "side-dock", "kind": "dock" }
            ]
        }))
    }

    fn reach(draft: &EffectsDraft) -> (KindScope, KindScope) {
        let surfaces = catalog(draft).surfaces;
        let scope = draft.assignment(LIQUID).unwrap().scope;
        (
            scope.of_kind(Target::Dock, &surfaces),
            scope.of_kind(Target::Bar, &surfaces),
        )
    }

    fn named(ids: &[&str]) -> BTreeSet<String> {
        ids.iter().map(|id| (*id).to_owned()).collect()
    }

    /// A profile where Liquid is on for the Docks reads as before: every Dock, no Bar. A new one
    /// starts there too, and so does a reset.
    #[test]
    fn liquid_on_the_docks_gives_no_bar_until_one_is_chosen() {
        let mut draft = draft_with_bars(seeded_liquid());
        let catalog = catalog(&draft);
        let liquid = catalog.effect(LIQUID).unwrap().clone();
        assert!(liquid.chooses_kinds_apart());
        assert_eq!(reach(&draft), (KindScope::All, KindScope::None));
        let fresh = Assignment::new_inactive(&liquid, &catalog.surfaces);
        assert_eq!(fresh.scope, Scope::AllDocks);
        draft.set_kind_scope(LIQUID, Target::Bar, KindChoice::All);
        draft.reset_effect(LIQUID);
        assert_eq!(draft.assignment(LIQUID).unwrap().scope, Scope::AllDocks);
    }

    /// The Bars and the Docks are chosen apart, and the scope says it in the plainest words:
    /// `per_kind` only for every one of a kind beside some of the other.
    #[test]
    fn the_bars_and_the_docks_are_chosen_apart() {
        let mut draft = draft_with_bars(seeded_liquid());
        draft.set_effect_enabled(LIQUID, true);
        // Every Bar beside every Dock.
        draft.set_kind_scope(LIQUID, Target::Bar, KindChoice::All);
        assert_eq!(draft.assignment(LIQUID).unwrap().scope, Scope::AllSurfaces);
        // One Bar beside every Dock: Specific starts from every Bar, then one is unticked.
        draft.set_kind_scope(LIQUID, Target::Bar, KindChoice::Specific);
        assert_eq!(
            reach(&draft),
            (
                KindScope::All,
                KindScope::Specific(named(&["bottom", "top"]))
            )
        );
        draft.set_scope_surface(LIQUID, "bottom", false);
        let assignment = draft.assignment(LIQUID).unwrap();
        assert_eq!(
            assignment.scope,
            Scope::PerKind {
                all: BTreeSet::from([Target::Dock]),
                ids: named(&["top"]),
            }
        );
        assert_eq!(
            assignment.to_value(),
            json!({ "effect": LIQUID, "enabled": true,
                    "scope": { "kind": "per_kind", "all": ["dock"], "ids": ["top"] } })
        );
        assert_eq!(
            Assignment::parse(&assignment.to_value()).unwrap(),
            assignment
        );
        let catalog = catalog(&draft);
        let liquid = catalog.effect(LIQUID).unwrap();
        let ids: Vec<String> = catalog
            .effect_surfaces(liquid, &assignment)
            .into_iter()
            .map(|surface| surface.id)
            .collect();
        assert_eq!(ids, ["top", "dock", "side-dock"]);
        // The last Bar unticked: every Dock again, in the words a profile always had.
        draft.set_scope_surface(LIQUID, "top", false);
        assert_eq!(draft.assignment(LIQUID).unwrap().scope, Scope::AllDocks);
        // No Dock, every Bar; then one Dock and one Bar.
        draft.set_kind_scope(LIQUID, Target::Dock, KindChoice::None);
        draft.set_kind_scope(LIQUID, Target::Bar, KindChoice::All);
        assert_eq!(draft.assignment(LIQUID).unwrap().scope, Scope::AllBars);
        draft.set_kind_scope(LIQUID, Target::Dock, KindChoice::Specific);
        draft.set_scope_surface(LIQUID, "side-dock", false);
        draft.set_kind_scope(LIQUID, Target::Bar, KindChoice::Specific);
        draft.set_scope_surface(LIQUID, "top", false);
        assert_eq!(
            draft.assignment(LIQUID).unwrap().scope,
            Scope::Surfaces(named(&["bottom", "dock"]))
        );
        // A choice of the Bars leaves the popups and the Docks as they were.
        draft.set_scope_presentation(LIQUID, PresentationKind::Panel, true);
        draft.set_kind_scope(LIQUID, Target::Bar, KindChoice::None);
        let assignment = draft.assignment(LIQUID).unwrap();
        assert_eq!(assignment.scope, Scope::Surfaces(named(&["dock"])));
        assert_eq!(
            assignment.presentations,
            BTreeSet::from([PresentationKind::Panel])
        );
    }

    /// A Bar that leaves the Effect loses its own settings; the Docks keep theirs.
    #[test]
    fn a_bar_left_out_loses_its_own_settings_and_the_docks_keep_theirs() {
        let mut draft = draft_with_bars(json!({
            "effect": LIQUID, "enabled": true, "scope": { "kind": "all_surfaces" },
            "overrides": {
                "top": { "parameters": { "amount": 3.0 } },
                "dock": { "parameters": { "amount": 2.0 } }
            }
        }));
        assert_eq!(reach(&draft), (KindScope::All, KindScope::All));
        draft.set_kind_scope(LIQUID, Target::Bar, KindChoice::None);
        let assignment = draft.assignment(LIQUID).unwrap();
        assert_eq!(assignment.scope, Scope::AllDocks);
        assert_eq!(
            assignment.overrides.keys().cloned().collect::<Vec<_>>(),
            ["dock"]
        );
    }

    #[test]
    fn the_choices_of_a_kind_read_the_same_but_for_the_noun() {
        let labels = |kind| KindChoice::ALL.map(|choice| choice.label(kind));
        assert_eq!(
            labels(Target::Dock),
            ["All Docks", "Specific Docks", "No Dock"]
        );
        assert_eq!(labels(Target::Bar), ["All Bars", "Specific Bars", "No Bar"]);
        for choice in KindChoice::ALL {
            assert_eq!(KindChoice::from_wire(choice.wire()), Some(choice));
        }
        // An Effect of the Bars and Docks alone, or of the Docks and the popups, does not.
        let draft = draft_with_bars(seeded_liquid());
        assert!(
            !catalog(&draft)
                .effect(MOTION)
                .unwrap()
                .chooses_kinds_apart()
        );
        let systray = EffectInfo::parse(&systray(), None).unwrap();
        assert!(!systray.chooses_kinds_apart());
    }
}
