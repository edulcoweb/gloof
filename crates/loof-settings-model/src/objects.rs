//! The Settings Objects: Status bar and Dock instances, type default
//! values ("Defaults" of each type), zone composition, Module occurrence options
//! and Module defaults.
//!
//! This whole module works on the **configuration document** (`Value`, the model's draft)
//! and on the registry, without a view:
//!
//! - **Instances**: add, duplicate, delete, rename. The identity of an instance is its
//!   `name`; it is normalized as the core does (trimmed, lowercase, 1 to 64 bytes,
//!   `[a-z0-9]` then `[a-z0-9_-]`).
//! - **Inherited values**: an instance inherits from `defaults.<type>` ("Defaults"),
//!   which falls back to the product constant; a Module occurrence inherits from
//!   `defaults.modules.<type>` ("Module defaults"), which falls back to the product constant. A
//!   [`Field`] carries the explicit value, the inherited value and the effective value; writing
//!   `None` removes the override instead of materializing the inherited value, so that a change of
//!   default propagates.
//! - **Composition**: zones `left`, `center`, `right`, a declaration being `"type"` or
//!   `{ type, option… }` (the short form comes back as soon as the last option is removed).
//! - **Effects per instance**: the state of an Effect for an instance and its toggle, which is
//!   written into the Effects draft (`overrides.<instance>.enabled`).
//!
//! A write that changes nothing (same value, numbers equal to the decimal) does not touch the
//! draft, and emptied `defaults` tables are removed unless the baseline had them: going back
//! to the baseline gives a clean draft again.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Number, Value};

use crate::catalog::ModuleLibrary;
use crate::config_schema::{ConfigModule, ConfigSchema, config_path};
use crate::drafts::EffectsContent;
use crate::engine::{Values, evaluate_when};
use crate::nav::{ObjectKind, object_instances};
use crate::param_values::{ParamError, json_of, json_text};
use crate::registry::{Param, Registry};
use crate::state::SettingsModel;

// ---------------------------------------------------------------------------------------------
// Vocabulary
// ---------------------------------------------------------------------------------------------

impl ObjectKind {
    /// The `type` value of an instance in `surface[]`, and the key of `defaults.<type>`.
    pub fn type_key(self) -> &'static str {
        match self {
            Self::StatusBar => "bar",
            Self::Dock => "dock",
        }
    }

    /// "Status bar" or "Dock".
    pub fn singular(self) -> &'static str {
        match self {
            Self::StatusBar => "Bar",
            Self::Dock => "Dock",
        }
    }

    /// How an instance named `name` is called in a heading, a title or a sentence: `Dock main`,
    /// `Status bar main`. A name that already says what it is stands alone (`dock-main`,
    /// `side-bar`), and a name that is only the type (`bar`, `dock`, `status-bar`) is the type
    /// alone: never `Status bar bar`.
    pub fn title(self, name: &str) -> String {
        loof_ipc::object_names::title(self.noun(), name)
    }

    /// The words the shell names the same object with (`loof_ipc::object_names`).
    pub fn noun(self) -> loof_ipc::object_names::Noun {
        match self {
            Self::StatusBar => loof_ipc::object_names::Noun::Bar,
            Self::Dock => loof_ipc::object_names::Noun::Dock,
        }
    }

    /// "Status bars" or "Docks".
    pub fn plural(self) -> &'static str {
        match self {
            Self::StatusBar => "Bars",
            Self::Dock => "Docks",
        }
    }

    /// The scope of one instance: `This dock only`, `This bar only`.
    pub fn this_only(self) -> String {
        format!("This {} only", self.singular().to_lowercase())
    }

    /// The scope of the type: `All docks`, `All bars`.
    pub fn all_words(self) -> String {
        format!("All {}", self.plural().to_lowercase())
    }

    /// The Theme tree node that styles this object type: `bar` or `dock` (Appearance
    /// bridge).
    pub fn theme_node(self) -> &'static str {
        self.type_key()
    }

    /// The object type that corresponds to a configuration `type`.
    pub fn of_type_key(key: &str) -> Option<Self> {
        match key {
            "bar" => Some(Self::StatusBar),
            "dock" => Some(Self::Dock),
            _ => None,
        }
    }
}

/// A composition zone of an instance.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Zone {
    Start,
    Center,
    End,
}

impl Zone {
    pub const ALL: [Zone; 3] = [Zone::Start, Zone::Center, Zone::End];

    /// The zone's key in the instance: zones follow one another along the surface, from its
    /// start to its end, whatever its edge.
    pub fn key(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Center => "center",
            Self::End => "end",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Start => "Start",
            Self::Center => "Center",
            Self::End => "End",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|zone| zone.key() == key)
    }
}

/// The instance keys that are not inline-edited properties: the name has its field, the
/// zones their composition, `pinned` is only used for migration.
const NOT_PROPERTIES: [&str; 8] = [
    "name", "start", "center", "end", "pinned", "version",
    // The layer that styles the instance is the core's: Properties never offers it.
    "look",
    // The standby is a gesture of `⋯` (`Put in standby`, `Back on the desktop`), never a row.
    ENABLED,
];

pub(crate) fn key_of(param: &Param) -> String {
    param
        .key
        .clone()
        .filter(|key| !key.is_empty())
        .unwrap_or_else(|| param.id.rsplit('.').next().unwrap_or(&param.id).to_owned())
}

// ---------------------------------------------------------------------------------------------
// An editable row
// ---------------------------------------------------------------------------------------------

/// An editable row: a registry parameter with its explicit value (the override written in the
/// configuration), its inherited value (what it is worth without an override) and what is needed to
/// choose its widget. Values are JSON `Value`s: `true`, `72`, `"bottom"`, a list, a table.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    /// The registry id (`dock.thickness`, `modules.applications.windows`).
    pub id: String,
    /// The storage key (`height`, `windows`).
    pub key: String,
    pub label: String,
    /// The registry `kind` (`number`, `enum`, `bool`, `string_list`…).
    pub kind: String,
    /// The closed values of an `enum` or a list, with their label.
    pub choices: Vec<(String, String)>,
    /// The sentence that describes certain closed values (`value_descriptions` of the registry):
    /// the tooltip of a tile in the illustrated choice grid.
    pub choice_descriptions: Vec<(String, String)>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub step: Option<f64>,
    /// Where the slider's track ends when that is before `max` (the registry's `slider_max`); the
    /// field still accepts up to `max`.
    pub slider_max: Option<f64>,
    /// The step of the slider's track when it differs from `step`.
    pub slider_step: Option<f64>,
    pub unit: Option<String>,
    pub max_length: Option<u32>,
    /// The full help of the parameter, stripped of internal references (ADR, workstreams): a
    /// tooltip.
    pub description: Option<String>,
    /// A short sentence under the label, written for the properties of a Status bar and a Dock;
    /// `None` for Module options, which only the tooltip explains.
    pub hint: Option<String>,
    /// A warning under the control, which does not prevent saving: a Bar thickness lower
    /// than the Theme minimum ([`warn_below_theme_minimum`]).
    pub warning: Option<String>,
    /// The written override; `None`: the row inherits.
    pub explicit: Option<Value>,
    /// What the row is worth without an override; `None` when there is no default value
    /// (a mandatory `label.text`).
    pub inherited: Option<Value>,
    /// The row has a visible inheritance source: "Defaults" for an instance property,
    /// "Module defaults" for a Module option. False for a default value itself and
    /// for a property without a type default (the monitor).
    pub inherits: bool,
    /// Visual editor declared by the registry (`widget = "visual"`).
    pub visual: bool,
    /// A list in which a value can appear several times (the date blocks, whose default
    /// already repeats `space`); otherwise each allowed value appears only once.
    pub repeatable: bool,
    /// The registry requires a value (`(required)`: the text of a Label module); a text without a
    /// default (`(none)`) stays optional.
    pub required: bool,
    /// The Settings section of a Module option (the registry's `group`); `None` for an option
    /// without one and for every instance property. See [`option_sections`].
    pub group: Option<String>,
    /// The running shell applies a change without a restart: a configuration parameter the
    /// registry declares `live = true`. Its row carries the ◐ mark.
    pub live: bool,
    /// The row does not apply now, with why in a few words (`Needs Auto-hide on`): its condition
    /// (the registry's `when`, a Module option's `requires`) fails. Only the `*_rows` functions
    /// keep such a row (it stays in the page, greyed, with its reason); the `*_fields` ones
    /// leave it out.
    pub inactive: Option<String>,
    /// The key of the row this one depends on: the setting its condition reads (`Collapsed
    /// hint` for `Handle width`, `Visibility` for what a Dock's two switches decide). A page lists
    /// the row under that one, as its child, and hides it while its condition fails.
    pub parent: Option<String>,
}

impl Field {
    fn of(
        param: &Param,
        explicit: Option<Value>,
        inherited: Option<Value>,
        inherits: bool,
    ) -> Self {
        Self {
            id: param.id.clone(),
            key: key_of(param),
            label: param.label.clone(),
            kind: param.kind.clone(),
            choices: choices_of(param),
            choice_descriptions: param.value_descriptions.clone().unwrap_or_default(),
            min: param.min,
            max: param.max,
            step: param.step,
            slider_max: param.slider_max,
            slider_step: param.slider_step,
            unit: param.unit.clone().filter(|unit| !unit.is_empty()),
            max_length: param.max_length,
            description: param
                .description
                .as_deref()
                .map(user_facing_help)
                .filter(|help| !help.is_empty()),
            hint: None,
            warning: None,
            explicit,
            inherited,
            inherits,
            visual: param.widget.as_deref() == Some("visual"),
            repeatable: product_default(param).is_some_and(|value| {
                let items = string_list(Some(&value));
                items
                    .iter()
                    .enumerate()
                    .any(|(at, item)| items[..at].contains(item))
            }),
            required: param.default.trim() == "(required)",
            group: param.group.clone().filter(|group| !group.is_empty()),
            live: param.document == "config" && param.live == Some(true),
            inactive: None,
            parent: None,
        }
    }

    /// A live setting the preview cannot show: the name, presence and screen of a Bar or a
    /// Dock ([`loof_ipc::live_config::RELAUNCH_KEYS`]), which the Save applies by relaunching the
    /// host alone, and the taskbar, which the session hides or gives back once saved.
    /// The others show on the desktop at once.
    pub fn applies_at_save(&self) -> bool {
        let surface_key = self
            .id
            .strip_prefix("bar.")
            .or_else(|| self.id.strip_prefix("dock."))
            .map(|rest| rest.strip_prefix("defaults.").unwrap_or(rest));
        self.live
            && (surface_key.is_some_and(|key| loof_ipc::live_config::RELAUNCH_KEYS.contains(&key))
                || self.id == "behavior.hide-taskbar")
    }

    /// The value that applies: the override, otherwise the inherited value.
    pub fn effective(&self) -> Option<&Value> {
        self.explicit.as_ref().or(self.inherited.as_ref())
    }

    pub fn is_overridden(&self) -> bool {
        self.explicit.is_some()
    }

    /// The override differs from the inherited value. An override equal to the inherited value
    /// presents itself as the "(default)" option.
    pub fn differs_from_inherited(&self) -> bool {
        match (&self.explicit, &self.inherited) {
            (Some(explicit), Some(inherited)) => !loosely_equal(explicit, inherited),
            (Some(_), None) => true,
            (None, _) => false,
        }
    }

    pub fn effective_text(&self) -> String {
        self.effective().map(json_text).unwrap_or_default()
    }

    pub fn inherited_text(&self) -> String {
        self.inherited.as_ref().map(json_text).unwrap_or_default()
    }

    /// The description of a closed value, when the registry gives one.
    pub fn choice_description(&self, value: &str) -> Option<&str> {
        self.choice_descriptions
            .iter()
            .find(|(candidate, _)| candidate == value)
            .map(|(_, description)| description.as_str())
    }

    /// The label of a closed value.
    pub fn choice_label(&self, value: &str) -> String {
        self.choices
            .iter()
            .find(|(candidate, _)| candidate == value)
            .map_or_else(|| value.to_owned(), |(_, label)| label.clone())
    }

    /// The readable label of a value of this row, for an inheritance badge: "Bottom",
    /// "110 px", "Off".
    pub fn display(&self, value: &Value) -> String {
        match value {
            Value::Bool(true) => "On".to_owned(),
            Value::Bool(false) => "Off".to_owned(),
            Value::Number(number) => {
                let text = json_text(&Value::Number(number.clone()));
                match &self.unit {
                    Some(unit) => format!("{text} {unit}"),
                    None => text,
                }
            }
            Value::String(text) => self.choice_label(text),
            Value::Array(items) => count_text(items.len()),
            Value::Object(items) => count_text(items.len()),
            Value::Null => String::new(),
        }
    }
}

fn count_text(count: usize) -> String {
    if count == 1 {
        "1 item".to_owned()
    } else {
        format!("{count} items")
    }
}

fn choices_of(param: &Param) -> Vec<(String, String)> {
    param
        .values
        .iter()
        .flatten()
        .map(|value| {
            let label = param
                .value_labels
                .as_ref()
                .and_then(|labels| labels.iter().find(|(key, _)| key == value))
                .map_or_else(|| humanize(value), |(_, label)| label.clone());
            (value.clone(), label)
        })
        .collect()
}

/// The smallest band a Status bar's content fits in without being clipped, from the Theme
/// (`values`, its composed values): vertical margins, borders and paddings of the frame, then the
/// largest fixed content (systray, application icons), in its chip when that is on (the common base
/// or a module type: the widest of the active borders count).
/// Same geometry as the GPUI host (`pill_height` in `bar.rs`).
pub fn bar_minimum_height(registry: &Registry, values: &Values) -> f32 {
    let number = |id: &str| {
        crate::engine::resolve(registry, values, id)
            .ok()
            .and_then(|resolved| {
                let text = resolved.value;
                text.trim()
                    .trim_end_matches("px")
                    .trim()
                    .parse::<f32>()
                    .ok()
            })
            .filter(|value| value.is_finite())
            .unwrap_or(0.)
    };
    let frame: f32 = [
        "bar.frame.margin.top",
        "bar.frame.margin.bottom",
        "bar.frame.border.width.top",
        "bar.frame.border.width.bottom",
        "bar.frame.padding.top",
        "bar.frame.padding.bottom",
    ]
    .into_iter()
    .map(number)
    .sum();
    let content = number("bar.modules.tray.size").max(number("bar.modules.applications.icon-size"));
    // The chips: the common inset, and the widest border among the chips that are on (the base,
    // and each module type that turns its own on or inherits it).
    let chip_prefixes = std::iter::once("modules.common.chip".to_owned()).chain(
        registry
            .param("modules.common.chip.enabled")
            .map(|param| param.types.as_slice())
            .unwrap_or_default()
            .iter()
            .map(|module_type| format!("modules.{module_type}.chip")),
    );
    let chip_border = chip_prefixes
        .filter(|prefix| number(&format!("{prefix}.enabled")) >= 0.5)
        .map(|prefix| number(&format!("{prefix}.border.width")))
        .reduce(f32::max);
    let pill = match chip_border {
        Some(border) => 2. * (number("modules.common.chip.size.inset").max(0.) + border),
        None => 0.,
    };
    (frame + content + pill).ceil()
}

/// Warns, on the Bar thickness of a Status bar, when the effective height is lower than
/// [`bar_minimum_height`]: the bar's content would be cut off.
pub fn warn_below_theme_minimum(fields: &mut [Field], minimum: f32) {
    let Some(field) = fields.iter_mut().find(|field| field.key == "thickness") else {
        return;
    };
    let height = field
        .effective()
        .and_then(Value::as_f64)
        .unwrap_or(f64::MAX);
    if height < f64::from(minimum) {
        field.warning = Some(format!(
            "The Theme needs at least {minimum} px: the bar content will be clipped."
        ));
    }
}

/// The short sentence that accompanies a Status bar or Dock property (mockup 3). The registry
/// descriptions, written for the documentation, stay in the tooltip.
pub fn property_hint(kind: ObjectKind, key: &str) -> Option<String> {
    let (singular, plural) = (kind.singular(), kind.plural());
    let dock = kind == ObjectKind::Dock;
    Some(match key {
        "monitor" => format!("The display this {singular} lives on."),
        "edge" if dock => "Docks can sit on any edge of the display.".to_owned(),
        "edge" => format!("{plural} can sit on the top or bottom edge."),
        "thickness" if dock => "The Dock never gets thinner than this.".to_owned(),
        // A Status bar's thickness and reserve say whether one follows the other
        // (`tell_reserve_follows`).
        "reserved" if dock => "Screen strip kept free of windows.".to_owned(),
        "auto_hide_delay" => {
            format!("How long the pointer must leave before the {singular} hides.")
        }
        "auto_hide" => format!("Hides the {singular} until the pointer rests on its screen edge."),
        "auto_hide_wake" => {
            format!("Width of the screen edge strip that brings the {singular} back.")
        }
        "auto_hide_wake_delay" => "How long the pointer must rest on the edge first.".to_owned(),
        "collapsed_hint" => "What stays at the screen edge while the Dock is hidden.".to_owned(),
        "collapsed_hint_width" => "How long the handle is along the screen edge.".to_owned(),
        "collapsed_hint_fixed_width" => "Length of a fixed handle, centred on the Dock.".to_owned(),
        _ => return None,
    })
}

/// A readable value identifier: `this_monitor` becomes "This monitor".
fn humanize(value: &str) -> String {
    let spaced = value.replace('_', " ");
    let mut characters = spaced.chars();
    characters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(characters).collect()
    })
}

/// In the help of a Status bar or Dock property, the internal word "surface" becomes
/// "instance": "Surfaces" stays the name of the popups Theme section.
fn objectify(text: &str) -> String {
    text.split(' ')
        .map(|word| {
            let bare = word.trim_end_matches(['.', ',', ';', ':']);
            let tail = &word[bare.len()..];
            match bare {
                "surface" => format!("instance{tail}"),
                "surfaces" => format!("instances{tail}"),
                _ => word.to_owned(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The help of a parameter for the user: without the parentheses that cite a decision, a
/// workstream, and without the configuration's internal vocabulary.
pub fn user_facing_help(description: &str) -> String {
    let mut out = String::with_capacity(description.len());
    let mut rest = description;
    while let Some(open) = rest.find('(') {
        let Some(length) = rest[open..].find(')') else {
            break;
        };
        let inner = &rest[open + 1..open + length];
        out.push_str(&rest[..open]);
        if is_internal_reference(inner) {
            // The parenthesis disappears along with the space before it.
            while out.ends_with(' ') {
                out.pop();
            }
        } else {
            out.push_str(&rest[open..=open + length]);
        }
        rest = &rest[open + length + 1..];
    }
    out.push_str(rest);
    let replaced = out
        .replace("[[surface]]", "instance")
        .replace("MIGRATION ONLY", "Migration only")
        .replace("a GPUI Dock", "a Dock")
        .replace("GPUI ", "");
    replaced.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_internal_reference(inner: &str) -> bool {
    let has_number_after = |marker: &str| {
        inner.match_indices(marker).any(|(at, _)| {
            inner[at + marker.len()..]
                .trim_start_matches([' ', '-'])
                .starts_with(|c: char| c.is_ascii_digit())
        })
    };
    has_number_after("ADR") || has_number_after("TASK") || has_number_after("Phase") || {
        inner.contains("PLAYBOOK")
            || inner
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(|word| {
                    word.len() >= 2
                        && word.starts_with('T')
                        && word[1..].chars().all(|c| c.is_ascii_digit())
                })
    }
}

/// Two equal JSON values, numbers equal in value (`110` and `110.0`: the core returns
/// floats, the user writes integers).
pub fn loosely_equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(a), Value::Number(b)) => match (a.as_f64(), b.as_f64()) {
            (Some(a), Some(b)) => (a - b).abs() < 1e-9,
            _ => a == b,
        },
        _ => left == right,
    }
}

/// The product value of a parameter, from its registry `default`. `None` for a value
/// that is not one (`(required)`, `(none)`).
pub fn product_default(param: &Param) -> Option<Value> {
    let raw = param.default.trim();
    if raw.is_empty() {
        return None;
    }
    match param.kind.as_str() {
        "bool" => Some(Value::Bool(raw == "true")),
        "string_list" | "string_map" | "module_list" | "pinned_list" => {
            serde_json::from_str(raw).ok()
        }
        "integer" | "number" | "length" | "percent" | "duration" => {
            json_of(&param.kind, &param.id, raw).ok()
        }
        _ if raw.starts_with('(') && raw.ends_with(')') => None,
        _ => Some(Value::String(raw.to_owned())),
    }
}

// ---------------------------------------------------------------------------------------------
// Names and instances
// ---------------------------------------------------------------------------------------------

/// The maximum length of an instance name, in bytes.
pub const NAME_MAX: usize = 64;

/// Why an instance name is rejected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameError {
    Empty,
    TooLong,
    /// The name must start with `a-z` or `0-9`, then only use `a-z`, `0-9`, `_` and `-`.
    BadCharacters,
    /// Another instance already carries this name.
    Taken,
}

impl std::fmt::Display for NameError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Empty => "A name is required.",
            Self::TooLong => "A name has at most 64 characters.",
            Self::BadCharacters => {
                "Use letters, digits, - and _, starting with a letter or a digit."
            }
            Self::Taken => "Another instance already has this name.",
        })
    }
}

impl std::error::Error for NameError {}

/// The name as the core canonicalizes it: trimmed and lowercase.
pub fn normalize_name(raw: &str) -> String {
    raw.trim().to_ascii_lowercase()
}

fn surfaces(config: &Value) -> &[Value] {
    config
        .get("surface")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn surfaces_mut(config: &mut Value) -> &mut Vec<Value> {
    if !config.is_object() {
        *config = Value::Object(Map::new());
    }
    let object = config.as_object_mut().expect("an object");
    let entry = object
        .entry("surface")
        .or_insert_with(|| Value::Array(Vec::new()));
    if !entry.is_array() {
        *entry = Value::Array(Vec::new());
    }
    entry.as_array_mut().expect("an array")
}

fn is_instance(surface: &Value, kind: ObjectKind, name: &str) -> bool {
    surface.get("type").and_then(Value::as_str) == Some(kind.type_key())
        && surface.get("name").and_then(Value::as_str) == Some(name)
}

/// The instance `name` of type `kind`.
pub fn find_instance<'a>(config: &'a Value, kind: ObjectKind, name: &str) -> Option<&'a Value> {
    surfaces(config)
        .iter()
        .find(|surface| is_instance(surface, kind, name))
}

fn find_instance_mut<'a>(
    config: &'a mut Value,
    kind: ObjectKind,
    name: &str,
) -> Option<&'a mut Map<String, Value>> {
    config
        .get_mut("surface")?
        .as_array_mut()?
        .iter_mut()
        .find(|surface| is_instance(surface, kind, name))?
        .as_object_mut()
}

/// Checks a name entered for the instance `current` (or a new one) and returns it normalized.
pub fn check_name(config: &Value, current: Option<&str>, raw: &str) -> Result<String, NameError> {
    let name = normalize_name(raw);
    if name.is_empty() {
        return Err(NameError::Empty);
    }
    if name.len() > NAME_MAX {
        return Err(NameError::TooLong);
    }
    let mut characters = name.chars();
    let first_ok = characters
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    let rest_ok =
        characters.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
    if !first_ok || !rest_ok {
        return Err(NameError::BadCharacters);
    }
    let taken = surfaces(config).iter().any(|surface| {
        surface.get("name").and_then(Value::as_str) == Some(name.as_str())
            && Some(name.as_str()) != current
    });
    if taken {
        return Err(NameError::Taken);
    }
    Ok(name)
}

/// A free name built on `base` (`dock`, `dock-2`, `main-copy-3`…), like `nextSurfaceName`.
pub fn unique_name(config: &Value, base: &str) -> String {
    let taken = |candidate: &str| {
        surfaces(config)
            .iter()
            .any(|surface| surface.get("name").and_then(Value::as_str) == Some(candidate))
    };
    let mut slug = String::new();
    for character in base.to_ascii_lowercase().chars() {
        if character.is_ascii_lowercase() || character.is_ascii_digit() || "_-".contains(character)
        {
            slug.push(character);
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches(|c| c == '-' || c == '_');
    let root: String = if slug.is_empty() { "surface" } else { slug }
        .chars()
        .take(NAME_MAX)
        .collect();
    if !taken(&root) {
        return root;
    }
    for suffix in 2..1000 {
        let tail = format!("-{suffix}");
        let candidate: String = root
            .chars()
            .take(NAME_MAX - tail.len())
            .chain(tail.chars())
            .collect();
        if !taken(&candidate) {
            return candidate;
        }
    }
    format!("surface-{}", surfaces(config).len() + 1000)
}

/// Adds an instance at the end of the list, on the primary monitor; returns its name.
pub fn add_instance(config: &mut Value, kind: ObjectKind) -> String {
    let name = unique_name(config, kind.type_key());
    surfaces_mut(config).push(serde_json::json!({
        "type": kind.type_key(),
        "name": name,
        "monitor": "primary",
    }));
    name
}

/// The id under which a label source may name an instance (`label_of` of
/// [`crate::carve::Object::label`]): `instance:dock:dock-2`.
pub fn instance_label_id(kind: ObjectKind, name: &str) -> String {
    format!("instance:{}:{name}", kind.type_key())
}

/// The kind and the name an [`instance_label_id`] stands for.
pub fn instance_of_label_id(id: &str) -> Option<(ObjectKind, &str)> {
    let (type_key, name) = id.strip_prefix("instance:")?.split_once(':')?;
    let kind = [ObjectKind::StatusBar, ObjectKind::Dock]
        .into_iter()
        .find(|kind| kind.type_key() == type_key)?;
    Some((kind, name))
}

/// How the instance `name` is called where the configuration is at hand: by its edge when
/// its name is one gloof gave (`Top bar`, `Left dock`; `Left dock 2` for the second of an edge),
/// by its own name otherwise ([`ObjectKind::title`]). The words are the shell's too
/// (`loof_ipc::object_names`): its right-click menu names the object the same way.
pub fn instance_title(registry: &Registry, config: &Value, kind: ObjectKind, name: &str) -> String {
    instance_title_on(registry, config, kind, name, &[])
}

/// [`instance_title`] where the screens are known (`monitors`, the core's snapshot): the screen
/// joins the name when the same edge is taken on another screen (`Bottom dock · Screen 2`),
/// numbered as Home's map numbers them (`Screen 1` is the main screen). Without screens (offline),
/// the name is [`instance_title`]'s.
pub fn instance_title_on(
    registry: &Registry,
    config: &Value,
    kind: ObjectKind,
    name: &str,
    monitors: &[crate::overview::MonitorInfo],
) -> String {
    use loof_ipc::object_names::{Placed, is_given_name, placed_title};
    let noun = kind.noun();
    if !is_given_name(noun, name) {
        return kind.title(name);
    }
    // The edge a Bar and a Dock inherit from their defaults when they do not say one.
    let inherited = [ObjectKind::StatusBar, ObjectKind::Dock]
        .map(|kind| (kind.type_key(), inherited_edge(registry, config, kind)));
    let screens = (!monitors.is_empty()).then(|| crate::overview::map_screens(monitors));
    let listed: Vec<(String, String, Option<String>, Option<usize>)> = surfaces(config)
        .iter()
        .map(|surface| {
            let text = |key: &str| {
                surface
                    .get(key)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            };
            let type_key = text("type");
            let edge = surface
                .get("edge")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or_else(|| {
                    inherited
                        .iter()
                        .find(|(key, _)| *key == type_key)
                        .and_then(|(_, edge)| edge.clone())
                });
            // The number of its screen, as the map numbers them; an unplugged screen is unknown.
            let screen = screens.as_ref().and_then(|screens| {
                let (index, missing) = crate::overview::resolve_monitor(screens, &text("monitor"));
                (!missing).then_some(index + 1)
            });
            (type_key, text("name"), edge, screen)
        })
        .collect();
    let placed: Vec<Placed<'_>> = listed
        .iter()
        .map(|(type_key, name, edge, screen)| Placed {
            type_key,
            name,
            edge: edge.as_deref(),
            screen: *screen,
        })
        .collect();
    placed_title(noun, name, &placed)
}

/// The edge that a new instance inherits from the Defaults of its type (`bottom` for a Dock).
pub fn inherited_edge(registry: &Registry, config: &Value, kind: ObjectKind) -> Option<String> {
    defaults_fields(registry, config, kind)
        .into_iter()
        .find(|field| field.key == "edge")
        .map(|field| field.effective_text())
}

/// Adds an instance at the end of the list, placed on screen `monitor` (`primary` or a target) and,
/// if given, the edge `edge` chosen on the Overview map; returns its name. Without an edge,
/// the instance inherits that of the Defaults (see [`inherited_edge`]).
pub fn add_instance_at(
    config: &mut Value,
    kind: ObjectKind,
    monitor: &str,
    edge: Option<&str>,
) -> String {
    let name = unique_name(config, kind.type_key());
    let mut instance = serde_json::json!({
        "type": kind.type_key(),
        "name": name,
        "monitor": monitor,
    });
    if let Some(edge) = edge {
        instance["edge"] = Value::String(edge.to_owned());
    }
    surfaces_mut(config).push(instance);
    name
}

/// Duplicates an instance right after it, under a free name; returns that name.
pub fn duplicate_instance(config: &mut Value, kind: ObjectKind, name: &str) -> Option<String> {
    let position = surfaces(config)
        .iter()
        .position(|surface| is_instance(surface, kind, name))?;
    let copy_name = unique_name(config, &format!("{name}-copy"));
    let mut copy = surfaces(config)[position].clone();
    copy["name"] = Value::String(copy_name.clone());
    surfaces_mut(config).insert(position + 1, copy);
    Some(copy_name)
}

/// An instance can only be deleted if another remains: the configuration keeps at least one
/// surface.
pub fn can_delete_instance(config: &Value) -> bool {
    surfaces(config).len() > 1
}

/// Whether a surface is on the desktop: `enabled` absent or `true`, as the core reads it.
fn on_the_desktop(surface: &Value) -> bool {
    surface
        .get(ENABLED)
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

/// The instance is in standby (`enabled = false`): declared with everything it holds, but with
/// no window. The core never declares it to the host.
pub fn instance_in_standby(config: &Value, kind: ObjectKind, name: &str) -> bool {
    find_instance(config, kind, name).is_some_and(|surface| !on_the_desktop(surface))
}

/// Whether another instance than `kind` `name` stays on the desktop where it can be seen: Settings is
/// reached from a Status bar or a Dock, so the last one on the desktop is neither put in
/// standby nor removed. `unseen` names the instances whose screen is missing (`Display not
/// available`): they have no window, so they do not count.
pub fn another_on_the_desktop(
    config: &Value,
    kind: ObjectKind,
    name: &str,
    unseen: &[String],
) -> bool {
    surfaces(config).iter().any(|surface| {
        !is_instance(surface, kind, name)
            && on_the_desktop(surface)
            && !surface
                .get("name")
                .and_then(Value::as_str)
                .is_some_and(|other| unseen.iter().any(|missing| missing == other))
    })
}

/// `Put in standby` is offered on an instance on the desktop when another one stays there, seen
/// (`unseen`: [`another_on_the_desktop`]).
pub fn can_put_in_standby(config: &Value, kind: ObjectKind, name: &str, unseen: &[String]) -> bool {
    !instance_in_standby(config, kind, name) && another_on_the_desktop(config, kind, name, unseen)
}

/// Whether `Remove` may take this instance: another surface remains, and one stays on the desktop,
/// seen (`unseen`: [`another_on_the_desktop`]).
pub fn can_delete_this_instance(
    config: &Value,
    kind: ObjectKind,
    name: &str,
    unseen: &[String],
) -> bool {
    can_delete_instance(config)
        && (instance_in_standby(config, kind, name)
            || another_on_the_desktop(config, kind, name, unseen))
}

/// `Put in standby` (`standby`) or `Back on the desktop`: writes `enabled = false`, or removes it
/// (absent is on the desktop, `true` is never written). Refused (`false`, nothing written) for an
/// unknown instance, for one already where it is asked to go, and for the last one on the desktop
/// that can be seen (`unseen`: [`another_on_the_desktop`]).
pub fn set_instance_standby(
    config: &mut Value,
    kind: ObjectKind,
    name: &str,
    standby: bool,
    unseen: &[String],
) -> bool {
    if instance_in_standby(config, kind, name) == standby
        || (standby && !another_on_the_desktop(config, kind, name, unseen))
    {
        return false;
    }
    let Some(instance) = find_instance_mut(config, kind, name) else {
        return false;
    };
    if standby {
        instance.insert(ENABLED.to_owned(), Value::Bool(false));
    } else {
        instance.remove(ENABLED);
    }
    true
}

/// Puts an instance on the desktop at a place: `enabled` goes (absent is on the desktop), and
/// `monitor` and `edge` are written when given, the caller giving only what changes. Nothing else
/// of the instance moves: its modules, its pins, its layers and its Effects stay its own. False
/// (nothing written) for an unknown instance, or when nothing would change.
pub fn place_instance(
    config: &mut Value,
    kind: ObjectKind,
    name: &str,
    monitor: Option<&str>,
    edge: Option<&str>,
) -> bool {
    let Some(instance) = find_instance_mut(config, kind, name) else {
        return false;
    };
    let mut changed = instance.remove(ENABLED).is_some();
    for (key, value) in [("monitor", monitor), ("edge", edge)] {
        if let Some(value) = value
            && instance.get(key).and_then(Value::as_str) != Some(value)
        {
            instance.insert(key.to_owned(), Value::String(value.to_owned()));
            changed = true;
        }
    }
    changed
}

/// Deletes an instance. Refused (`false`) if it is the last surface of the configuration, or the
/// last one on the desktop that can be seen (`unseen`: [`another_on_the_desktop`]) while others are
/// in standby or without their screen.
pub fn delete_instance(
    config: &mut Value,
    kind: ObjectKind,
    name: &str,
    unseen: &[String],
) -> bool {
    if !can_delete_this_instance(config, kind, name, unseen) {
        return false;
    }
    let list = surfaces_mut(config);
    let Some(position) = list
        .iter()
        .position(|surface| is_instance(surface, kind, name))
    else {
        return false;
    };
    list.remove(position);
    true
}

/// Renames an instance; returns the canonical name. An unchanged name is accepted.
pub fn rename_instance(
    config: &mut Value,
    kind: ObjectKind,
    from: &str,
    to_raw: &str,
) -> Result<String, NameError> {
    let name = check_name(config, Some(from), to_raw)?;
    if name == from {
        return Ok(name);
    }
    if let Some(instance) = find_instance_mut(config, kind, from) {
        instance.insert("name".to_owned(), Value::String(name.clone()));
    }
    Ok(name)
}

// ---------------------------------------------------------------------------------------------
// Rows: instance properties, type default values, Module options
// ---------------------------------------------------------------------------------------------

fn defaults_of(config: &Value, kind: ObjectKind) -> Option<&Map<String, Value>> {
    config.get("defaults")?.get(kind.type_key())?.as_object()
}

fn module_defaults_of<'a>(config: &'a Value, module_type: &str) -> Option<&'a Map<String, Value>> {
    config
        .get("defaults")?
        .get("modules")?
        .get(module_type)?
        .as_object()
}

/// `defaults.<kind>.modules.<type>`: what a Module type is given in every Dock, or in every Bar.
fn kind_module_defaults_of<'a>(
    config: &'a Value,
    kind: ObjectKind,
    module_type: &str,
) -> Option<&'a Map<String, Value>> {
    config
        .get("defaults")?
        .get(kind.type_key())?
        .get("modules")?
        .get(module_type)?
        .as_object()
}

/// Marks the rows whose condition (registry `when`, `requires` of a Module option) is false:
/// [`Field::inactive`] says why. `key_of_reference` maps a reference in the condition to a row's
/// key; an inactive row no longer has a value, so those that depend on it are inactive in turn
/// ("Hide delay" goes with "Auto-hide").
fn mark_inactive(
    fields: Vec<(Field, Option<String>)>,
    key_of_reference: impl Fn(&str) -> Option<String>,
) -> Vec<Field> {
    let texts: HashMap<String, String> = fields
        .iter()
        .map(|(field, _)| (field.key.clone(), field.effective_text()))
        .collect();
    // What a reason names: the label of the row that decides, and the labels of its values.
    let deciders: HashMap<String, (String, Vec<(String, String)>)> = fields
        .iter()
        .map(|(field, _)| {
            (
                field.key.clone(),
                (field.label.clone(), field.choices.clone()),
            )
        })
        .collect();
    let mut inactive: HashSet<String> = HashSet::new();
    let mut rows = Vec::with_capacity(fields.len());
    for (mut field, condition) in fields {
        // The row its condition reads is its parent, whether the condition holds or not.
        field.parent = condition
            .as_deref()
            .and_then(first_reference)
            .and_then(|reference| key_of_reference(&reference))
            .filter(|key| *key != field.key && texts.contains_key(key));
        let holds = condition.as_deref().is_none_or(|expression| {
            evaluate_when(expression, &|reference| {
                Ok(key_of_reference(reference)
                    .filter(|key| !inactive.contains(key))
                    .and_then(|key| texts.get(&key).cloned()))
            })
            .unwrap_or(true)
        });
        if !holds {
            inactive.insert(field.key.clone());
            field.inactive = Some(inactive_reason(
                condition.as_deref().unwrap_or_default(),
                |reference| key_of_reference(reference).and_then(|key| deciders.get(&key).cloned()),
            ));
        }
        rows.push(field);
    }
    rows
}

/// The setting a condition reads first: `dock.collapsed-hint` in `dock.collapsed-hint = handle`,
/// `show` in `show = all or pinned`, `x` in `!x`. Every condition of the registry reads one setting.
fn first_reference(expression: &str) -> Option<String> {
    let expression = expression.trim().trim_start_matches('!').trim_start();
    let end = expression
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')))
        .unwrap_or(expression.len());
    (end > 0).then(|| expression[..end].to_owned())
}

/// What a row whose condition fails says in the place of its control when nothing more precise
/// can be read from the condition.
pub const INACTIVE_HERE: &str = "Not available here";

/// Why a row whose condition `expression` fails does not apply, in the words of the row that
/// decides: `Needs Auto-hide on`, `Needs Reserve screen space off`, `Needs Show set to All or
/// Pinned`, `Not with Material set to No material`. The grammar is the registry's
/// ([`evaluate_when`]); `decider` gives the label of a referenced row and the labels of its values.
fn inactive_reason(
    expression: &str,
    decider: impl Fn(&str) -> Option<(String, Vec<(String, String)>)>,
) -> String {
    let expression = expression.trim();
    let is_id = |text: &str| {
        !text.is_empty()
            && text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    };
    // `<id>` and `!<id>`: a switch.
    let (negated, bare) = match expression.strip_prefix('!') {
        Some(rest) => (true, rest.trim()),
        None => (false, expression),
    };
    if is_id(bare) {
        return match decider(bare) {
            Some((label, _)) => format!("Needs {label} {}", if negated { "off" } else { "on" }),
            None => INACTIVE_HERE.to_owned(),
        };
    }
    let Some(id_end) =
        expression.find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')))
    else {
        return INACTIVE_HERE.to_owned();
    };
    let (reference, rest) = expression.split_at(id_end);
    let rest = rest.trim_start();
    let (wanted, raw): (bool, Vec<&str>) = if let Some(value) = rest.strip_prefix("!=") {
        (false, vec![value.trim()])
    } else if let Some(value) = rest.strip_prefix("==") {
        (true, vec![value.trim()])
    } else if let Some(list) = rest
        .strip_prefix("in")
        .map(str::trim_start)
        .and_then(|list| list.strip_prefix('['))
        .and_then(|list| list.strip_suffix(']'))
    {
        (true, list.split(',').map(str::trim).collect())
    } else if let Some(values) = rest.strip_prefix('=') {
        (true, values.split(" or ").map(str::trim).collect())
    } else {
        return INACTIVE_HERE.to_owned();
    };
    let Some((label, choices)) = decider(reference) else {
        return INACTIVE_HERE.to_owned();
    };
    let raw: Vec<&str> = raw.into_iter().filter(|value| !value.is_empty()).collect();
    // A switch reads `on` / `off`, whichever way the condition is written.
    if let [value @ ("true" | "false")] = raw.as_slice() {
        let on = (*value == "true") == wanted;
        return format!("Needs {label} {}", if on { "on" } else { "off" });
    }
    let words: Vec<String> = raw
        .into_iter()
        .map(|value| {
            choices
                .iter()
                .find(|(key, _)| key == value)
                .map_or_else(|| value.to_owned(), |(_, label)| label.clone())
        })
        .collect();
    if words.is_empty() {
        return INACTIVE_HERE.to_owned();
    }
    let words = words.join(" or ");
    if wanted {
        format!("Needs {label} set to {words}")
    } else {
        format!("Not with {label} set to {words}")
    }
}

/// The editable properties of an instance (screen, edge, height, reservation, hiding…), in
/// registry order, with their inheritance from `defaults.<type>`. Rows whose condition
/// (`when`) is false are omitted.
pub fn instance_fields(
    registry: &Registry,
    config: &Value,
    kind: ObjectKind,
    name: &str,
) -> Vec<Field> {
    active(instance_rows(registry, config, kind, name))
}

/// The rows a `*_fields` function returns: those of `rows` that apply now.
fn active(mut rows: Vec<Field>) -> Vec<Field> {
    rows.retain(|field| field.inactive.is_none());
    rows
}

/// [`instance_fields`] with the rows that do not apply now, each with its reason
/// ([`Field::inactive`]).
pub fn instance_rows(
    registry: &Registry,
    config: &Value,
    kind: ObjectKind,
    name: &str,
) -> Vec<Field> {
    presented(
        registry,
        kind,
        instance_raw_rows(registry, config, kind, name),
    )
}

/// The rows of an instance as the configuration stores them, each with its condition: the two
/// switches of a Dock's Visibility are still apart here.
fn instance_raw_rows(
    registry: &Registry,
    config: &Value,
    kind: ObjectKind,
    name: &str,
) -> Vec<(Field, Option<String>)> {
    let type_key = kind.type_key();
    let prefix = format!("{type_key}.");
    let defaults_prefix = format!("{type_key}.defaults.");
    let surface = find_instance(config, kind, name).and_then(Value::as_object);
    let defaults = defaults_of(config, kind);
    let mut fields: Vec<(Field, Option<String>)> = Vec::new();
    for param in registry.params() {
        if param.document != "config"
            || !param.id.starts_with(&prefix)
            || param.id.starts_with(&defaults_prefix)
            || matches!(param.kind.as_str(), "module_list" | "pinned_list")
        {
            continue;
        }
        let key = key_of(param);
        if NOT_PROPERTIES.contains(&key.as_str()) {
            continue;
        }
        let explicit = surface.and_then(|surface| surface.get(&key)).cloned();
        let default_param = registry.params().iter().find(|candidate| {
            candidate.id.starts_with(&defaults_prefix) && key_of(candidate) == key
        });
        let (inherits, inherited) = match default_param {
            Some(default_param) => (
                true,
                defaults
                    .and_then(|defaults| defaults.get(&key))
                    .cloned()
                    .or_else(|| product_default(default_param)),
            ),
            None => (false, product_default(param)),
        };
        let mut field = Field::of(param, explicit, inherited, inherits);
        field.description = field.description.map(|help| objectify(&help));
        field.hint = property_hint(kind, &field.key);
        fields.push((field, param.when.clone()));
    }
    if kind == ObjectKind::StatusBar
        && defaults.is_none_or(|defaults| !defaults.contains_key("thickness"))
    {
        height_follows_band(&mut fields);
    }
    fields
}

/// What the rows of a Status bar or a Dock become on screen: the rows whose condition fails carry
/// their reason, a Dock's two switches read as one `Visibility` ([`fold_visibility`]), and the
/// reserved space of a Status bar says whether it follows the thickness.
fn presented(
    registry: &Registry,
    kind: ObjectKind,
    fields: Vec<(Field, Option<String>)>,
) -> Vec<Field> {
    let conditions: Vec<(String, Option<String>)> = fields
        .iter()
        .map(|(field, when)| (field.key.clone(), when.clone()))
        .collect();
    let key_of_reference = |id: &str| registry.param(id).map(key_of);
    let mut rows = mark_inactive(fields, key_of_reference);
    match kind {
        ObjectKind::Dock => fold_visibility(&mut rows, &conditions, key_of_reference),
        ObjectKind::StatusBar => tell_reserve_follows(&mut rows),
    }
    rows
}

/// The type default values ("Defaults" of each type), in registry order:
/// the explicit value is that of `defaults.<type>`, the inherited value is the product
/// constant, which a row displays when nothing is written (no suffix).
pub fn defaults_fields(registry: &Registry, config: &Value, kind: ObjectKind) -> Vec<Field> {
    active(defaults_rows(registry, config, kind))
}

/// [`defaults_fields`] with the rows that do not apply now, each with its reason
/// ([`Field::inactive`]).
pub fn defaults_rows(registry: &Registry, config: &Value, kind: ObjectKind) -> Vec<Field> {
    presented(registry, kind, defaults_raw_rows(registry, config, kind))
}

/// The type default values as the configuration stores them, each with its condition.
fn defaults_raw_rows(
    registry: &Registry,
    config: &Value,
    kind: ObjectKind,
) -> Vec<(Field, Option<String>)> {
    let defaults_prefix = format!("{}.defaults.", kind.type_key());
    let defaults = defaults_of(config, kind);
    let mut fields: Vec<_> = registry
        .params()
        .iter()
        .filter(|param| param.document == "config" && param.id.starts_with(&defaults_prefix))
        .map(|param| {
            let key = key_of(param);
            let explicit = defaults.and_then(|defaults| defaults.get(&key)).cloned();
            let mut field = Field::of(param, explicit, product_default(param), false);
            field.description = field.description.map(|help| objectify(&help));
            field.hint = property_hint(kind, &field.key);
            (field, param.when.clone())
        })
        .collect();
    if kind == ObjectKind::StatusBar {
        height_follows_band(&mut fields);
    }
    fields
}

/// A Status bar without a height fills its band (`thickness_or_default` of the core): the
/// inherited height displayed is the effective band, except a null band (floating bar, product
/// constant).
fn height_follows_band<W>(fields: &mut [(Field, W)]) {
    let band = fields
        .iter()
        .find(|(field, _)| field.key == "reserved")
        .and_then(|(field, _)| field.effective().cloned())
        .filter(|band| band.as_f64().is_some_and(|band| band > 0.));
    if let Some((field, _)) = fields
        .iter_mut()
        .find(|(field, _)| field.key == "thickness")
        && let Some(band) = band
    {
        field.inherited = Some(band);
    }
}

// ---------------------------------------------------------------------------------------------
// A Dock's Visibility
// ---------------------------------------------------------------------------------------------

/// The key of a Dock's `Visibility` row. Not a configuration key: the row presents the two stored
/// switches `on_top` and `auto_hide`, which keep their format (no migration), and writing it writes
/// them ([`crate::options::write_row`]). The reservation (`reserves_space`) is a row of its own:
/// every place a Dock takes can say whether it reserves its strip.
pub const VISIBILITY: &str = "visibility";
/// `Always on top`: the Dock stays above the windows.
pub const VISIBILITY_ALWAYS: &str = "always";
/// `Windows can cover`: the Dock sits under the windows, which pass over it.
pub const VISIBILITY_COVER: &str = "cover";
/// `Auto-hide`: the Dock slides away and comes out above the windows when the pointer comes back.
pub const VISIBILITY_AUTO_HIDE: &str = "auto_hide";
/// The stored switch that reserves the Dock's strip: its own row, under `Visibility`.
pub const RESERVES_SPACE: &str = "reserves_space";
/// The stored switch that keeps the Dock above the windows.
pub const ON_TOP: &str = "on_top";
/// The stored switch that hides the Dock.
pub const AUTO_HIDE: &str = "auto_hide";

/// The three positions of `Visibility`, in order, with their label and the sentence that explains
/// each to a newcomer.
pub const VISIBILITY_CHOICES: [(&str, &str, &str); 3] = [
    (
        VISIBILITY_ALWAYS,
        "Always on top",
        "The Dock stays above every window.",
    ),
    (
        VISIBILITY_COVER,
        "Windows can cover",
        "Windows can go over the Dock; it shows again with the desktop.",
    ),
    (
        VISIBILITY_AUTO_HIDE,
        "Auto-hide",
        "The Dock slides away and comes back above the windows when the pointer reaches the screen edge.",
    ),
];

/// The position the two switches make: hiding wins, as the shell reads them (an auto-hiding Dock
/// comes out above the windows whatever `on_top` says).
pub fn visibility_of(on_top: bool, auto_hide: bool) -> &'static str {
    match (on_top, auto_hide) {
        (_, true) => VISIBILITY_AUTO_HIDE,
        (true, false) => VISIBILITY_ALWAYS,
        (false, false) => VISIBILITY_COVER,
    }
}

/// The two switches a position writes: `on_top` (`None` under `Auto-hide`, which does not read it
/// and leaves it as it is) and `auto_hide`; `None` for an unknown position.
pub fn switches_of(position: &str) -> Option<(Option<bool>, bool)> {
    match position {
        VISIBILITY_ALWAYS => Some((Some(true), false)),
        VISIBILITY_COVER => Some((Some(false), false)),
        VISIBILITY_AUTO_HIDE => Some((None, true)),
        _ => None,
    }
}

/// A stored switch: its written value, else `default`.
pub(crate) fn switch_or(value: Option<&Value>, default: bool) -> bool {
    match value {
        Some(Value::Bool(on)) => *on,
        Some(Value::String(text)) => text.trim() == "true",
        _ => default,
    }
}

/// The value a switch of a Dock's `Visibility` has without anything written: on top, not hidden.
pub(crate) fn switch_default(key: &str) -> bool {
    key == ON_TOP
}

/// The label of a position.
fn visibility_label(position: &str) -> &'static str {
    VISIBILITY_CHOICES
        .iter()
        .find(|(value, ..)| *value == position)
        .map_or("", |(_, label, _)| *label)
}

/// What a Dock's `Visibility` reads at one place: for each stored switch (`on_top`, then
/// `auto_hide`), its written value and the value it has without one. `None` when the place has no
/// such rows (not a Dock, an instance the configuration does not hold).
pub fn dock_switches(
    registry: &Registry,
    config: &Value,
    instance: Option<&str>,
) -> Option<[(Option<Value>, Option<Value>); 2]> {
    let rows = match instance {
        Some(name) => {
            find_instance(config, ObjectKind::Dock, name)?;
            instance_raw_rows(registry, config, ObjectKind::Dock, name)
        }
        None => defaults_raw_rows(registry, config, ObjectKind::Dock),
    };
    let part = |key: &str| {
        rows.iter()
            .find(|(field, _)| field.key == key)
            .map(|(field, _)| (field.explicit.clone(), field.inherited.clone()))
    };
    Some([part(ON_TOP)?, part(AUTO_HIDE)?])
}

/// Whether the Dock `name` hides by itself in `config`: its `Visibility` reads `Auto-hide`, its own
/// values first, then the ones it inherits. What the eye of its page keeps in view while the page is
/// open.
pub fn dock_hides(registry: &Registry, config: &Value, name: &str) -> bool {
    let Some([on_top, hides]) = dock_switches(registry, config, Some(name)) else {
        return false;
    };
    let on = |(explicit, inherited): (Option<Value>, Option<Value>), key: &str| {
        switch_or(
            explicit.as_ref().or(inherited.as_ref()),
            switch_default(key),
        )
    };
    visibility_of(on(on_top, ON_TOP), on(hides, AUTO_HIDE)) == VISIBILITY_AUTO_HIDE
}

/// The narrowest and widest Launcher card, and the one it has by default (`launcher.width`).
const LAUNCHER_WIDTH: (u32, u32, u32) = (400, 960, 560);

/// What the page of `object` holds open on the desktop while it is open, on its part `part`:
/// on the `Popups` page a popup of the surface the part edits, or else of the kind `reach` narrows to
/// (`All popups` and the Flyout: a Flyout; the Panel: a Panel; the Overlay: an Overlay, which the shell
/// shows smaller than the screen it would cover); on the
/// Launcher's page the Launcher with the card width of `config`, when `config` turns it on as a card
/// (a fullscreen Launcher would cover the screen too). Nothing for any other page.
pub fn page_sample(
    object: &crate::carve::Object,
    part: Option<&str>,
    reach: &crate::carve::Reach,
    config: &Value,
) -> Option<(loof_ipc::pick::SampleKind, Option<u32>)> {
    use loof_ipc::pick::SampleKind;
    match object {
        crate::carve::Object::Popups => {
            // The part names its surface; a part common to every popup, or none, takes the kind
            // the page narrows to (the line `Panel` of the sidebar).
            let surface = part
                .and_then(|part| part.strip_prefix("surfaces."))
                .map(|rest| rest.split('.').next().unwrap_or(rest))
                .filter(|kind| *kind != "common")
                .or(match reach {
                    crate::carve::Reach::Narrow(kind) => Some(kind.as_str()),
                    crate::carve::Reach::Parent => None,
                });
            let under = |kind: &str| surface == Some(kind);
            if under("overlay") {
                Some((SampleKind::Overlay, None))
            } else if under("panel") {
                Some((SampleKind::Panel, None))
            } else {
                Some((SampleKind::Flyout, None))
            }
        }
        crate::carve::Object::Launcher => {
            let launcher = config.get("launcher");
            let on = launcher
                .and_then(|launcher| launcher.get("enabled"))
                .and_then(Value::as_bool)
                == Some(true);
            let card = launcher
                .and_then(|launcher| launcher.get("presentation"))
                .and_then(Value::as_str)
                != Some("fullscreen");
            let (least, most, default) = LAUNCHER_WIDTH;
            let width = launcher
                .and_then(|launcher| launcher.get("width"))
                .and_then(Value::as_u64)
                .map_or(default, |width| {
                    u32::try_from(width).unwrap_or(most).clamp(least, most)
                });
            (on && card).then_some((SampleKind::Launcher, Some(width)))
        }
        _ => None,
    }
}

/// Folds a Dock's two stored switches (`on_top`, `auto_hide`) into the one `Visibility` row, where
/// the first of them stood, and words the reason of the rows they decide in its terms: `Needs
/// Visibility set to Auto-hide` rather than `Needs Auto-hide on`, since the switches are not shown.
/// A row that depends on one of those rows in turn (the handle width on the collapsed hint, the
/// reserved space on `Reserve screen space` under `Auto-hide`) takes the same reason: Visibility is
/// what the user changes to bring it back.
fn fold_visibility(
    rows: &mut Vec<Field>,
    conditions: &[(String, Option<String>)],
    key_of_reference: impl Fn(&str) -> Option<String>,
) {
    let Some(at) = rows.iter().position(|field| field.key == ON_TOP) else {
        return;
    };
    let Some(hide_at) = rows.iter().position(|field| field.key == AUTO_HIDE) else {
        return;
    };
    let (on_top, hides) = (&rows[at], &rows[hide_at]);
    let effective = |field: &Field| switch_or(field.effective(), switch_default(&field.key));
    let inherited = |field: &Field| switch_or(field.inherited.as_ref(), switch_default(&field.key));
    let explicit = (on_top.explicit.is_some() || hides.explicit.is_some())
        .then(|| Value::from(visibility_of(effective(on_top), effective(hides))));
    let id = on_top.id.strip_suffix("on-top").map_or_else(
        || format!("dock.{VISIBILITY}"),
        |prefix| format!("{prefix}{VISIBILITY}"),
    );
    let visibility = Field {
        id,
        key: VISIBILITY.to_owned(),
        label: "Visibility".to_owned(),
        kind: "enum".to_owned(),
        choices: VISIBILITY_CHOICES
            .iter()
            .map(|(value, label, _)| ((*value).to_owned(), (*label).to_owned()))
            .collect(),
        choice_descriptions: VISIBILITY_CHOICES
            .iter()
            .map(|(value, _, sentence)| ((*value).to_owned(), (*sentence).to_owned()))
            .collect(),
        min: None,
        max: None,
        step: None,
        slider_max: None,
        slider_step: None,
        unit: None,
        max_length: None,
        description: None,
        hint: Some("Whether windows can go over the Dock.".to_owned()),
        warning: None,
        explicit,
        inherited: Some(Value::from(visibility_of(
            inherited(on_top),
            inherited(hides),
        ))),
        inherits: on_top.inherits,
        visual: false,
        repeatable: false,
        required: false,
        group: None,
        live: on_top.live && hides.live,
        inactive: None,
        parent: None,
    };
    // The positions under which a condition on one of the switches holds. `Auto-hide` reads as on
    // top: the Dock comes out above the windows.
    let positions_for = |expression: &str| -> Option<Vec<&'static str>> {
        let references_a_switch = std::cell::Cell::new(false);
        let holding: Vec<&'static str> = VISIBILITY_CHOICES
            .iter()
            .filter(|(position, ..)| {
                let (on_top, hides) = switches_of(position).unwrap_or_default();
                evaluate_when(expression, &|reference| {
                    Ok(match key_of_reference(reference).as_deref() {
                        Some(ON_TOP) => {
                            references_a_switch.set(true);
                            Some(on_top.unwrap_or(true).to_string())
                        }
                        Some(AUTO_HIDE) => {
                            references_a_switch.set(true);
                            Some(hides.to_string())
                        }
                        _ => None,
                    })
                })
                .unwrap_or(false)
            })
            .map(|(position, ..)| *position)
            .collect();
        (references_a_switch.get() && !holding.is_empty()).then_some(holding)
    };
    let condition_of = |key: &str| {
        conditions
            .iter()
            .find(|(candidate, _)| candidate == key)
            .and_then(|(_, when)| when.clone())
    };
    // First the rows a switch decides, then the rows that wait on one of those, whatever their
    // order (the reserved space comes before `Reserve screen space` in the registry).
    let mut reasons: HashMap<String, String> = HashMap::new();
    for row in rows.iter_mut() {
        if row.inactive.is_none() {
            continue;
        }
        let Some(positions) = condition_of(&row.key).and_then(|when| positions_for(&when)) else {
            continue;
        };
        let reason = format!(
            "Needs Visibility set to {}",
            positions
                .iter()
                .map(|position| visibility_label(position))
                .collect::<Vec<_>>()
                .join(" or ")
        );
        reasons.insert(row.key.clone(), reason.clone());
        row.inactive = Some(reason);
    }
    loop {
        let mut more = false;
        for row in rows.iter_mut() {
            if reasons.contains_key(&row.key) {
                continue;
            }
            let Some(reason) = condition_of(&row.key).and_then(|when| {
                condition_references(&when)
                    .into_iter()
                    .filter_map(|reference| key_of_reference(&reference))
                    .find_map(|key| reasons.get(&key).cloned())
            }) else {
                continue;
            };
            reasons.insert(row.key.clone(), reason.clone());
            row.inactive = Some(reason);
            more = true;
        }
        if !more {
            break;
        }
    }
    let (first, second) = (at.min(hide_at), at.max(hide_at));
    rows.remove(second);
    rows[first] = visibility;
    // What one of the two switches decided hangs under the row that stands for them.
    for row in rows.iter_mut() {
        if matches!(row.parent.as_deref(), Some(ON_TOP | AUTO_HIDE)) {
            row.parent = Some(VISIBILITY.to_owned());
        }
    }
}

/// The setting identifiers a condition reads (`dock.collapsed-hint` in
/// `dock.collapsed-hint = handle`).
fn condition_references(expression: &str) -> Vec<String> {
    expression
        .split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')))
        .filter(|word| word.contains('.'))
        .map(str::to_owned)
        .collect()
}

// ---------------------------------------------------------------------------------------------
// A Status bar's reserve follows its thickness
// ---------------------------------------------------------------------------------------------

/// The reserved space of a Status bar follows its thickness: both have the same effective value,
/// and the bar reserves a strip (`0` lets it float). While it does, changing the thickness changes
/// the reserve with it ([`crate::options::write_row`]); the core keeps two independent values,
/// Settings keeps them together until the user sets the reserve apart.
pub fn reserve_follows_thickness(fields: &[Field]) -> bool {
    let number = |key: &str| {
        fields
            .iter()
            .find(|field| field.key == key)
            .and_then(Field::effective)
            .and_then(Value::as_f64)
    };
    match (number("thickness"), number("reserved")) {
        (Some(thickness), Some(reserved)) => {
            reserved > 0. && (thickness - reserved).abs() < f64::EPSILON * 64.
        }
        _ => false,
    }
}

/// The hints of a Status bar's thickness and reserve say whether the reserve follows.
fn tell_reserve_follows(rows: &mut [Field]) {
    let follows = reserve_follows_thickness(rows);
    for row in rows.iter_mut() {
        match row.key.as_str() {
            "thickness" => {
                row.hint = Some(if follows {
                    "How thick the bar is. The reserved space follows it.".to_owned()
                } else {
                    "How thick the bar is.".to_owned()
                });
            }
            "reserved" => {
                row.hint = Some(if follows {
                    "Follows Thickness until you set it apart.".to_owned()
                } else {
                    "Set apart from Thickness. Give it the same value to make it follow again."
                        .to_owned()
                });
            }
            _ => {}
        }
    }
}

/// The Modules that the object type hosts (`applies_to`), or all of them.
pub fn module_types(schema: &ConfigSchema, kind: Option<ObjectKind>) -> Vec<&ConfigModule> {
    schema.module_catalog(kind.map(ObjectKind::type_key))
}

/// The options of a Module type.
///
/// - With `occurrence`: the options of an occurrence placed in an instance. The explicit value
///   is that of the occurrence, the inherited value comes from `defaults.modules.<type>` ("Module
///   defaults"), then from the product constant. `surface` filters the options specific to an
///   object type (`applies_to`).
/// - Without `occurrence`: the defaults of the Module type themselves. The explicit value is that
///   of `defaults.modules.<type>`, the inherited value the product constant.
///
/// Options whose condition (`requires`) is false are omitted.
pub fn module_fields(
    registry: &Registry,
    schema: &ConfigSchema,
    config: &Value,
    module_type: &str,
    occurrence: Option<&Map<String, Value>>,
    surface: Option<ObjectKind>,
) -> Vec<Field> {
    active(module_rows(
        registry,
        schema,
        config,
        module_type,
        occurrence,
        surface,
    ))
}

/// [`module_fields`] with the options that do not apply now, each with its reason
/// ([`Field::inactive`]).
pub fn module_rows(
    registry: &Registry,
    schema: &ConfigSchema,
    config: &Value,
    module_type: &str,
    occurrence: Option<&Map<String, Value>>,
    surface: Option<ObjectKind>,
) -> Vec<Field> {
    module_rows_at(
        registry,
        schema,
        config,
        module_type,
        match occurrence {
            Some(options) => ModuleSource::Occurrence(options),
            None => ModuleSource::TypeDefaults,
        },
        surface,
    )
}

/// The options of a Module type at the level `defaults.<kind>.modules.<type>`: the defaults of the
/// module in every Dock, or in every Bar. The explicit value is the one written at that
/// level, the inherited value comes from `defaults.modules.<type>`, then from the product constant.
pub fn kind_module_fields(
    registry: &Registry,
    schema: &ConfigSchema,
    config: &Value,
    module_type: &str,
    kind: ObjectKind,
) -> Vec<Field> {
    active(kind_module_rows(
        registry,
        schema,
        config,
        module_type,
        kind,
    ))
}

/// [`kind_module_fields`] with the options that do not apply now.
pub fn kind_module_rows(
    registry: &Registry,
    schema: &ConfigSchema,
    config: &Value,
    module_type: &str,
    kind: ObjectKind,
) -> Vec<Field> {
    module_rows_at(
        registry,
        schema,
        config,
        module_type,
        ModuleSource::KindDefaults,
        Some(kind),
    )
}

/// Where the explicit value of the rows of a Module type is read.
enum ModuleSource<'a> {
    /// `defaults.modules.<type>`.
    TypeDefaults,
    /// `defaults.<kind>.modules.<type>`, the kind being the `surface`.
    KindDefaults,
    /// The options of an occurrence.
    Occurrence(&'a Map<String, Value>),
}

fn module_rows_at(
    registry: &Registry,
    schema: &ConfigSchema,
    config: &Value,
    module_type: &str,
    source: ModuleSource<'_>,
    surface: Option<ObjectKind>,
) -> Vec<Field> {
    let user_defaults = module_defaults_of(config, module_type);
    let kind_defaults = surface.and_then(|kind| kind_module_defaults_of(config, kind, module_type));
    let mut all: Vec<(Field, Option<String>)> = Vec::new();
    for param in registry.params() {
        if param.document != "config" {
            continue;
        }
        let Some(path) = config_path(registry, param) else {
            continue;
        };
        if path.len() != 4 || path[1] != "modules" || path[2] != module_type {
            continue;
        }
        let key = path[3].clone();
        let definition = schema.module_parameter(module_type, &key);
        if let (Some(kind), Some(applies_to)) = (
            surface,
            definition.and_then(|definition| definition.applies_to.as_deref()),
        ) && !applies_to.split(',').any(|part| part == kind.type_key())
        {
            continue;
        }
        let user_default = user_defaults.and_then(|defaults| defaults.get(&key).cloned());
        let kind_default = kind_defaults.and_then(|defaults| defaults.get(&key).cloned());
        let field = match &source {
            ModuleSource::Occurrence(options) => Field::of(
                param,
                options.get(&key).cloned(),
                kind_default
                    .or(user_default)
                    .or_else(|| product_default(param)),
                true,
            ),
            ModuleSource::KindDefaults => Field::of(
                param,
                kind_default,
                user_default.or_else(|| product_default(param)),
                false,
            ),
            ModuleSource::TypeDefaults => {
                Field::of(param, user_default, product_default(param), false)
            }
        };
        all.push((
            field,
            definition.and_then(|definition| definition.requires.clone()),
        ));
    }
    // `requires` is written with bare option keys (`group_pinned = start or end`).
    mark_inactive(all, |reference| Some(reference.to_owned()))
}

/// The title of the section that holds a Module's options without a `group`.
pub const UNGROUPED_OPTIONS: &str = "Options";

/// A Module's options sorted into their Settings sections, the same in Module defaults and in a
/// Module's inspector: the options without a group first, under [`UNGROUPED_OPTIONS`], then one
/// section per group, in the order its first option comes. Each section keeps the order of its
/// options; a section with no option left (hidden by a condition) is not listed.
pub fn option_sections(fields: &[Field]) -> Vec<(&str, Vec<&Field>)> {
    let mut sections: Vec<(&str, Vec<&Field>)> = Vec::new();
    let ungrouped: Vec<&Field> = fields
        .iter()
        .filter(|field| field.group.is_none())
        .collect();
    if !ungrouped.is_empty() {
        sections.push((UNGROUPED_OPTIONS, ungrouped));
    }
    for field in fields {
        let Some(group) = field.group.as_deref() else {
            continue;
        };
        match sections.iter_mut().find(|(title, _)| *title == group) {
            Some((_, options)) => options.push(field),
            None => sections.push((group, vec![field])),
        }
    }
    sections
}

// ---------------------------------------------------------------------------------------------
// Writes
// ---------------------------------------------------------------------------------------------

/// The JSON value that `raw` writes for a row (registry `kind`).
pub fn value_of(field: &Field, raw: &str) -> Result<Value, ParamError> {
    json_of(&field.kind, &field.id, raw)
}

/// An integer is written as a float when the document already carries one at that place (the core
/// returns `110.0` for an `f32`): going back to the baseline value gives a clean draft again.
fn styled(value: Value, existing: Option<&Value>, baseline: Option<&Value>) -> Value {
    let Value::Number(number) = &value else {
        return value;
    };
    let float_in_document = [existing, baseline]
        .into_iter()
        .flatten()
        .any(|other| matches!(other, Value::Number(n) if n.is_f64()));
    if float_in_document
        && number.is_i64()
        && let Some(float) = number.as_f64().and_then(Number::from_f64)
    {
        return Value::Number(float);
    }
    value
}

/// Writes or removes a key of a table. A value equal to the one already there changes nothing.
fn assign(
    table: &mut Map<String, Value>,
    key: &str,
    value: Option<Value>,
    baseline: Option<&Value>,
) {
    match value {
        None => {
            table.remove(key);
        }
        Some(value) => {
            let existing = table.get(key);
            if existing.is_some_and(|existing| loosely_equal(existing, &value)) {
                return;
            }
            let value = styled(value, existing, baseline);
            table.insert(key.to_owned(), value);
        }
    }
}

/// Removes from `defaults` the tables that the write emptied, except those the baseline carries
/// empty itself: the draft becomes clean again when the last override disappears, and it never
/// writes an empty table that the baseline did not have. A table the baseline carried *filled*
/// therefore also disappears when it is emptied: after a Save, the baseline contains
/// `[defaults.modules.<type>]` with the option; removing it must not leave the table empty, which
/// the core would keep as is and which would make the file differ from the one before the Save.
fn prune_defaults(config: &mut Value, baseline: &Value) {
    let empty_in_baseline = |path: &[&str]| -> bool {
        let mut current = baseline;
        for key in path {
            match current.get(key) {
                Some(next) => current = next,
                None => return false,
            }
        }
        current.as_object().is_some_and(Map::is_empty)
    };
    let Some(defaults) = config.get_mut("defaults").and_then(Value::as_object_mut) else {
        return;
    };
    if let Some(modules) = defaults.get_mut("modules").and_then(Value::as_object_mut) {
        let empty: Vec<String> = modules
            .iter()
            .filter(|(_, table)| table.as_object().is_some_and(Map::is_empty))
            .map(|(name, _)| name.clone())
            .filter(|name| !empty_in_baseline(&["defaults", "modules", name]))
            .collect();
        for name in empty {
            modules.remove(&name);
        }
    }
    // `defaults.<kind>.modules.<type>`, then `defaults.<kind>.modules`.
    for kind in ["bar", "dock"] {
        let Some(kind_table) = defaults.get_mut(kind).and_then(Value::as_object_mut) else {
            continue;
        };
        if let Some(modules) = kind_table.get_mut("modules").and_then(Value::as_object_mut) {
            let empty: Vec<String> = modules
                .iter()
                .filter(|(_, table)| table.as_object().is_some_and(Map::is_empty))
                .map(|(name, _)| name.clone())
                .filter(|name| !empty_in_baseline(&["defaults", kind, "modules", name]))
                .collect();
            for name in empty {
                modules.remove(&name);
            }
        }
        let modules_empty = kind_table
            .get("modules")
            .and_then(Value::as_object)
            .is_some_and(Map::is_empty);
        if modules_empty && !empty_in_baseline(&["defaults", kind, "modules"]) {
            kind_table.remove("modules");
        }
    }
    for table in ["bar", "dock", "modules"] {
        let empty = defaults
            .get(table)
            .and_then(Value::as_object)
            .is_some_and(Map::is_empty);
        if empty && !empty_in_baseline(&["defaults", table]) {
            defaults.remove(table);
        }
    }
    if defaults.is_empty()
        && !empty_in_baseline(&["defaults"])
        && let Some(object) = config.as_object_mut()
    {
        object.remove("defaults");
    }
}

fn defaults_table<'a>(config: &'a mut Value, path: &[&str]) -> &'a mut Map<String, Value> {
    if !config.is_object() {
        *config = Value::Object(Map::new());
    }
    let mut current = config;
    for key in std::iter::once("defaults").chain(path.iter().copied()) {
        let object = current.as_object_mut().expect("an object");
        let next = object
            .entry(key.to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
        if !next.is_object() {
            *next = Value::Object(Map::new());
        }
        current = next;
    }
    current.as_object_mut().expect("an object")
}

fn baseline_at<'a>(baseline: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(baseline, |value, key| value.get(key))
}

/// Writes (`Some`) or removes (`None`, the instance inherits again) a property of an instance.
/// Returns `false` if the instance does not exist.
pub fn set_instance_field(
    config: &mut Value,
    baseline: &Value,
    kind: ObjectKind,
    name: &str,
    key: &str,
    value: Option<Value>,
) -> bool {
    let baseline_value = find_instance(baseline, kind, name).and_then(|surface| surface.get(key));
    let Some(instance) = find_instance_mut(config, kind, name) else {
        return false;
    };
    assign(instance, key, value, baseline_value);
    true
}

/// Writes (`Some`) or removes (`None`, the product constant applies again) a type default
/// value.
pub fn set_default_field(
    config: &mut Value,
    baseline: &Value,
    kind: ObjectKind,
    key: &str,
    value: Option<Value>,
) {
    let baseline_value = baseline_at(baseline, &["defaults", kind.type_key(), key]);
    if value.is_none() && defaults_of(config, kind).is_none_or(|table| !table.contains_key(key)) {
        return;
    }
    assign(
        defaults_table(config, &[kind.type_key()]),
        key,
        value,
        baseline_value,
    );
    prune_defaults(config, baseline);
}

/// Removes all the default values of a type: the product constants apply
/// again ("Restore product defaults").
pub fn restore_defaults(config: &mut Value, baseline: &Value, kind: ObjectKind) {
    // The options of the modules of this kind (`defaults.<kind>.modules`) are not the
    // object's: they stay.
    if let Some(defaults) = config.get_mut("defaults").and_then(Value::as_object_mut) {
        let modules = defaults
            .get_mut(kind.type_key())
            .and_then(Value::as_object_mut)
            .and_then(|own| own.remove("modules"));
        defaults.remove(kind.type_key());
        if let Some(modules) = modules {
            defaults.insert(
                kind.type_key().to_owned(),
                Value::Object([("modules".to_owned(), modules)].into_iter().collect()),
            );
        }
    }
    prune_defaults(config, baseline);
}

/// The number of default values of a type that differ from the product constant. A written
/// value equal to the constant changes nothing: it does not count.
pub fn default_override_count(registry: &Registry, config: &Value, kind: ObjectKind) -> usize {
    changed_count(&defaults_fields(registry, config, kind))
}

/// The number of rows whose override differs from the inherited value.
pub fn changed_count(fields: &[Field]) -> usize {
    fields
        .iter()
        .filter(|field| field.differs_from_inherited())
        .count()
}

/// Writes or removes a Module type default (`defaults.modules.<type>.<key>`).
pub fn set_module_default(
    config: &mut Value,
    baseline: &Value,
    module_type: &str,
    key: &str,
    value: Option<Value>,
) {
    let baseline_value = baseline_at(baseline, &["defaults", "modules", module_type, key]);
    if value.is_none()
        && module_defaults_of(config, module_type).is_none_or(|t| !t.contains_key(key))
    {
        return;
    }
    assign(
        defaults_table(config, &["modules", module_type]),
        key,
        value,
        baseline_value,
    );
    prune_defaults(config, baseline);
}

/// Writes or removes a Module type's value in every Dock, or every Bar
/// (`defaults.<kind>.modules.<type>.<key>`). A value brought back to the reference leaves
/// the draft clean: the tables that the write emptied go.
pub fn set_kind_module_default(
    config: &mut Value,
    baseline: &Value,
    kind: ObjectKind,
    module_type: &str,
    key: &str,
    value: Option<Value>,
) {
    let baseline_value = baseline_at(
        baseline,
        &["defaults", kind.type_key(), "modules", module_type, key],
    );
    if value.is_none()
        && kind_module_defaults_of(config, kind, module_type).is_none_or(|t| !t.contains_key(key))
    {
        return;
    }
    assign(
        defaults_table(config, &[kind.type_key(), "modules", module_type]),
        key,
        value,
        baseline_value,
    );
    prune_defaults(config, baseline);
}

/// Removes all the defaults of a Module type.
pub fn restore_module_defaults(config: &mut Value, baseline: &Value, module_type: &str) {
    if let Some(modules) = config
        .get_mut("defaults")
        .and_then(|defaults| defaults.get_mut("modules"))
        .and_then(Value::as_object_mut)
    {
        modules.remove(module_type);
    }
    prune_defaults(config, baseline);
}

/// The number of options of a Module type whose default differs from the product constant.
pub fn module_default_override_count(
    registry: &Registry,
    schema: &ConfigSchema,
    config: &Value,
    module_type: &str,
) -> usize {
    changed_count(&module_fields(
        registry,
        schema,
        config,
        module_type,
        None,
        None,
    ))
}

// ---------------------------------------------------------------------------------------------
// Composition
// ---------------------------------------------------------------------------------------------

/// A Module occurrence in a zone.
#[derive(Clone, Debug, PartialEq)]
pub struct Occurrence {
    pub index: usize,
    pub module_type: String,
    /// The options written on the occurrence (the overrides of the Module defaults).
    pub options: Map<String, Value>,
}

impl Occurrence {
    /// The Module is in standby: declared, but not shown (`enabled = false`). It keeps its place in
    /// the zone, so the others keep their ranks.
    pub fn standby(&self) -> bool {
        self.options.get(ENABLED) == Some(&Value::Bool(false))
    }
}

/// The option that puts a Module in standby when it is `false`. The core carries it to the host with
/// the other options; only the host reads it.
const ENABLED: &str = loof_ipc::live_config::STANDBY_OPTION;

/// The type and options of a declaration: `"clock"` or `{ type, option… }`.
pub fn declaration_parts(declaration: &Value) -> (String, Map<String, Value>) {
    match declaration {
        Value::String(module_type) => (module_type.clone(), Map::new()),
        Value::Object(table) => {
            let module_type = table
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let options = table
                .iter()
                .filter(|(key, _)| key.as_str() != "type")
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
            (module_type, options)
        }
        _ => (String::new(), Map::new()),
    }
}

fn declaration_of(module_type: &str, options: Map<String, Value>) -> Value {
    if options.is_empty() {
        return Value::String(module_type.to_owned());
    }
    let mut table = Map::new();
    table.insert("type".to_owned(), Value::String(module_type.to_owned()));
    table.extend(options);
    Value::Object(table)
}

/// The occurrences of a zone, in display order.
pub fn occurrences(config: &Value, kind: ObjectKind, name: &str, zone: Zone) -> Vec<Occurrence> {
    find_instance(config, kind, name)
        .and_then(|surface| surface.get(zone.key()))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(index, declaration)| {
            let (module_type, options) = declaration_parts(declaration);
            Occurrence {
                index,
                module_type,
                options,
            }
        })
        .collect()
}

/// The occurrence at a position, if it exists.
pub fn occurrence_at(
    config: &Value,
    kind: ObjectKind,
    name: &str,
    zone: Zone,
    index: usize,
) -> Option<Occurrence> {
    occurrences(config, kind, name, zone).into_iter().nth(index)
}

fn zone_mut<'a>(
    config: &'a mut Value,
    kind: ObjectKind,
    name: &str,
    zone: Zone,
) -> Option<&'a mut Vec<Value>> {
    let instance = find_instance_mut(config, kind, name)?;
    let entry = instance
        .entry(zone.key().to_owned())
        .or_insert_with(|| Value::Array(Vec::new()));
    if !entry.is_array() {
        *entry = Value::Array(Vec::new());
    }
    entry.as_array_mut()
}

fn has_module(config: &Value, kind: ObjectKind, name: &str, module_type: &str) -> bool {
    Zone::ALL.into_iter().any(|zone| {
        occurrences(config, kind, name, zone)
            .iter()
            .any(|occurrence| occurrence.module_type == module_type)
    })
}

/// The Modules that can be added to an instance: those the object type accepts, except a Module
/// that is placed only once (the active window, the applications of a Dock) and the installed
/// Modules: the GPUI host cannot run them, offering to place them would promise a display
/// that will not happen.
pub fn addable_modules<'a>(
    schema: &'a ConfigSchema,
    installed: &ModuleLibrary,
    config: &Value,
    kind: ObjectKind,
    name: &str,
) -> Vec<&'a ConfigModule> {
    module_types(schema, Some(kind))
        .into_iter()
        .filter(|module| installed.installed(&module.type_name).is_none())
        .filter(|module| {
            let once = module.type_name == "active_window"
                || (module.type_name == "applications" && kind == ObjectKind::Dock);
            !(once && has_module(config, kind, name, &module.type_name))
        })
        .collect()
}

/// The objects that accept a Module of this type, Status bars first, then Docks, each in
/// configuration order: those whose [`addable_modules`] hold it. Empty when there is none, because
/// every object has it already (once-only) or no object hosts it.
pub fn accepting_objects(
    config: &Value,
    schema: &ConfigSchema,
    installed: &ModuleLibrary,
    module_type: &str,
) -> Vec<(ObjectKind, String)> {
    [ObjectKind::StatusBar, ObjectKind::Dock]
        .into_iter()
        .flat_map(|kind| {
            object_instances(config, kind)
                .into_iter()
                .map(move |name| (kind, name))
        })
        .filter(|(kind, name)| {
            addable_modules(schema, installed, config, *kind, name)
                .iter()
                .any(|module| module.type_name == module_type)
        })
        .collect()
}

/// Adds a Module at the end of a zone; returns its position. On a bar, applications first only show
/// the windows of their screen.
pub fn add_module(
    config: &mut Value,
    kind: ObjectKind,
    name: &str,
    zone: Zone,
    module_type: &str,
) -> Option<usize> {
    let declaration = new_declaration(kind, module_type);
    let list = zone_mut(config, kind, name, zone)?;
    list.push(declaration);
    Some(list.len() - 1)
}

/// Adds a Module at position `at` of a zone (past the end: at the end), the Modules after it shift
/// along; returns its position. Like [`add_module`] otherwise: Carve's `Add` puts a new Module
/// right after the selected one.
pub fn insert_module(
    config: &mut Value,
    kind: ObjectKind,
    name: &str,
    zone: Zone,
    at: usize,
    module_type: &str,
) -> Option<usize> {
    let declaration = new_declaration(kind, module_type);
    let list = zone_mut(config, kind, name, zone)?;
    let at = at.min(list.len());
    list.insert(at, declaration);
    Some(at)
}

/// The declaration of a new Module: its type, plus the option a bar needs from the start.
fn new_declaration(kind: ObjectKind, module_type: &str) -> Value {
    if module_type == "applications" && kind == ObjectKind::StatusBar {
        serde_json::json!({ "type": "applications", "windows": "this_monitor" })
    } else {
        Value::String(module_type.to_owned())
    }
}

/// Removes the occurrence from a zone.
pub fn remove_module(
    config: &mut Value,
    kind: ObjectKind,
    name: &str,
    zone: Zone,
    index: usize,
) -> bool {
    let Some(list) = zone_mut(config, kind, name, zone) else {
        return false;
    };
    if index >= list.len() {
        return false;
    }
    list.remove(index);
    true
}

/// Moves an occurrence to a zone and a position. `to_index` designates a position in the
/// destination zone **before** the move (dropping on a card inserts it in front of it); returns the
/// final position. Dropping a card on itself or right after it changes nothing.
pub fn move_module(
    config: &mut Value,
    kind: ObjectKind,
    name: &str,
    from: (Zone, usize),
    to: (Zone, usize),
) -> Option<(Zone, usize)> {
    let declaration = {
        let list = zone_mut(config, kind, name, from.0)?;
        if from.1 >= list.len() {
            return None;
        }
        list.remove(from.1)
    };
    let mut position = to.1;
    if from.0 == to.0 && from.1 < position {
        position -= 1;
    }
    let target = zone_mut(config, kind, name, to.0)?;
    let position = position.min(target.len());
    target.insert(position, declaration);
    Some((to.0, position))
}

/// Moves an occurrence from an instance to another one, a Status bar to a Dock or the other
/// way round included, and returns where it landed. `to.1` designates a position in the destination
/// zone, which does not hold the module yet: it is a plain insertion, past the end at the end. The
/// occurrence keeps its options, except those `keeps` refuses for the destination (an option that
/// only means something to the other kind of object); its standby stays. `None`, and nothing written,
/// when either instance is gone or the occurrence is not where `from` says.
pub fn move_module_across(
    config: &mut Value,
    from: (ObjectKind, &str, (Zone, usize)),
    to: (ObjectKind, &str, (Zone, usize)),
    keeps: &dyn Fn(&str) -> bool,
) -> Option<(Zone, usize)> {
    let (from_kind, from_name, (from_zone, from_index)) = from;
    let (to_kind, to_name, (to_zone, to_index)) = to;
    find_instance(config, to_kind, to_name)?;
    let declaration = {
        let list = zone_mut(config, from_kind, from_name, from_zone)?;
        if from_index >= list.len() {
            return None;
        }
        list.remove(from_index)
    };
    let (module_type, mut options) = declaration_parts(&declaration);
    options.retain(|key, _| key == ENABLED || keeps(key));
    let target = zone_mut(config, to_kind, to_name, to_zone)?;
    let position = to_index.min(target.len());
    target.insert(position, declaration_of(&module_type, options));
    Some((to_zone, position))
}

/// Writes (`Some`) or removes (`None`, the occurrence inherits again) an option of an occurrence.
pub fn set_occurrence_option(
    config: &mut Value,
    kind: ObjectKind,
    name: &str,
    zone: Zone,
    index: usize,
    key: &str,
    value: Option<Value>,
) -> bool {
    let Some(list) = zone_mut(config, kind, name, zone) else {
        return false;
    };
    let Some(declaration) = list.get_mut(index) else {
        return false;
    };
    let (module_type, mut options) = declaration_parts(declaration);
    assign(&mut options, key, value, None);
    *declaration = declaration_of(&module_type, options);
    true
}

/// Removes all the options of an occurrence (it inherits everything), except its standby: whether the
/// Module is shown is not an option to reset.
pub fn clear_occurrence_options(
    config: &mut Value,
    kind: ObjectKind,
    name: &str,
    zone: Zone,
    index: usize,
) -> bool {
    let Some(list) = zone_mut(config, kind, name, zone) else {
        return false;
    };
    let Some(declaration) = list.get_mut(index) else {
        return false;
    };
    let (module_type, mut options) = declaration_parts(declaration);
    options.retain(|key, _| key == ENABLED);
    *declaration = declaration_of(&module_type, options);
    true
}

/// Puts the occurrence in standby (`enabled = false`) or brings it back (the option goes, the
/// declaration returns to its short form if it was alone). Nothing moves: the Module keeps its rank.
/// `false`, and nothing written, when there is no such occurrence. Every Module can be put in
/// standby: the applications of a Dock too (the Dock then runs without them and keeps its pins).
pub fn set_module_standby(
    config: &mut Value,
    kind: ObjectKind,
    name: &str,
    zone: Zone,
    index: usize,
    standby: bool,
) -> bool {
    if occurrence_at(config, kind, name, zone, index).is_none() {
        return false;
    }
    let value = standby.then_some(Value::Bool(false));
    set_occurrence_option(config, kind, name, zone, index, ENABLED, value)
}

/// The Modules of an instance that are in standby, with their zone, zone by zone.
pub fn standby_modules(config: &Value, kind: ObjectKind, name: &str) -> Vec<(Zone, Occurrence)> {
    Zone::ALL
        .into_iter()
        .flat_map(|zone| {
            occurrences(config, kind, name, zone)
                .into_iter()
                .filter(Occurrence::standby)
                .map(move |occurrence| (zone, occurrence))
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// List editors (kinds `string_list`, `string_map`)
// ---------------------------------------------------------------------------------------------

/// A list of strings from a Value (`["lock", "sleep"]`), elements that are not strings are
/// ignored.
pub fn string_list(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| item.as_str().map(str::to_owned))
        .collect()
}

pub fn string_list_value(items: &[String]) -> Value {
    Value::Array(items.iter().cloned().map(Value::String).collect())
}

/// The operations of an ordered-list editor on a closed value: add (an allowed
/// value, only once unless the list is repeatable), remove, move up, move down. Returns the new
/// list, `None` if the operation changes nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListEdit {
    Add(String),
    Remove(usize),
    /// Swaps the element with its neighbor: `-1` moves it up, `1` moves it down.
    Move(usize, isize),
    /// Puts the element `from` at position `to` (drag and drop); past the end, last.
    MoveTo(usize, usize),
}

/// Puts `items[from]` at position `to` (clamped to the last); `false` if nothing changes.
pub fn move_to<T>(items: &mut Vec<T>, from: usize, to: usize) -> bool {
    if from >= items.len() {
        return false;
    }
    let to = to.min(items.len() - 1);
    if from == to {
        return false;
    }
    let item = items.remove(from);
    items.insert(to, item);
    true
}

pub fn edit_string_list(
    items: &[String],
    allowed: &[(String, String)],
    repeatable: bool,
    edit: &ListEdit,
) -> Option<Vec<String>> {
    let mut next = items.to_vec();
    match edit {
        ListEdit::Add(value) => {
            if (!repeatable && next.contains(value))
                || !allowed.iter().any(|(candidate, _)| candidate == value)
            {
                return None;
            }
            next.push(value.clone());
        }
        ListEdit::Remove(index) => {
            if *index >= next.len() {
                return None;
            }
            next.remove(*index);
        }
        ListEdit::Move(index, delta) => {
            let target = index.checked_add_signed(*delta)?;
            if *index >= next.len() || target >= next.len() {
                return None;
            }
            next.swap(*index, target);
        }
        ListEdit::MoveTo(from, to) => {
            if !move_to(&mut next, *from, *to) {
                return None;
            }
        }
    }
    Some(next)
}

/// A table of strings (`labels`, `descriptions`): key → text.
pub fn string_map(value: Option<&Value>) -> Vec<(String, String)> {
    value
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(key, text)| text.as_str().map(|text| (key.clone(), text.to_owned())))
        .collect()
}

/// Writes the entry `key` of a table of strings; an empty text removes it. Returns `None` when the
/// table becomes empty (the default applies again).
pub fn edit_string_map(current: Option<&Value>, key: &str, text: &str) -> Option<Value> {
    let mut table: Map<String, Value> = current
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if text.trim().is_empty() {
        table.remove(key);
    } else {
        table.insert(key.to_owned(), Value::String(text.to_owned()));
    }
    (!table.is_empty()).then_some(Value::Object(table))
}

// ---------------------------------------------------------------------------------------------
// Effects per instance (Appearance bridge)
// ---------------------------------------------------------------------------------------------

/// Where an Effect stands for an instance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffectHere {
    /// It applies to the instance like to all those in its scope.
    Follows,
    /// Disabled for this instance alone (`overrides.<instance>.enabled = false`).
    OffHere,
    /// Disabled everywhere: the Effect itself is off. Its switch turns it on for this one.
    OffEverywhere,
    /// On for this instance alone while the Effect is off for the others
    /// (`overrides.<instance>.enabled = true`).
    OnHere,
    /// The Effect has no assignment: there is nothing to turn on here.
    Unassigned,
    /// The Effect's scope does not include the instance.
    OutOfScope,
}

/// A row of the Appearance bridge: an Effect that can apply to the instance's type.
#[derive(Clone, Debug, PartialEq)]
pub struct InstanceEffect {
    pub id: String,
    pub name: String,
    pub description: String,
    pub state: EffectHere,
    /// This Effect's assignment differs from the saved state ("modified" badge).
    pub unsaved: bool,
}

fn effect_targets(effect: &Value, kind: ObjectKind) -> bool {
    effect
        .get("targets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|target| target.as_str() == Some(kind.type_key()))
}

fn assignment_of<'a>(content: &'a EffectsContent, effect_id: &str) -> Option<&'a Value> {
    content
        .assignments
        .iter()
        .find(|assignment| assignment.get("effect").and_then(Value::as_str) == Some(effect_id))
}

fn in_scope(assignment: &Value, kind: ObjectKind, name: &str) -> bool {
    let scope = assignment.get("scope");
    match scope
        .and_then(|scope| scope.get("kind"))
        .and_then(Value::as_str)
    {
        Some("all_bars") => kind == ObjectKind::StatusBar,
        Some("all_docks") => kind == ObjectKind::Dock,
        Some("all_surfaces") => true,
        Some("surfaces") => string_list(scope.and_then(|scope| scope.get("ids")))
            .iter()
            .any(|id| id == name),
        // Every Bar or every Dock, plus the instances named.
        Some("per_kind") => {
            string_list(scope.and_then(|scope| scope.get("all")))
                .iter()
                .any(|every| every == kind.type_key())
                || string_list(scope.and_then(|scope| scope.get("ids")))
                    .iter()
                    .any(|id| id == name)
        }
        _ => false,
    }
}

fn state_of(content: &EffectsContent, effect_id: &str, kind: ObjectKind, name: &str) -> EffectHere {
    let Some(assignment) = assignment_of(content, effect_id) else {
        return EffectHere::Unassigned;
    };
    let everywhere = assignment.get("enabled").and_then(Value::as_bool) != Some(false);
    let here = own_enabled(assignment, name);
    match (everywhere, here) {
        (false, Some(true)) if in_scope(assignment, kind, name) => EffectHere::OnHere,
        (false, _) => EffectHere::OffEverywhere,
        _ if !in_scope(assignment, kind, name) => EffectHere::OutOfScope,
        (true, Some(false)) => EffectHere::OffHere,
        (true, _) => EffectHere::Follows,
    }
}

/// What the override of `name` says of the switch of the Effect, if it says anything.
fn own_enabled(assignment: &Value, name: &str) -> Option<bool> {
    assignment
        .get("overrides")
        .and_then(|overrides| overrides.get(name))
        .and_then(|over| over.get("enabled"))
        .and_then(Value::as_bool)
}

impl EffectHere {
    /// The Effect plays on the instance.
    pub fn is_on(self) -> bool {
        matches!(self, Self::Follows | Self::OnHere)
    }

    /// The instance has a switch of its own for the Effect: on or off for it alone, in both ways
    /// (an Effect the Theme keeps off can be turned on for one object).
    pub fn is_switchable(self) -> bool {
        matches!(
            self,
            Self::Follows | Self::OffHere | Self::OffEverywhere | Self::OnHere
        )
    }
}

/// The Effects that can apply to an instance, with their state for it.
pub fn instance_effects(
    draft: &EffectsContent,
    baseline: &EffectsContent,
    kind: ObjectKind,
    name: &str,
) -> Vec<InstanceEffect> {
    draft
        .effects
        .iter()
        .filter(|effect| effect_targets(effect, kind))
        .filter_map(|effect| {
            let id = effect.get("id")?.as_str()?.to_owned();
            let text = |key: &str| {
                effect
                    .get(key)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            };
            Some(InstanceEffect {
                name: if text("name").is_empty() {
                    id.clone()
                } else {
                    text("name")
                },
                description: text("description"),
                state: state_of(draft, &id, kind, name),
                unsaved: assignment_of(draft, &id) != assignment_of(baseline, &id),
                id,
            })
        })
        .collect()
}

/// The core knows the instance (it appears in the Effects' `surfaces`): otherwise an Effect
/// toggle cannot name it, the instance not being saved yet.
pub fn instance_known_to_effects(content: &EffectsContent, name: &str) -> bool {
    content
        .surfaces
        .iter()
        .any(|surface| surface.get("id").and_then(Value::as_str) == Some(name))
}

/// The switch of an Effect for an instance, in both ways: the state the Effect has for
/// all the others needs nothing of its own, the other one is written in the override
/// (`overrides.<instance>.enabled`). `false` (nothing changed) if the Effect has no assignment, or
/// if the instance is not in its scope.
pub fn set_instance_effect(
    content: &mut EffectsContent,
    effect_id: &str,
    kind: ObjectKind,
    name: &str,
    on: bool,
) -> bool {
    if !state_of(content, effect_id, kind, name).is_switchable() {
        return false;
    }
    let Some(assignment) = content
        .assignments
        .iter_mut()
        .find(|assignment| assignment.get("effect").and_then(Value::as_str) == Some(effect_id))
    else {
        return false;
    };
    let everywhere = assignment.get("enabled").and_then(Value::as_bool) != Some(false);
    let Some(table) = assignment.as_object_mut() else {
        return false;
    };
    let overrides = table
        .entry("overrides".to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    if !overrides.is_object() {
        *overrides = Value::Object(Map::new());
    }
    let overrides = overrides.as_object_mut().expect("an object");
    if on == everywhere {
        if let Some(over) = overrides.get_mut(name).and_then(Value::as_object_mut) {
            over.remove("enabled");
            let only_empty_parameters = over.is_empty()
                || (over.len() == 1
                    && over
                        .get("parameters")
                        .and_then(Value::as_object)
                        .is_some_and(Map::is_empty));
            if only_empty_parameters {
                overrides.remove(name);
            }
        }
    } else {
        let over = overrides
            .entry(name.to_owned())
            .or_insert_with(|| serde_json::json!({ "parameters": {} }));
        if let Some(over) = over.as_object_mut() {
            over.insert("enabled".to_owned(), Value::Bool(on));
        }
    }
    true
}

// ---------------------------------------------------------------------------------------------
// The model
// ---------------------------------------------------------------------------------------------

/// The base Theme and the layers that make up the appearance, by name, for the Appearance bridge.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CompositionSummary {
    pub base: Option<String>,
    pub layers: Vec<String>,
}

impl SettingsModel {
    /// The instance has pending changes in the configuration draft (instance badge in
    /// the sidebar).
    pub fn instance_changed(&self, name: &str) -> bool {
        let exact = format!("surface[{name}]");
        let nested = format!("surface[{name}].");
        self.config_changes()
            .iter()
            .any(|change| change.path == exact || change.path.starts_with(&nested))
    }

    /// The instance is in the draft and not yet in the saved configuration: its whole path
    /// `surface[name]` is a pending change. The desktop has nothing to show for it before Save.
    pub fn is_new_instance(&self, kind: ObjectKind, name: &str) -> bool {
        let exact = format!("surface[{name}]");
        find_instance(self.config().draft(), kind, name).is_some()
            && self
                .config_changes()
                .iter()
                .any(|change| change.path == exact)
    }

    /// The type's default values have pending changes ("Defaults").
    pub fn defaults_changed(&self, kind: ObjectKind) -> bool {
        let prefix = format!("defaults.{}", kind.type_key());
        self.config_changes()
            .iter()
            .any(|change| change.path == prefix || change.path.starts_with(&format!("{prefix}.")))
    }

    /// The base Theme and layers of the draft composition, by name.
    pub fn composition_summary(&self) -> CompositionSummary {
        let library = self.library();
        let name_of = |id: &str| -> String {
            library
                .and_then(|library| library.theme(id))
                .map_or_else(|| id.to_owned(), |theme| theme.name.clone())
        };
        let draft = self.composition().draft();
        CompositionSummary {
            base: draft.base.as_deref().map(name_of),
            layers: draft.layers.iter().map(|id| name_of(id)).collect(),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn registry() -> Registry {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/registry.json");
        let value: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        Registry::from_value(&value).unwrap()
    }

    fn config() -> Value {
        json!({
            "defaults": {
                "dock": { "thickness": 96, "auto_hide": true },
                "modules": { "applications": { "windows": "this_monitor" } }
            },
            "surface": [
                { "type": "bar", "name": "top", "start": ["start"], "center": [], "end": ["datetime"] },
                { "type": "dock", "name": "main-dock", "thickness": 120.0,
                  "start": ["start"],
                  "center": ["applications", { "type": "separator" }, "systray"],
                  "end": [{ "type": "system_menu", "design": "power" }] },
                { "type": "dock", "name": "side-dock" }
            ]
        })
    }

    fn field<'a>(fields: &'a [Field], key: &str) -> &'a Field {
        fields
            .iter()
            .find(|field| field.key == key)
            .unwrap_or_else(|| {
                panic!(
                    "no field {key} in {:?}",
                    fields.iter().map(|f| &f.key).collect::<Vec<_>>()
                )
            })
    }

    // --- names ----------------------------------------------------------------------------

    #[test]
    fn a_name_is_normalized_and_validated_like_the_core_does() {
        let config = config();
        assert_eq!(
            check_name(&config, None, "  Side-Dock-2 "),
            Ok("side-dock-2".into())
        );
        assert_eq!(check_name(&config, None, "   "), Err(NameError::Empty));
        assert_eq!(
            check_name(&config, None, &"a".repeat(65)),
            Err(NameError::TooLong)
        );
        assert_eq!(
            check_name(&config, None, "-dock"),
            Err(NameError::BadCharacters)
        );
        assert_eq!(
            check_name(&config, None, "my dock"),
            Err(NameError::BadCharacters)
        );
        assert_eq!(
            check_name(&config, None, "main-dock"),
            Err(NameError::Taken)
        );
        // Keeping its own name is not a duplicate.
        assert_eq!(
            check_name(&config, Some("main-dock"), "Main-Dock"),
            Ok("main-dock".into())
        );
        assert_eq!(
            check_name(&config, Some("main-dock"), "top"),
            Err(NameError::Taken)
        );
        assert!(NameError::Taken.to_string().contains("already"));
    }

    #[test]
    fn a_free_name_is_built_from_a_base() {
        let config = config();
        assert_eq!(unique_name(&config, "dock"), "dock");
        assert_eq!(unique_name(&config, "side-dock"), "side-dock-2");
        assert_eq!(unique_name(&config, "Main Dock!"), "main-dock-2");
        assert_eq!(unique_name(&config, "***"), "surface");
    }

    // --- instances ------------------------------------------------------------------------

    #[test]
    fn instances_are_added_duplicated_renamed_and_deleted() {
        let mut config = config();
        let added = add_instance(&mut config, ObjectKind::Dock);
        assert_eq!(added, "dock");
        assert_eq!(
            find_instance(&config, ObjectKind::Dock, "dock").unwrap()["monitor"],
            "primary"
        );
        let copy = duplicate_instance(&mut config, ObjectKind::Dock, "main-dock").unwrap();
        assert_eq!(copy, "main-dock-copy");
        let names = crate::nav::object_instances(&config, ObjectKind::Dock);
        assert_eq!(names, ["main-dock", "main-dock-copy", "side-dock", "dock"]);
        assert_eq!(
            find_instance(&config, ObjectKind::Dock, &copy).unwrap()["thickness"],
            json!(120.0),
            "a duplicate keeps its overrides"
        );
        assert_eq!(
            rename_instance(&mut config, ObjectKind::Dock, "dock", "Harbor").unwrap(),
            "harbor"
        );
        assert!(find_instance(&config, ObjectKind::Dock, "dock").is_none());
        assert_eq!(
            rename_instance(&mut config, ObjectKind::Dock, "harbor", "side-dock"),
            Err(NameError::Taken)
        );
        assert!(delete_instance(
            &mut config,
            ObjectKind::Dock,
            "harbor",
            &[]
        ));
        assert!(!delete_instance(
            &mut config,
            ObjectKind::Dock,
            "harbor",
            &[]
        ));
        assert_eq!(surfaces(&config).len(), 4);
    }

    #[test]
    fn an_instance_placed_on_the_map_keeps_its_display_and_edge() {
        let registry = registry();
        let mut config = config();
        let added = add_instance_at(&mut config, ObjectKind::StatusBar, "edid-2", Some("bottom"));
        let instance = find_instance(&config, ObjectKind::StatusBar, &added).unwrap();
        assert_eq!(instance["monitor"], "edid-2");
        assert_eq!(instance["edge"], "bottom");
        assert_eq!(
            crate::nav::object_instances(&config, ObjectKind::StatusBar).last(),
            Some(&added)
        );
        // Without an edge, the instance inherits that of the Defaults (the bottom for a Dock).
        assert_eq!(
            inherited_edge(&registry, &config, ObjectKind::Dock).as_deref(),
            Some("bottom")
        );
        let dock = add_instance_at(&mut config, ObjectKind::Dock, "primary", None);
        let instance = find_instance(&config, ObjectKind::Dock, &dock).unwrap();
        assert!(instance.get("edge").is_none(), "{instance}");
    }

    #[test]
    fn the_last_surface_cannot_be_deleted() {
        let mut config = json!({ "surface": [{ "type": "dock", "name": "only" }] });
        assert!(!can_delete_instance(&config));
        assert!(!delete_instance(&mut config, ObjectKind::Dock, "only", &[]));
        add_instance(&mut config, ObjectKind::StatusBar);
        assert!(can_delete_instance(&config));
        assert!(delete_instance(&mut config, ObjectKind::Dock, "only", &[]));
    }

    /// `Put in standby` writes `enabled = false` in the draft, `Back on the desktop` removes
    /// it, and the last instance on the desktop is neither put in standby nor removed.
    #[test]
    fn standby_is_written_then_erased_and_the_last_on_the_desktop_stays() {
        const DOCK: ObjectKind = ObjectKind::Dock;
        const BAR: ObjectKind = ObjectKind::StatusBar;
        let mut config = json!({ "surface": [
            { "type": "bar", "name": "main" },
            { "type": "dock", "name": "dock-main", "edge": "left" },
        ]});
        let dock = |config: &Value| find_instance(config, DOCK, "dock-main").cloned();
        assert!(can_put_in_standby(&config, DOCK, "dock-main", &[]));
        assert!(set_instance_standby(
            &mut config,
            DOCK,
            "dock-main",
            true,
            &[]
        ));
        assert_eq!(dock(&config).unwrap()["enabled"], json!(false));
        assert!(instance_in_standby(&config, DOCK, "dock-main"));
        // Asked twice, nothing changes.
        assert!(!set_instance_standby(
            &mut config,
            DOCK,
            "dock-main",
            true,
            &[]
        ));

        // The Status bar is the last one on the desktop: it stays there, and stays.
        assert!(!can_put_in_standby(&config, BAR, "main", &[]));
        assert!(!set_instance_standby(&mut config, BAR, "main", true, &[]));
        assert!(!can_delete_this_instance(&config, BAR, "main", &[]));
        assert!(!delete_instance(&mut config, BAR, "main", &[]));
        // The one in standby may go: the Status bar stays on the desktop.
        assert!(can_delete_this_instance(&config, DOCK, "dock-main", &[]));

        assert!(set_instance_standby(
            &mut config,
            DOCK,
            "dock-main",
            false,
            &[]
        ));
        assert_eq!(
            dock(&config).unwrap(),
            json!({ "type": "dock", "name": "dock-main", "edge": "left" }),
            "back on the desktop, `enabled` is gone, not written `true`"
        );
        assert!(!set_instance_standby(&mut config, DOCK, "ghost", true, &[]));
    }

    /// Gap 3 of the mockup: an object whose screen is missing has no window, so it does not
    /// keep Settings within reach. The last object that can be seen is neither put in standby nor
    /// removed, even if one without its screen remains.
    #[test]
    fn an_object_without_its_screen_does_not_count_as_on_the_desktop() {
        const DOCK: ObjectKind = ObjectKind::Dock;
        const BAR: ObjectKind = ObjectKind::StatusBar;
        let mut config = json!({ "surface": [
            { "type": "bar", "name": "top" },
            { "type": "dock", "name": "tv-dock", "monitor": "edid-tv" },
        ]});
        let unseen = ["tv-dock".to_owned()];
        // Without knowing the screens, the TV's Dock counts.
        assert!(another_on_the_desktop(&config, BAR, "top", &[]));
        assert!(can_put_in_standby(&config, BAR, "top", &[]));
        // Its screen missing, it does not: `top` is the last one that can be seen.
        assert!(!another_on_the_desktop(&config, BAR, "top", &unseen));
        assert!(!can_put_in_standby(&config, BAR, "top", &unseen));
        assert!(!can_delete_this_instance(&config, BAR, "top", &unseen));
        assert!(!set_instance_standby(
            &mut config,
            BAR,
            "top",
            true,
            &unseen
        ));
        assert!(!delete_instance(&mut config, BAR, "top", &unseen));
        // The Dock itself may go to standby or away: `top` stays in sight.
        assert!(can_put_in_standby(&config, DOCK, "tv-dock", &unseen));
        assert!(can_delete_this_instance(&config, DOCK, "tv-dock", &unseen));
        assert!(set_instance_standby(
            &mut config,
            DOCK,
            "tv-dock",
            true,
            &unseen
        ));
    }

    /// A drop writes only what changes, and takes `enabled` away.
    #[test]
    fn placing_an_instance_writes_only_what_changes() {
        const DOCK: ObjectKind = ObjectKind::Dock;
        let mut config = json!({ "surface": [
            { "type": "bar", "name": "top" },
            { "type": "dock", "name": "side", "edge": "left", "enabled": false, "start": ["clock"] },
        ]});
        assert!(place_instance(
            &mut config,
            DOCK,
            "side",
            Some("edid-side"),
            Some("bottom")
        ));
        assert_eq!(
            find_instance(&config, DOCK, "side").cloned().unwrap(),
            json!({ "type": "dock", "name": "side", "edge": "bottom", "monitor": "edid-side",
                    "start": ["clock"] }),
            "back on the desktop, on its new screen and edge, with what it held"
        );
        // The same place again: nothing to write.
        assert!(!place_instance(
            &mut config,
            DOCK,
            "side",
            Some("edid-side"),
            Some("bottom")
        ));
        assert!(!place_instance(&mut config, DOCK, "side", None, None));
        // Only the standby to take away: `monitor` and `edge` are not touched.
        set_instance_standby(&mut config, DOCK, "side", true, &[]);
        assert!(place_instance(&mut config, DOCK, "side", None, None));
        assert!(!instance_in_standby(&config, DOCK, "side"));
        assert!(!place_instance(
            &mut config,
            DOCK,
            "ghost",
            Some("primary"),
            None
        ));
    }

    #[test]
    fn the_standby_of_an_instance_is_never_a_row() {
        let registry = registry();
        let mut config = config();
        let name = crate::nav::object_instances(&config, ObjectKind::Dock)[0].clone();
        set_instance_standby(&mut config, ObjectKind::Dock, &name, true, &[]);
        let fields = instance_fields(&registry, &config, ObjectKind::Dock, &name);
        assert!(fields.iter().all(|field| field.key != "enabled"));
    }

    #[test]
    fn a_configuration_without_surfaces_can_receive_one() {
        let mut config = json!({});
        assert_eq!(add_instance(&mut config, ObjectKind::StatusBar), "bar");
        assert_eq!(surfaces(&config).len(), 1);
    }

    // --- inheritance ---------------------------------------------------------------------------

    #[test]
    fn an_instance_inherits_from_all_docks_then_from_the_product() {
        let registry = registry();
        let config = config();
        let fields = instance_fields(&registry, &config, ObjectKind::Dock, "main-dock");
        let height = field(&fields, "thickness");
        assert_eq!(height.explicit, Some(json!(120.0)));
        assert_eq!(height.inherited, Some(json!(96)), "Defaults value");
        assert!(height.differs_from_inherited());
        assert!(height.inherits);
        let edge = field(&fields, "edge");
        assert_eq!(edge.explicit, None);
        assert_eq!(edge.inherited, Some(json!("bottom")), "the product value");
        assert_eq!(edge.effective_text(), "bottom");
        assert_eq!(
            edge.display(edge.effective().unwrap()),
            "Bottom",
            "an unlabelled value is humanized"
        );
        // The reserve applies only to a Dock that reserves and does not hide: this one
        // inherits Auto-hide, its row says so and keeps its inheritance.
        let rows = instance_rows(&registry, &config, ObjectKind::Dock, "main-dock");
        let reserved = field(&rows, "reserved");
        assert_eq!(reserved.inherited, Some(json!(64)));
        assert!(reserved.inactive.is_some());
        assert!(height.display(&json!(110)).starts_with("110"));
    }

    /// The screen of a Dock waits for the Save (the host is relaunched), its edge shows at
    /// once; no row of the registry asks for a restart any more.
    #[test]
    fn a_row_tells_whether_it_shows_at_once_or_when_saved() {
        let registry = registry();
        let rows = instance_rows(&registry, &config(), ObjectKind::Dock, "main-dock");
        let at_save: Vec<&str> = rows
            .iter()
            .filter(|field| field.applies_at_save())
            .map(|field| field.key.as_str())
            .collect();
        assert!(at_save.contains(&"monitor"), "{at_save:?}");
        assert!(!at_save.contains(&"edge"), "{at_save:?}");
        assert!(rows.iter().all(|field| field.live), "every row is live");
    }

    #[test]
    fn object_properties_carry_a_short_hint_and_module_options_do_not() {
        let registry = registry();
        let schema = ConfigSchema::from_registry(&registry);
        let fields = instance_fields(&registry, &config(), ObjectKind::Dock, "main-dock");
        assert!(
            fields.iter().all(|field| field.hint.is_some()),
            "{fields:?}"
        );
        let bar = defaults_fields(&registry, &config(), ObjectKind::StatusBar);
        assert!(bar.iter().all(|field| field.hint.is_some()));
        assert!(
            module_fields(&registry, &schema, &config(), "applications", None, None)
                .iter()
                .all(|field| field.hint.is_none())
        );
    }

    #[test]
    fn the_monitor_has_no_source_of_inheritance() {
        let registry = registry();
        let fields = instance_fields(&registry, &config(), ObjectKind::Dock, "side-dock");
        let monitor = field(&fields, "monitor");
        assert!(!monitor.inherits);
        assert_eq!(monitor.inherited, Some(json!("primary")));
    }

    #[test]
    fn instance_properties_leave_out_the_name_the_zones_and_the_migration_list() {
        let registry = registry();
        let fields = instance_fields(&registry, &config(), ObjectKind::Dock, "main-dock");
        for hidden in ["name", "start", "center", "end", "pinned"] {
            assert!(fields.iter().all(|field| field.key != hidden), "{hidden}");
        }
        let keys: Vec<&str> = fields.iter().map(|field| field.key.as_str()).collect();
        assert!(keys.contains(&"edge") && keys.contains(&"thickness") && keys.contains(&"monitor"));
    }

    #[test]
    fn auto_hide_lines_follow_their_conditions() {
        let registry = registry();
        let mut config = config();
        let keys = |config: &Value, name: &str| -> Vec<String> {
            instance_fields(&registry, config, ObjectKind::Dock, name)
                .into_iter()
                .map(|field| field.key)
                .collect()
        };
        let visibility = |config: &Value| {
            field(
                &instance_fields(&registry, config, ObjectKind::Dock, "side-dock"),
                VISIBILITY,
            )
            .effective_text()
        };
        // Defaults enable auto-hide: the delay lines show, the reservation does not apply.
        let hidden = keys(&config, "side-dock");
        assert_eq!(visibility(&config), VISIBILITY_AUTO_HIDE);
        assert!(hidden.contains(&"auto_hide_delay".to_owned()));
        assert!(!hidden.contains(&RESERVES_SPACE.to_owned()));
        assert!(!hidden.contains(&"reserved".to_owned()));
        // The two stored switches are never rows of their own: Visibility stands for them.
        for raw in [ON_TOP, AUTO_HIDE] {
            assert!(!hidden.contains(&raw.to_owned()), "{raw}");
        }
        // Always on top: the reservation is a switch of its own, off by default; the auto-hide
        // lines do not apply.
        config["surface"][2]["auto_hide"] = json!(false);
        let above = keys(&config, "side-dock");
        assert_eq!(visibility(&config), VISIBILITY_ALWAYS);
        assert!(above.contains(&RESERVES_SPACE.to_owned()));
        assert!(!above.contains(&"reserved".to_owned()));
        assert!(!above.contains(&"auto_hide_delay".to_owned()));
        config["surface"][2]["reserves_space"] = json!(true);
        assert!(keys(&config, "side-dock").contains(&"reserved".to_owned()));
        // Windows can cover, reserving still: both apply.
        config["surface"][2]["on_top"] = json!(false);
        let under = keys(&config, "side-dock");
        assert_eq!(visibility(&config), VISIBILITY_COVER);
        assert!(under.contains(&RESERVES_SPACE.to_owned()));
        assert!(under.contains(&"reserved".to_owned()));
        assert!(!under.contains(&"auto_hide_delay".to_owned()));
        // Auto-hide again: a reservation written stays written, and does not apply.
        config["surface"][2]["auto_hide"] = json!(true);
        let hiding = keys(&config, "side-dock");
        assert_eq!(visibility(&config), VISIBILITY_AUTO_HIDE);
        assert!(!hiding.contains(&RESERVES_SPACE.to_owned()));
        assert!(!hiding.contains(&"reserved".to_owned()));
    }

    /// The eye of a Dock's page shows only for a Dock that hides by itself, read as its
    /// `Visibility` reads.
    #[test]
    fn a_dock_hides_when_its_visibility_is_auto_hide() {
        let registry = registry();
        let mut config = config();
        assert!(
            dock_hides(&registry, &config, "side-dock"),
            "the defaults hide"
        );
        config["surface"][2]["reserves_space"] = json!(true);
        config["surface"][2]["on_top"] = json!(false);
        assert!(
            dock_hides(&registry, &config, "side-dock"),
            "hiding wins over the reservation and the level"
        );
        config["surface"][2]["auto_hide"] = json!(false);
        assert!(!dock_hides(&registry, &config, "side-dock"));
        assert!(!dock_hides(&registry, &config, "no-such-dock"));
    }

    /// The `Popups` page holds a popup of the surface its part edits; the Launcher's page
    /// holds the Launcher only when the draft turns it on as a card, at the draft's width.
    #[test]
    fn a_page_holds_open_the_popup_of_its_part_or_the_launcher_it_turns_on() {
        use crate::carve::{Object, Reach};
        use loof_ipc::pick::SampleKind;
        let config = json!({});
        let popups =
            |part: Option<&str>| page_sample(&Object::Popups, part, &Reach::Parent, &config);
        assert_eq!(popups(None), Some((SampleKind::Flyout, None)));
        assert_eq!(
            popups(Some("surfaces.common.frame")),
            Some((SampleKind::Flyout, None))
        );
        assert_eq!(
            popups(Some("surfaces.flyout.background")),
            Some((SampleKind::Flyout, None))
        );
        assert_eq!(
            popups(Some("surfaces.panel")),
            Some((SampleKind::Panel, None))
        );
        assert_eq!(
            popups(Some("surfaces.panel.geometry")),
            Some((SampleKind::Panel, None))
        );
        assert_eq!(
            popups(Some("surfaces.overlay")),
            Some((SampleKind::Overlay, None))
        );
        assert_eq!(
            popups(Some("surfaces.overlay.frame")),
            Some((SampleKind::Overlay, None))
        );
        // The line `Panel` of the sidebar: the page narrows to the Panels, with no part yet.
        let narrow = |kind: &str, part: Option<&str>| {
            page_sample(&Object::Popups, part, &Reach::narrow(kind), &config)
        };
        assert_eq!(narrow("panel", None), Some((SampleKind::Panel, None)));
        assert_eq!(
            narrow("panel", Some("surfaces.common.frame")),
            Some((SampleKind::Panel, None))
        );
        assert_eq!(narrow("overlay", None), Some((SampleKind::Overlay, None)));
        assert_eq!(narrow("flyout", None), Some((SampleKind::Flyout, None)));
        let launcher =
            |config: Value| page_sample(&Object::Launcher, None, &Reach::Parent, &config);
        assert_eq!(launcher(json!({})), None, "off by default");
        assert_eq!(
            launcher(json!({ "launcher": { "enabled": true } })),
            Some((SampleKind::Launcher, Some(560)))
        );
        assert_eq!(
            launcher(json!({ "launcher": { "enabled": true, "width": 720 } })),
            Some((SampleKind::Launcher, Some(720)))
        );
        assert_eq!(
            launcher(json!({ "launcher": { "enabled": true, "width": 5000 } })),
            Some((SampleKind::Launcher, Some(960)))
        );
        assert_eq!(
            launcher(json!({ "launcher": { "enabled": true, "presentation": "fullscreen" } })),
            None
        );
        assert_eq!(
            page_sample(
                &Object::instance(ObjectKind::Dock, "main"),
                None,
                &Reach::Parent,
                &json!({})
            ),
            None
        );
    }

    #[test]
    fn visibility_reads_the_two_switches_and_inherits_the_type_s_position() {
        let registry = registry();
        let mut config = config();
        let row = |config: &Value| {
            field(
                &instance_rows(&registry, config, ObjectKind::Dock, "side-dock"),
                VISIBILITY,
            )
            .clone()
        };
        // The instance sets neither switch: it inherits the type's Auto-hide, writes nothing.
        let inherited = row(&config);
        assert_eq!(inherited.explicit, None);
        assert_eq!(inherited.inherited, Some(json!(VISIBILITY_AUTO_HIDE)));
        assert!(inherited.inherits && inherited.live);
        assert_eq!(inherited.label, "Visibility");
        let labels: Vec<&str> = inherited.choices.iter().map(|(_, l)| l.as_str()).collect();
        assert_eq!(labels, ["Always on top", "Windows can cover", "Auto-hide"]);
        // Each position has its sentence for a newcomer, and the row is not a second tooltip.
        for (value, _) in &inherited.choices {
            assert!(inherited.choice_description(value).is_some(), "{value}");
        }
        // One switch written makes the row the instance's own, read from both: on top by default.
        config["surface"][2]["auto_hide"] = json!(false);
        assert_eq!(row(&config).explicit, Some(json!(VISIBILITY_ALWAYS)));
        config["surface"][2]["on_top"] = json!(false);
        assert_eq!(row(&config).explicit, Some(json!(VISIBILITY_COVER)));
        // The reservation says nothing of the position.
        config["surface"][2]["reserves_space"] = json!(true);
        assert_eq!(row(&config).explicit, Some(json!(VISIBILITY_COVER)));
        // The type's own row reads the product constants underneath.
        let defaults = defaults_rows(&registry, &config, ObjectKind::Dock);
        let all = field(&defaults, VISIBILITY);
        assert_eq!(all.explicit, Some(json!(VISIBILITY_AUTO_HIDE)));
        assert_eq!(all.inherited, Some(json!(VISIBILITY_ALWAYS)));
        assert_eq!(all.id, "dock.defaults.visibility");
        // Hiding wins, as the shell reads it: an auto-hiding Dock comes out above the windows.
        assert_eq!(visibility_of(false, true), VISIBILITY_AUTO_HIDE);
        for (position, ..) in VISIBILITY_CHOICES {
            let (on_top, hides) = switches_of(position).expect("a position");
            assert_eq!(visibility_of(on_top.unwrap_or(false), hides), position);
            assert_eq!(visibility_of(on_top.unwrap_or(true), hides), position);
        }
        assert_eq!(switches_of("sometimes"), None);
    }

    #[test]
    fn what_visibility_decides_says_it_needs_visibility() {
        let registry = registry();
        let mut config = config();
        let reason = |config: &Value, key: &str| {
            field(
                &instance_rows(&registry, config, ObjectKind::Dock, "side-dock"),
                key,
            )
            .inactive
            .clone()
        };
        // Auto-hide: the reservation and the space it reserves need the two other positions, even
        // with the reservation written on.
        config["surface"][2]["reserves_space"] = json!(true);
        for key in [RESERVES_SPACE, "reserved"] {
            assert_eq!(
                reason(&config, key).as_deref(),
                Some("Needs Visibility set to Always on top or Windows can cover"),
                "{key}"
            );
        }
        assert_eq!(reason(&config, "auto_hide_delay"), None);
        // Always on top: the delays, the hint and what hangs on the hint need Auto-hide; the
        // reservation applies.
        config["surface"][2]["auto_hide"] = json!(false);
        config["surface"][2]["collapsed_hint_width"] = json!("fixed");
        for key in [
            "auto_hide_delay",
            "auto_hide_wake",
            "auto_hide_wake_delay",
            "collapsed_hint",
            "collapsed_hint_width",
            "collapsed_hint_fixed_width",
        ] {
            assert_eq!(
                reason(&config, key).as_deref(),
                Some("Needs Visibility set to Auto-hide"),
                "{key}"
            );
        }
        assert_eq!(reason(&config, RESERVES_SPACE), None);
        assert_eq!(reason(&config, "reserved"), None);
        // The reservation turned off: the space it reserves says so in its own words.
        config["surface"][2]["reserves_space"] = json!(false);
        assert_eq!(
            reason(&config, "reserved").as_deref(),
            Some("Needs Reserve screen space on")
        );
        // A row that waits on something else keeps its own words.
        config["surface"][2]["auto_hide"] = json!(true);
        config["surface"][2]["collapsed_hint"] = json!("none");
        assert_eq!(
            reason(&config, "collapsed_hint_width").as_deref(),
            Some("Needs Collapsed hint set to Handle")
        );
    }

    #[test]
    fn a_row_that_does_not_apply_stays_in_the_rows_with_its_reason() {
        let registry = registry();
        let mut config = config();
        let reasons = |config: &Value| -> Vec<(String, Option<String>)> {
            instance_rows(&registry, config, ObjectKind::Dock, "side-dock")
                .into_iter()
                .map(|field| (field.key, field.inactive))
                .collect()
        };
        let reason = |rows: &[(String, Option<String>)], key: &str| {
            rows.iter()
                .find(|(candidate, _)| candidate == key)
                .unwrap_or_else(|| panic!("{key} is a row"))
                .1
                .clone()
        };
        // Auto-hide applies: neither Visibility nor the delay carries a reason.
        let rows = reasons(&config);
        assert_eq!(reason(&rows, VISIBILITY), None);
        assert_eq!(reason(&rows, "auto_hide_delay"), None);
        // Always on top: the delay stays, greyed, and says what it needs.
        config["surface"][2]["auto_hide"] = json!(false);
        let above = reasons(&config);
        assert_eq!(above.len(), rows.len(), "no row disappears");
        assert_eq!(
            reason(&above, VISIBILITY),
            None,
            "Visibility always applies"
        );
        let delay = reason(&above, "auto_hide_delay").expect("the delay does not apply");
        assert!(
            delay.starts_with("Needs ") && delay.contains("Auto-hide"),
            "{delay}"
        );
        // The fields are the rows that apply.
        let fields = instance_fields(&registry, &config, ObjectKind::Dock, "side-dock");
        assert_eq!(
            fields.len(),
            above
                .iter()
                .filter(|(_, inactive)| inactive.is_none())
                .count()
        );
    }

    #[test]
    fn an_instance_gloof_named_reads_by_its_edge_and_a_named_one_by_its_name() {
        let registry = registry();
        let config = json!({ "surface": [
            { "type": "bar", "name": "bar", "edge": "top" },
            { "type": "dock", "name": "dock", "edge": "left" },
            { "type": "dock", "name": "dock-2", "edge": "left" },
            { "type": "dock", "name": "dock-3", "edge": "right" },
            { "type": "dock", "name": "games", "edge": "left" },
            { "type": "dock", "name": "dock-4" }
        ] });
        let title = |kind, name: &str| instance_title(&registry, &config, kind, name);
        assert_eq!(title(ObjectKind::StatusBar, "bar"), "Top bar");
        assert_eq!(title(ObjectKind::Dock, "dock"), "Left dock");
        // The second one gloof named on an edge is numbered; a name of the user's does not count.
        assert_eq!(title(ObjectKind::Dock, "dock-2"), "Left dock 2");
        assert_eq!(title(ObjectKind::Dock, "dock-3"), "Right dock");
        assert_eq!(title(ObjectKind::Dock, "games"), "Dock games");
        // Without an edge of its own, the one its type gives.
        let inherited = inherited_edge(&registry, &config, ObjectKind::Dock).expect("an edge");
        assert!(
            title(ObjectKind::Dock, "dock-4")
                .to_lowercase()
                .starts_with(&inherited),
            "{inherited}"
        );
        // An instance the configuration does not hold keeps the title of its name.
        assert_eq!(title(ObjectKind::Dock, "dock-9"), "dock-9");
        // The id a label source is asked with reads back.
        let id = instance_label_id(ObjectKind::Dock, "dock-2");
        assert_eq!(
            instance_of_label_id(&id),
            Some((ObjectKind::Dock, "dock-2"))
        );
        assert_eq!(instance_of_label_id("modules.cpu"), None);
    }

    #[test]
    fn an_edge_taken_on_two_screens_names_the_screen_and_offline_does_not() {
        use crate::overview::{Bounds, MonitorInfo};
        let registry = registry();
        let config = json!({ "surface": [
            { "type": "dock", "name": "dock", "edge": "bottom", "monitor": "primary" },
            { "type": "dock", "name": "dock-2", "edge": "bottom", "monitor": "edid:SECOND" },
            { "type": "dock", "name": "dock-3", "edge": "left", "monitor": "edid:SECOND" },
            { "type": "dock", "name": "dock-4", "edge": "left", "monitor": "edid:SECOND" }
        ] });
        let screen = |target: &str, primary: bool, x: i64| MonitorInfo {
            target: target.to_owned(),
            label: String::new(),
            primary,
            bounds: Some(Bounds {
                x,
                y: 0,
                width: 1920,
                height: 1080,
            }),
            device: None,
        };
        // The core lists the second screen first: the main one is still `Screen 1`.
        let monitors = [
            screen("edid:SECOND", false, 1920),
            screen("edid:MAIN", true, 0),
        ];
        let title =
            |name: &str| instance_title_on(&registry, &config, ObjectKind::Dock, name, &monitors);
        assert_eq!(title("dock"), "Bottom dock \u{b7} Screen 1");
        assert_eq!(title("dock-2"), "Bottom dock \u{b7} Screen 2");
        // Two on one edge of one screen: the number, and no screen while the edge is that one's.
        assert_eq!(title("dock-3"), "Left dock");
        assert_eq!(title("dock-4"), "Left dock 2");
        // Offline, no screen is known: the rank runs across the screens.
        let offline = |name: &str| instance_title(&registry, &config, ObjectKind::Dock, name);
        assert_eq!(offline("dock"), "Bottom dock");
        assert_eq!(offline("dock-2"), "Bottom dock 2");
    }

    #[test]
    fn the_reason_of_an_inactive_row_reads_in_the_words_of_the_row_that_decides() {
        let decider = |reference: &str| match reference {
            "dock.auto-hide" => Some(("Auto-hide".to_owned(), Vec::new())),
            "show" => Some((
                "Show".to_owned(),
                vec![
                    ("all".to_owned(), "All".to_owned()),
                    ("pinned".to_owned(), "Pinned".to_owned()),
                ],
            )),
            _ => None,
        };
        let reason = |expression: &str| inactive_reason(expression, decider);
        assert_eq!(reason("dock.auto-hide = true"), "Needs Auto-hide on");
        assert_eq!(reason("dock.auto-hide = false"), "Needs Auto-hide off");
        assert_eq!(reason("dock.auto-hide != true"), "Needs Auto-hide off");
        assert_eq!(reason("dock.auto-hide"), "Needs Auto-hide on");
        assert_eq!(reason("!dock.auto-hide"), "Needs Auto-hide off");
        assert_eq!(
            reason("show = all or pinned"),
            "Needs Show set to All or Pinned"
        );
        assert_eq!(
            reason("show in [all, pinned]"),
            "Needs Show set to All or Pinned"
        );
        assert_eq!(reason("show == all"), "Needs Show set to All");
        assert_eq!(reason("show != pinned"), "Not with Show set to Pinned");
        // A value without a label reads as it is written; an unknown row says nothing false.
        assert_eq!(reason("show = other"), "Needs Show set to other");
        assert_eq!(reason("elsewhere = 1"), INACTIVE_HERE);
        assert_eq!(reason("show ~ all"), INACTIVE_HERE);
    }

    #[test]
    fn a_status_bar_fills_its_reserved_space_unless_given_a_height() {
        let registry = registry();
        let mut config = config();
        let fields = instance_fields(&registry, &config, ObjectKind::StatusBar, "top");
        assert_eq!(field(&fields, "reserved").inherited, Some(json!(44)));
        config["surface"][0]["reserved"] = json!(36);
        let fields = instance_fields(&registry, &config, ObjectKind::StatusBar, "top");
        assert_eq!(
            field(&fields, "thickness").inherited,
            Some(json!(36)),
            "the default thickness"
        );
        config["defaults"]["bar"] = json!({ "thickness": 28 });
        let fields = instance_fields(&registry, &config, ObjectKind::StatusBar, "top");
        assert_eq!(field(&fields, "thickness").inherited, Some(json!(28)));
        config["defaults"]["bar"] = json!({ "reserved": 30 });
        let fields = instance_fields(&registry, &config, ObjectKind::StatusBar, "top");
        assert_eq!(field(&fields, "reserved").inherited, Some(json!(30)));
    }

    #[test]
    fn a_status_bar_has_no_dock_only_property() {
        let registry = registry();
        let fields = instance_fields(&registry, &config(), ObjectKind::StatusBar, "top");
        // It auto-hides like a Dock, without a handle or a place under the windows.
        assert!(fields.iter().any(|field| field.key == "auto_hide"));
        assert!(
            fields
                .iter()
                .all(|field| { !field.key.starts_with("collapsed_hint") && field.key != "on_top" })
        );
        assert!(fields.iter().all(|field| field.key != "reserves_space"));
        assert!(fields.iter().all(|field| field.key != VISIBILITY));
    }

    #[test]
    fn a_bar_s_reserve_says_whether_it_follows_its_thickness() {
        let registry = registry();
        let mut config = config();
        let rows = |config: &Value| instance_rows(&registry, config, ObjectKind::StatusBar, "top");
        // Nothing written: the bar fills its band, the two read the same.
        let both = rows(&config);
        assert!(reserve_follows_thickness(&both));
        assert!(
            field(&both, "reserved")
                .hint
                .as_deref()
                .unwrap()
                .starts_with("Follows")
        );
        // A reserve set apart says so.
        config["surface"][0]["thickness"] = json!(30);
        let apart = rows(&config);
        assert!(!reserve_follows_thickness(&apart));
        assert!(
            field(&apart, "reserved")
                .hint
                .as_deref()
                .unwrap()
                .starts_with("Set apart")
        );
        // A floating bar (no reserve) follows nothing.
        config["surface"][0]["thickness"] = json!(0);
        config["surface"][0]["reserved"] = json!(0);
        assert!(!reserve_follows_thickness(&rows(&config)));
    }

    #[test]
    fn default_values_show_the_product_constant_when_nothing_is_written() {
        let registry = registry();
        let fields = defaults_fields(&registry, &config(), ObjectKind::Dock);
        let height = field(&fields, "thickness");
        assert_eq!(height.explicit, Some(json!(96)));
        assert_eq!(height.inherited, Some(json!(110)), "the product constant");
        assert!(!height.inherits);
        let edge = field(&fields, "edge");
        assert_eq!(edge.explicit, None);
        assert_eq!(edge.effective_text(), "bottom");
        let wake = field(&fields, "auto_hide_wake");
        assert_eq!(wake.effective_text(), "4");
    }

    #[test]
    fn bar_defaults_do_not_carry_dock_properties() {
        let registry = registry();
        let keys: Vec<String> = defaults_fields(&registry, &config(), ObjectKind::StatusBar)
            .into_iter()
            .map(|field| field.key)
            .collect();
        // The auto-hide, whose delays wait for it to be on; no handle, nothing under the
        // windows.
        assert_eq!(keys, ["edge", "thickness", "reserved", "auto_hide"]);
    }

    // --- writes --------------------------------------------------------------------------------

    #[test]
    fn writing_an_instance_value_is_a_draft_change_and_removing_it_restores_inheritance() {
        let baseline = config();
        let mut draft = baseline.clone();
        assert!(set_instance_field(
            &mut draft,
            &baseline,
            ObjectKind::Dock,
            "side-dock",
            "thickness",
            Some(json!(80))
        ));
        assert_eq!(draft["surface"][2]["thickness"], 80);
        assert_ne!(draft, baseline);
        assert!(set_instance_field(
            &mut draft,
            &baseline,
            ObjectKind::Dock,
            "side-dock",
            "thickness",
            None
        ));
        assert_eq!(
            draft, baseline,
            "no override left: the draft is clean again"
        );
        assert!(!set_instance_field(
            &mut draft,
            &baseline,
            ObjectKind::Dock,
            "nope",
            "thickness",
            Some(json!(1))
        ));
    }

    #[test]
    fn a_number_keeps_the_float_style_of_the_baseline() {
        let baseline = config();
        let mut draft = baseline.clone();
        // 120.0 in the baseline: writing 96 then 120 again must leave no difference.
        set_instance_field(
            &mut draft,
            &baseline,
            ObjectKind::Dock,
            "main-dock",
            "thickness",
            Some(json!(96)),
        );
        assert_eq!(draft["surface"][1]["thickness"], json!(96.0));
        set_instance_field(
            &mut draft,
            &baseline,
            ObjectKind::Dock,
            "main-dock",
            "thickness",
            Some(json!(120)),
        );
        assert_eq!(draft, baseline);
        // The same value, said differently, does not even touch the draft.
        set_instance_field(
            &mut draft,
            &baseline,
            ObjectKind::Dock,
            "main-dock",
            "thickness",
            Some(json!(120)),
        );
        assert_eq!(draft, baseline);
    }

    #[test]
    fn default_values_are_written_pruned_and_restored() {
        let baseline = json!({ "surface": [{ "type": "dock", "name": "d" }] });
        let mut draft = baseline.clone();
        set_default_field(
            &mut draft,
            &baseline,
            ObjectKind::Dock,
            "thickness",
            Some(json!(72)),
        );
        set_default_field(
            &mut draft,
            &baseline,
            ObjectKind::Dock,
            "edge",
            Some(json!("top")),
        );
        assert_eq!(
            draft["defaults"]["dock"],
            json!({ "thickness": 72, "edge": "top" })
        );
        assert_eq!(
            default_override_count(&registry(), &draft, ObjectKind::Dock),
            2
        );
        set_default_field(&mut draft, &baseline, ObjectKind::Dock, "thickness", None);
        assert_eq!(draft["defaults"]["dock"], json!({ "edge": "top" }));
        restore_defaults(&mut draft, &baseline, ObjectKind::Dock);
        assert_eq!(draft, baseline, "the emptied tables are gone");
        // Removing what was never written changes nothing.
        set_default_field(&mut draft, &baseline, ObjectKind::Dock, "thickness", None);
        assert_eq!(draft, baseline);
    }

    #[test]
    fn pruning_keeps_only_the_tables_that_the_baseline_holds_empty() {
        let baseline = json!({
            "defaults": { "bar": { "thickness": 44 }, "dock": {}, "modules": {} }
        });
        let mut draft = baseline.clone();
        set_default_field(
            &mut draft,
            &baseline,
            ObjectKind::StatusBar,
            "thickness",
            None,
        );
        assert!(
            draft["defaults"].get("bar").is_none(),
            "the baseline's table was not empty: the emptied one is not written back"
        );
        assert_eq!(
            draft["defaults"]["dock"],
            json!({}),
            "empty in the baseline"
        );
        restore_defaults(&mut draft, &baseline, ObjectKind::StatusBar);
        assert!(
            draft["defaults"].get("modules").is_some(),
            "modules is empty in the baseline too"
        );
    }

    #[test]
    fn module_defaults_are_written_and_restored_per_type() {
        let baseline = json!({ "surface": [] });
        let mut draft = baseline.clone();
        set_module_default(
            &mut draft,
            &baseline,
            "clock",
            "format",
            Some(json!("HH:mm")),
        );
        set_module_default(&mut draft, &baseline, "cpu", "leading", Some(json!("icon")));
        assert_eq!(draft["defaults"]["modules"]["clock"]["format"], "HH:mm");
        let registry = registry();
        let schema = ConfigSchema::from_registry(&registry);
        assert_eq!(
            module_default_override_count(&registry, &schema, &draft, "cpu"),
            0,
            "a written value equal to the product constant is not a change"
        );
        set_module_default(
            &mut draft,
            &baseline,
            "cpu",
            "leading",
            Some(json!("label")),
        );
        assert_eq!(
            module_default_override_count(&registry, &schema, &draft, "cpu"),
            1
        );
        set_module_default(&mut draft, &baseline, "cpu", "leading", Some(json!("icon")));
        restore_module_defaults(&mut draft, &baseline, "clock");
        assert!(draft["defaults"]["modules"].get("clock").is_none());
        set_module_default(&mut draft, &baseline, "cpu", "leading", None);
        assert_eq!(draft, baseline);
    }

    /// Save and restart, then undo, must bring the document back to the one the profile
    /// started with. Once the first Save has made `system_menu.design` the baseline, removing the
    /// option must not leave the now empty `system_menu` table behind (the baseline's table is not
    /// empty, so keeping it would write `[defaults.modules.system_menu]` for nothing).
    #[test]
    fn undoing_a_saved_default_returns_to_the_initial_document() {
        let initial = json!({ "surface": [{ "type": "dock", "name": "d" }] });
        let mut draft = initial.clone();
        set_module_default(
            &mut draft,
            &initial,
            "system_menu",
            "design",
            Some(json!("power")),
        );
        let saved = draft.clone();
        assert_ne!(saved, initial);
        // After the first Save the baseline is the saved document.
        set_module_default(&mut draft, &saved, "system_menu", "design", None);
        assert_eq!(draft, initial, "the emptied tables are gone");
        // The same through the type defaults and the instance-less restore.
        let mut draft = saved.clone();
        restore_module_defaults(&mut draft, &saved, "system_menu");
        assert_eq!(draft, initial);
        let mut with_dock = initial.clone();
        set_default_field(
            &mut with_dock,
            &initial,
            ObjectKind::Dock,
            "thickness",
            Some(json!(72)),
        );
        let saved = with_dock.clone();
        set_default_field(&mut with_dock, &saved, ObjectKind::Dock, "thickness", None);
        assert_eq!(with_dock, initial);
    }

    // --- Modules --------------------------------------------------------------------------

    #[test]
    fn module_options_inherit_from_module_defaults_then_the_product() {
        let registry = registry();
        let schema = ConfigSchema::from_registry(&registry);
        let config = config();
        let occurrence = Map::from_iter([("max_visible".to_owned(), json!(12))]);
        let fields = module_fields(
            &registry,
            &schema,
            &config,
            "applications",
            Some(&occurrence),
            Some(ObjectKind::StatusBar),
        );
        let windows = field(&fields, "windows");
        assert_eq!(windows.explicit, None);
        assert_eq!(
            windows.inherited,
            Some(json!("this_monitor")),
            "Module defaults"
        );
        assert!(windows.inherits);
        let preview = field(&fields, "preview");
        assert_eq!(preview.inherited, Some(json!(true)), "the product constant");
        let visible = field(&fields, "max_visible");
        assert_eq!(visible.explicit, Some(json!(12)));
        assert_eq!(visible.inherited, Some(json!(0)));
        assert!(
            fields.iter().all(|field| field.key != "window_counter"),
            "dock-only options are left out of a status bar"
        );
    }

    /// The artwork, the label overrides and the description overrides of the System menu are
    /// no options any more, and the Button group they made has nothing left to show; Start
    /// keeps its Click.
    #[test]
    fn the_system_menu_shows_no_artwork_and_no_overrides_and_no_empty_button_group() {
        let registry = registry();
        let schema = ConfigSchema::from_registry(&registry);
        // A file that still holds them: they are read and shown nowhere.
        let mut config = config();
        config["surface"][1]["end"] = json!([{
            "type": "system_menu",
            "design": "power",
            "labels": { "lock": "Seal" },
            "descriptions": { "lock": "Seals it" }
        }]);
        let occurrence = occurrence_at(&config, ObjectKind::Dock, "main-dock", Zone::End, 0)
            .expect("the System menu");
        for options in [None, Some(&occurrence.options)] {
            let fields = module_fields(
                &registry,
                &schema,
                &config,
                "system_menu",
                options,
                Some(ObjectKind::Dock),
            );
            let keys: Vec<&str> = fields.iter().map(|field| field.key.as_str()).collect();
            for retired in ["design", "labels", "descriptions"] {
                assert!(!keys.contains(&retired), "{retired} in {keys:?}");
            }
            assert!(keys.contains(&"popup_surface"), "{keys:?}");
            assert!(field(&fields, "popup_surface").visual);
            let sections = option_sections(&fields);
            let titles: Vec<&str> = sections.iter().map(|(title, _)| *title).collect();
            assert!(!titles.contains(&"Button"), "{titles:?}");
            assert!(titles.contains(&"Menu items"), "{titles:?}");
        }
        let start = module_fields(
            &registry,
            &schema,
            &config,
            "start",
            None,
            Some(ObjectKind::Dock),
        );
        assert_eq!(
            start
                .iter()
                .map(|field| field.key.as_str())
                .collect::<Vec<_>>(),
            ["click"]
        );
    }

    #[test]
    fn module_options_follow_their_conditions_and_skip_former_ones() {
        let registry = registry();
        let schema = ConfigSchema::from_registry(&registry);
        let config = config();
        let keys = |occurrence: &Map<String, Value>| -> Vec<String> {
            module_fields(
                &registry,
                &schema,
                &config,
                "applications",
                Some(occurrence),
                Some(ObjectKind::Dock),
            )
            .into_iter()
            .map(|field| field.key)
            .collect()
        };
        // Product default `group_pinned = "start"`: the separator appears without a
        // value.
        assert!(keys(&Map::new()).contains(&"separator".to_owned()));
        let ungrouped = Map::from_iter([("group_pinned".to_owned(), json!("ungrouped"))]);
        assert!(!keys(&ungrouped).contains(&"separator".to_owned()));
        let grouped = Map::from_iter([("group_pinned".to_owned(), json!("end"))]);
        assert!(keys(&grouped).contains(&"separator".to_owned()));
        // `show`: the window scope follows Pinned apps and its separator, and a
        // pinned-only list hides all three; a running-only list keeps the window scope.
        let all = keys(&Map::new());
        let rank = |key: &str| all.iter().position(|k| k == key).expect(key);
        assert!(rank("show") < rank("group_pinned"));
        assert!(rank("group_pinned") < rank("separator"));
        assert!(rank("separator") < rank("windows"));
        let pinned = keys(&Map::from_iter([("show".to_owned(), json!("pinned"))]));
        for hidden in ["group_pinned", "separator", "windows"] {
            assert!(!pinned.contains(&hidden.to_owned()), "{hidden}");
        }
        let running = keys(&Map::from_iter([("show".to_owned(), json!("running"))]));
        assert!(running.contains(&"windows".to_owned()));
        assert!(!running.contains(&"group_pinned".to_owned()));
        // A Status bar has `show` too, with its window scope; the grouping of pinned
        // apps and the separator stay Dock options.
        let bar_keys = |occurrence: &Map<String, Value>| -> Vec<String> {
            module_fields(
                &registry,
                &schema,
                &config,
                "applications",
                Some(occurrence),
                Some(ObjectKind::StatusBar),
            )
            .into_iter()
            .map(|field| field.key)
            .collect()
        };
        let bar = bar_keys(&Map::new());
        assert!(bar.contains(&"show".to_owned()));
        assert!(bar.contains(&"windows".to_owned()));
        assert!(bar.contains(&"max_visible".to_owned()));
        for dock_only in ["group_pinned", "separator"] {
            assert!(!bar.contains(&dock_only.to_owned()), "{dock_only}");
        }
        // A pinned-only Status bar list shows no running application: no window scope either.
        let bar_pinned = bar_keys(&Map::from_iter([("show".to_owned(), json!("pinned"))]));
        assert!(bar_pinned.contains(&"show".to_owned()));
        assert!(!bar_pinned.contains(&"windows".to_owned()));
        assert!(
            bar_keys(&Map::from_iter([("show".to_owned(), json!("running"))]))
                .contains(&"windows".to_owned())
        );
        let menu = module_fields(
            &registry,
            &schema,
            &config,
            "system_menu",
            Some(&Map::new()),
            None,
        );
        for retired in ["gap", "width", "height"] {
            assert!(menu.iter().all(|field| field.key != retired), "{retired}");
        }
        assert!(
            menu.iter()
                .all(|field| field.key != "monitor" && field.key != "bounds"),
            "the overlay options need popup_surface = overlay"
        );
    }

    fn section_keys(fields: &[Field]) -> Vec<(String, Vec<String>)> {
        option_sections(fields)
            .into_iter()
            .map(|(title, options)| {
                (
                    title.to_owned(),
                    options.iter().map(|field| field.key.clone()).collect(),
                )
            })
            .collect()
    }

    #[test]
    fn options_are_sectioned_ungrouped_first_then_by_first_appearance() {
        let grouped = |id: &str, group: Option<&str>| {
            Field::of(
                &Param {
                    id: format!("modules.demo.{id}"),
                    kind: "bool".to_owned(),
                    default: "true".to_owned(),
                    group: group.map(str::to_owned),
                    ..Param::default()
                },
                None,
                None,
                false,
            )
        };
        // Interleaved on purpose: the function does not rely on the registry keeping groups
        // together (`build.rs` does).
        let fields = [
            grouped("a", Some("Second")),
            grouped("b", None),
            grouped("c", Some("Third")),
            grouped("d", Some("Second")),
            grouped("e", None),
        ];
        let owned = |items: &[&str]| items.iter().map(|item| (*item).to_owned()).collect();
        assert_eq!(
            section_keys(&fields),
            vec![
                (UNGROUPED_OPTIONS.to_owned(), owned(&["b", "e"])),
                ("Second".to_owned(), owned(&["a", "d"])),
                ("Third".to_owned(), owned(&["c"])),
            ]
        );
        // Every option grouped: no empty "Options" section.
        assert_eq!(
            option_sections(&fields[..1])
                .into_iter()
                .map(|(title, _)| title)
                .collect::<Vec<_>>(),
            ["Second"]
        );
        assert!(option_sections(&[]).is_empty());
    }

    #[test]
    fn applications_options_are_sorted_into_their_registry_sections() {
        let registry = registry();
        let schema = ConfigSchema::from_registry(&registry);
        let owned = |items: &[&str]| -> Vec<String> {
            items.iter().map(|item| (*item).to_owned()).collect()
        };
        // Module defaults: every option, in the sections the registry declares, in its order (the
        // open-window indicator is off by default, so "Hide when focused" waits for it).
        let defaults = module_fields(&registry, &schema, &config(), "applications", None, None);
        assert_eq!(
            section_keys(&defaults),
            vec![
                (
                    "Listing".to_owned(),
                    owned(&[
                        "show",
                        "group_pinned",
                        "separator",
                        "windows",
                        "max_visible"
                    ])
                ),
                (
                    "Window list".to_owned(),
                    owned(&["preview", "preview_layout", "preview_thumbnails"])
                ),
                (
                    "Indicators".to_owned(),
                    owned(&[
                        "show_window_counter",
                        "window_counter",
                        "window_counter_from_one",
                        "show_open_indicator",
                    ])
                ),
                (
                    "Unpinning".to_owned(),
                    owned(&["unpin_distance", "unpin_delay"])
                ),
            ]
        );
        // A Dock's occurrence: the same sections; a pinned-only list drops the hidden options
        // but keeps the order of the sections that still have some.
        let pinned = Map::from_iter([("show".to_owned(), json!("pinned"))]);
        let occurrence = module_fields(
            &registry,
            &schema,
            &config(),
            "applications",
            Some(&pinned),
            Some(ObjectKind::Dock),
        );
        let titles: Vec<String> = section_keys(&occurrence)
            .into_iter()
            .map(|(title, _)| title)
            .collect();
        assert_eq!(
            titles,
            ["Listing", "Window list", "Indicators", "Unpinning"]
        );
        assert_eq!(section_keys(&occurrence)[0].1, owned(&["show"]));
        // Tiles always show thumbnails: only the List layout offers the option.
        let tiles = Map::from_iter([("preview_layout".to_owned(), json!("row"))]);
        let occurrence = module_fields(
            &registry,
            &schema,
            &config(),
            "applications",
            Some(&tiles),
            Some(ObjectKind::Dock),
        );
        assert_eq!(
            section_keys(&occurrence)[1],
            (
                "Window list".to_owned(),
                owned(&["preview", "preview_layout"])
            )
        );
        // A Status bar has no unpin gesture: its section is not listed.
        let bar = module_fields(
            &registry,
            &schema,
            &config(),
            "applications",
            Some(&Map::new()),
            Some(ObjectKind::StatusBar),
        );
        let bar_sections = section_keys(&bar);
        assert_eq!(
            bar_sections[0],
            (
                "Listing".to_owned(),
                owned(&["show", "windows", "max_visible"])
            )
        );
        assert!(bar_sections.iter().all(|(title, _)| title != "Unpinning"));
    }

    #[test]
    fn ungrouped_options_open_the_page_under_options() {
        let registry = registry();
        let schema = ConfigSchema::from_registry(&registry);
        let gloofy = module_fields(&registry, &schema, &config(), "brand", None, None);
        let sections = section_keys(&gloofy);
        assert_eq!(sections[0].0, UNGROUPED_OPTIONS);
        assert_eq!(sections[0].1, ["left_click", "right_click", "text"]);
        assert_eq!(sections[1].0, "Animation");
        assert_eq!(sections[1].1[0], "motion");
        // A Module without any group keeps its single "Options" section.
        let cpu = module_fields(&registry, &schema, &config(), "cpu", None, None);
        let titles: Vec<&str> = option_sections(&cpu)
            .into_iter()
            .map(|(title, _)| title)
            .collect();
        assert_eq!(titles, [UNGROUPED_OPTIONS]);
    }

    #[test]
    fn module_defaults_show_the_product_constant_and_the_user_default() {
        let registry = registry();
        let schema = ConfigSchema::from_registry(&registry);
        let fields = module_fields(&registry, &schema, &config(), "applications", None, None);
        let windows = field(&fields, "windows");
        assert_eq!(windows.explicit, Some(json!("this_monitor")));
        assert_eq!(windows.inherited, Some(json!("all")));
        assert!(!windows.inherits);
        assert_eq!(field(&fields, "preview").explicit, None);
    }

    #[test]
    fn only_a_list_whose_product_default_repeats_is_repeatable() {
        let registry = registry();
        let schema = ConfigSchema::from_registry(&registry);
        let repeatable = |module: &str, key: &str| {
            field(
                &module_fields(&registry, &schema, &config(), module, None, None),
                key,
            )
            .repeatable
        };
        assert!(repeatable("datetime", "blocks"));
        assert!(!repeatable("system_menu", "actions"));
        assert!(!repeatable("active_window", "controls"));
    }

    #[test]
    fn a_required_option_without_a_default_has_no_inherited_value() {
        let registry = registry();
        let schema = ConfigSchema::from_registry(&registry);
        let fields = module_fields(
            &registry,
            &schema,
            &config(),
            "label",
            Some(&Map::new()),
            Some(ObjectKind::StatusBar),
        );
        let text = field(&fields, "text");
        assert_eq!(text.inherited, None);
        assert_eq!(text.effective_text(), "");
    }

    // --- composition ----------------------------------------------------------------------

    #[test]
    fn modules_are_added_removed_and_moved_between_zones() {
        let mut config = config();
        let dock = ObjectKind::Dock;
        assert_eq!(
            add_module(&mut config, dock, "side-dock", Zone::Center, "datetime"),
            Some(0)
        );
        assert_eq!(
            add_module(&mut config, dock, "side-dock", Zone::Center, "start"),
            Some(1)
        );
        assert_eq!(
            add_module(&mut config, dock, "side-dock", Zone::Start, "spacer"),
            Some(0)
        );
        let types = |config: &Value, zone: Zone| -> Vec<String> {
            occurrences(config, dock, "side-dock", zone)
                .into_iter()
                .map(|occurrence| occurrence.module_type)
                .collect()
        };
        assert_eq!(types(&config, Zone::Center), ["datetime", "start"]);
        // Across zones: to the front of Right.
        assert_eq!(
            move_module(
                &mut config,
                dock,
                "side-dock",
                (Zone::Center, 1),
                (Zone::End, 0)
            ),
            Some((Zone::End, 0))
        );
        assert_eq!(types(&config, Zone::End), ["start"]);
        // Within a zone, dropping before a later card compensates for the removal.
        add_module(&mut config, dock, "side-dock", Zone::End, "datetime");
        add_module(&mut config, dock, "side-dock", Zone::End, "spacer");
        assert_eq!(
            move_module(
                &mut config,
                dock,
                "side-dock",
                (Zone::End, 0),
                (Zone::End, 3)
            ),
            Some((Zone::End, 2))
        );
        assert_eq!(types(&config, Zone::End), ["datetime", "spacer", "start"]);
        assert!(remove_module(&mut config, dock, "side-dock", Zone::End, 1));
        assert_eq!(types(&config, Zone::End), ["datetime", "start"]);
        assert!(!remove_module(&mut config, dock, "side-dock", Zone::End, 9));
        assert_eq!(
            move_module(
                &mut config,
                dock,
                "side-dock",
                (Zone::Start, 5),
                (Zone::End, 0)
            ),
            None
        );
    }

    #[test]
    fn applications_on_a_status_bar_start_on_their_own_monitor() {
        let mut config = config();
        add_module(
            &mut config,
            ObjectKind::StatusBar,
            "top",
            Zone::Start,
            "applications",
        );
        let added = occurrence_at(&config, ObjectKind::StatusBar, "top", Zone::Start, 1).unwrap();
        assert_eq!(added.options["windows"], "this_monitor");
        add_module(
            &mut config,
            ObjectKind::Dock,
            "side-dock",
            Zone::Start,
            "applications",
        );
        let on_dock =
            occurrence_at(&config, ObjectKind::Dock, "side-dock", Zone::Start, 0).unwrap();
        assert!(on_dock.options.is_empty());
    }

    #[test]
    fn the_catalog_offers_what_the_object_hosts_and_places_some_modules_once() {
        let registry = registry();
        let schema = ConfigSchema::from_registry(&registry);
        let mut config = config();
        let ids = |config: &Value, kind: ObjectKind, name: &str| -> Vec<String> {
            addable_modules(&schema, &ModuleLibrary::default(), config, kind, name)
                .into_iter()
                .map(|module| module.type_name.clone())
                .collect()
        };
        let dock = ids(&config, ObjectKind::Dock, "side-dock");
        assert!(dock.contains(&"applications".to_owned()));
        assert!(!dock.contains(&"cpu".to_owned()), "cpu is a bar module");
        assert!(!dock.contains(&"active_window".to_owned()));
        // The main dock already hosts Applications: once per Dock.
        assert!(!ids(&config, ObjectKind::Dock, "main-dock").contains(&"applications".to_owned()));
        // A bar may host several Applications but only one active window.
        add_module(
            &mut config,
            ObjectKind::StatusBar,
            "top",
            Zone::Start,
            "applications",
        );
        add_module(
            &mut config,
            ObjectKind::StatusBar,
            "top",
            Zone::Start,
            "active_window",
        );
        let bar = ids(&config, ObjectKind::StatusBar, "top");
        assert!(bar.contains(&"applications".to_owned()));
        assert!(!bar.contains(&"active_window".to_owned()));
    }

    #[test]
    fn an_object_accepts_the_module_types_that_name_it_and_no_other() {
        let registry = registry();
        let schema = ConfigSchema::from_registry(&registry);
        let types = |kind: Option<ObjectKind>| -> Vec<String> {
            module_types(&schema, kind)
                .into_iter()
                .map(|module| module.type_name.clone())
                .collect()
        };
        let bar = types(Some(ObjectKind::StatusBar));
        let dock = types(Some(ObjectKind::Dock));
        // CPU is for the Status bar only; Applications is for both; the list is the registry's,
        // whatever the configuration holds.
        assert!(bar.contains(&"cpu".to_owned()));
        assert!(!dock.contains(&"cpu".to_owned()));
        assert!(
            bar.contains(&"applications".to_owned()) && dock.contains(&"applications".to_owned())
        );
        assert!(bar.len() >= 10, "{bar:?}");
        // No object named: every type.
        let all = types(None);
        assert!(bar.iter().chain(&dock).all(|module| all.contains(module)));
        // An object takes a type only by its own `applies_to`: nothing of the Dock is missing.
        for module in module_types(&schema, Some(ObjectKind::Dock)) {
            assert!(module.applies_to.split(',').any(|part| part == "dock"));
        }
    }

    #[test]
    fn the_catalog_does_not_offer_installed_modules_the_host_cannot_draw() {
        let registry = registry();
        let schema = ConfigSchema::from_registry(&registry);
        let config = config();
        let offered = |installed: &ModuleLibrary| -> Vec<String> {
            addable_modules(&schema, installed, &config, ObjectKind::StatusBar, "top")
                .into_iter()
                .map(|module| module.type_name.clone())
                .collect()
        };
        assert!(offered(&ModuleLibrary::default()).contains(&"cpu".to_owned()));
        // `cpu` stands for an installed Module here: any type the library lists is left out.
        let installed =
            ModuleLibrary::from_value(&json!({ "modules": [{ "id": "cpu", "name": "CPU" }] }));
        let bar = offered(&installed);
        assert!(!bar.contains(&"cpu".to_owned()));
        assert!(bar.contains(&"applications".to_owned()));
    }

    #[test]
    fn an_occurrence_option_is_written_and_the_short_form_returns_when_none_is_left() {
        let mut config = config();
        let dock = ObjectKind::Dock;
        // "start" -> object
        assert!(set_occurrence_option(
            &mut config,
            dock,
            "main-dock",
            Zone::Start,
            0,
            "design",
            Some(json!("gloofy"))
        ));
        assert_eq!(
            config["surface"][1]["start"][0],
            json!({ "type": "start", "design": "gloofy" })
        );
        // Same value again changes nothing.
        set_occurrence_option(
            &mut config,
            dock,
            "main-dock",
            Zone::Start,
            0,
            "design",
            Some(json!("gloofy")),
        );
        assert_eq!(
            config["surface"][1]["start"][0],
            json!({ "type": "start", "design": "gloofy" })
        );
        // Removing the last option collapses to the short form.
        set_occurrence_option(
            &mut config,
            dock,
            "main-dock",
            Zone::Start,
            0,
            "design",
            None,
        );
        assert_eq!(config["surface"][1]["start"][0], json!("start"));
        // Explicit false / zero / empty values are overrides, not absences.
        set_occurrence_option(
            &mut config,
            dock,
            "main-dock",
            Zone::Center,
            0,
            "preview",
            Some(json!(false)),
        );
        assert_eq!(
            config["surface"][1]["center"][0],
            json!({ "type": "applications", "preview": false })
        );
        assert!(clear_occurrence_options(
            &mut config,
            dock,
            "main-dock",
            Zone::Center,
            0
        ));
        assert_eq!(config["surface"][1]["center"][0], json!("applications"));
        assert!(!set_occurrence_option(
            &mut config,
            dock,
            "main-dock",
            Zone::Start,
            7,
            "x",
            None
        ));
    }

    // --- lists ----------------------------------------------------------------------------

    fn actions() -> Vec<(String, String)> {
        ["lock", "sleep", "sign_out"]
            .into_iter()
            .map(|value| (value.to_owned(), value.to_owned()))
            .collect()
    }

    #[test]
    fn an_ordered_list_accepts_each_allowed_value_once() {
        let items = vec!["lock".to_owned()];
        let allowed = actions();
        assert_eq!(
            edit_string_list(&items, &allowed, false, &ListEdit::Add("sleep".into())),
            Some(vec!["lock".to_owned(), "sleep".to_owned()])
        );
        assert_eq!(
            edit_string_list(&items, &allowed, false, &ListEdit::Add("lock".into())),
            None
        );
        assert_eq!(
            edit_string_list(&items, &allowed, false, &ListEdit::Add("hibernate".into())),
            None
        );
        let two = vec!["lock".to_owned(), "sleep".to_owned()];
        assert_eq!(
            edit_string_list(&two, &allowed, false, &ListEdit::Move(1, -1)),
            Some(vec!["sleep".to_owned(), "lock".to_owned()])
        );
        assert_eq!(
            edit_string_list(&two, &allowed, false, &ListEdit::Move(0, -1)),
            None
        );
        assert_eq!(
            edit_string_list(&two, &allowed, false, &ListEdit::Move(1, 1)),
            None
        );
        // Drag and drop: at the targeted position, past the end last, in place nothing.
        let three = vec!["lock".to_owned(), "sleep".to_owned(), "restart".to_owned()];
        assert_eq!(
            edit_string_list(&three, &allowed, false, &ListEdit::MoveTo(2, 0)),
            Some(vec![
                "restart".to_owned(),
                "lock".to_owned(),
                "sleep".to_owned()
            ])
        );
        assert_eq!(
            edit_string_list(&three, &allowed, false, &ListEdit::MoveTo(0, usize::MAX)),
            Some(vec![
                "sleep".to_owned(),
                "restart".to_owned(),
                "lock".to_owned()
            ])
        );
        assert_eq!(
            edit_string_list(&three, &allowed, false, &ListEdit::MoveTo(1, 1)),
            None
        );
        assert_eq!(
            edit_string_list(&three, &allowed, false, &ListEdit::MoveTo(3, 0)),
            None
        );
        assert_eq!(
            edit_string_list(&two, &allowed, false, &ListEdit::Remove(0)),
            Some(vec!["sleep".to_owned()])
        );
        assert_eq!(
            edit_string_list(&two, &allowed, false, &ListEdit::Remove(2)),
            None
        );
        // A repeatable list takes the same value again.
        assert_eq!(
            edit_string_list(&items, &allowed, true, &ListEdit::Add("lock".into())),
            Some(vec!["lock".to_owned(), "lock".to_owned()])
        );
        assert_eq!(string_list(Some(&json!(["a", 3, "b"]))), ["a", "b"]);
        assert_eq!(string_list_value(&two), json!(["lock", "sleep"]));
    }

    #[test]
    fn a_string_map_drops_empty_entries_and_vanishes_when_empty() {
        let current = json!({ "lock": "Lock now" });
        assert_eq!(
            edit_string_map(Some(&current), "sleep", "Rest"),
            Some(json!({ "lock": "Lock now", "sleep": "Rest" }))
        );
        assert_eq!(edit_string_map(Some(&current), "lock", "  "), None);
        assert_eq!(edit_string_map(None, "lock", ""), None);
        assert_eq!(
            string_map(Some(&current)),
            [("lock".to_owned(), "Lock now".to_owned())]
        );
    }

    // --- Effects --------------------------------------------------------------------------

    fn effects() -> EffectsContent {
        EffectsContent {
            effects: vec![
                json!({ "id": "magnify", "name": "Dock magnification", "description": "Bigger icons.", "targets": ["dock"] }),
                json!({ "id": "glow", "name": "Attention glow", "targets": ["dock", "bar"] }),
                json!({ "id": "follow", "name": "Focus follow", "targets": ["dock"] }),
                json!({ "id": "clock-fx", "name": "Clock", "targets": ["bar"] }),
                json!({ "id": "pick", "name": "Picky", "targets": ["dock"] }),
            ],
            assignments: vec![
                json!({ "effect": "magnify", "enabled": true, "scope": { "kind": "all_docks" }, "parameters": {}, "overrides": {} }),
                json!({ "effect": "glow", "enabled": true, "scope": { "kind": "all_surfaces" },
                        "overrides": { "side-dock": { "parameters": {}, "enabled": false } } }),
                json!({ "effect": "follow", "enabled": false, "scope": { "kind": "all_docks" } }),
                json!({ "effect": "pick", "enabled": true, "scope": { "kind": "surfaces", "ids": ["main-dock"] } }),
            ],
            surfaces: vec![
                json!({ "id": "main-dock", "kind": "dock" }),
                json!({ "id": "side-dock", "kind": "dock" }),
                json!({ "id": "top", "kind": "bar" }),
            ],
            invalid: Vec::new(),
            issues: Vec::new(),
        }
    }

    #[test]
    fn the_bridge_lists_the_effects_that_can_apply_to_the_object_type() {
        let content = effects();
        let on_side = instance_effects(&content, &content, ObjectKind::Dock, "side-dock");
        let by_id = |id: &str| on_side.iter().find(|effect| effect.id == id).unwrap();
        assert_eq!(
            on_side.len(),
            4,
            "the bar-only effect is not listed for a Dock"
        );
        assert_eq!(by_id("magnify").state, EffectHere::Follows);
        assert_eq!(by_id("magnify").description, "Bigger icons.");
        assert_eq!(by_id("glow").state, EffectHere::OffHere);
        assert_eq!(by_id("follow").state, EffectHere::OffEverywhere);
        assert_eq!(by_id("pick").state, EffectHere::OutOfScope);
        assert!(on_side.iter().all(|effect| !effect.unsaved));
        let on_bar = instance_effects(&content, &content, ObjectKind::StatusBar, "top");
        assert_eq!(
            on_bar
                .iter()
                .map(|effect| effect.id.as_str())
                .collect::<Vec<_>>(),
            ["glow", "clock-fx"]
        );
        assert_eq!(
            on_bar[1].state,
            EffectHere::Unassigned,
            "no assignment at all"
        );
    }

    #[test]
    fn the_switch_writes_a_local_override_in_the_effects_draft() {
        let baseline = effects();
        let mut draft = baseline.clone();
        let dock = ObjectKind::Dock;
        // Off for this Dock only.
        assert!(set_instance_effect(
            &mut draft,
            "magnify",
            dock,
            "side-dock",
            false
        ));
        assert_eq!(
            draft.assignments[0]["overrides"]["side-dock"],
            json!({ "parameters": {}, "enabled": false })
        );
        let rows = instance_effects(&draft, &baseline, dock, "side-dock");
        let magnify = rows.iter().find(|row| row.id == "magnify").unwrap();
        assert_eq!(magnify.state, EffectHere::OffHere);
        assert!(magnify.unsaved);
        // The other Dock still follows.
        assert_eq!(
            instance_effects(&draft, &baseline, dock, "main-dock")
                .iter()
                .find(|row| row.id == "magnify")
                .unwrap()
                .state,
            EffectHere::Follows
        );
        // Follow the Effect again: the override disappears and the draft is clean.
        assert!(set_instance_effect(
            &mut draft,
            "magnify",
            dock,
            "side-dock",
            true
        ));
        assert_eq!(draft, baseline);
        // Glow was already off here: turning it back on keeps the other override fields.
        assert!(set_instance_effect(
            &mut draft,
            "glow",
            dock,
            "side-dock",
            true
        ));
        assert!(draft.assignments[1]["overrides"].get("side-dock").is_none());
    }

    #[test]
    fn an_effect_off_for_all_is_turned_on_for_one_instance() {
        let baseline = effects();
        let mut draft = baseline.clone();
        let dock = ObjectKind::Dock;
        assert!(set_instance_effect(
            &mut draft,
            "follow",
            dock,
            "side-dock",
            true
        ));
        assert_eq!(
            draft.assignments[2]["overrides"]["side-dock"],
            json!({ "parameters": {}, "enabled": true })
        );
        let state = |draft: &EffectsContent, name: &str| {
            instance_effects(draft, &baseline, dock, name)
                .into_iter()
                .find(|row| row.id == "follow")
                .unwrap()
                .state
        };
        assert_eq!(state(&draft, "side-dock"), EffectHere::OnHere);
        assert_eq!(state(&draft, "main-dock"), EffectHere::OffEverywhere);
        // Off again: it follows the others, and the draft is clean.
        assert!(set_instance_effect(
            &mut draft,
            "follow",
            dock,
            "side-dock",
            false
        ));
        assert_eq!(draft.assignments[2]["overrides"], json!({}));
        assert_eq!(state(&draft, "side-dock"), EffectHere::OffEverywhere);
    }

    #[test]
    fn the_switch_does_nothing_for_an_effect_that_is_unassigned_or_out_of_scope() {
        let mut draft = effects();
        let before = draft.clone();
        assert!(!set_instance_effect(
            &mut draft,
            "pick",
            ObjectKind::Dock,
            "side-dock",
            false
        ));
        assert!(!set_instance_effect(
            &mut draft,
            "ghost",
            ObjectKind::Dock,
            "side-dock",
            false
        ));
        assert_eq!(draft, before);
    }

    #[test]
    fn an_unsaved_instance_is_unknown_to_the_effects() {
        let content = effects();
        assert!(instance_known_to_effects(&content, "side-dock"));
        assert!(!instance_known_to_effects(&content, "brand-new"));
    }

    // --- help and values -----------------------------------------------------------------------

    #[test]
    fn help_loses_its_internal_references_and_the_word_surface() {
        assert_eq!(
            user_facing_help(
                "Default anchor edge inherited by every dock. An individual [[surface]] edge wins. (ADR 090)"
            ),
            "Default anchor edge inherited by every dock. An individual instance edge wins."
        );
        assert_eq!(
            user_facing_help("Retired (TASK-62.5 step 3C, ADR 190) compatibility input."),
            "Retired compatibility input."
        );
        assert_eq!(
            user_facing_help("Keeps (up to 4) items (ADR 090, ADR 120)."),
            "Keeps (up to 4) items."
        );
        assert_eq!(user_facing_help("(T11) Plain"), "Plain");
        assert_eq!(user_facing_help("Unclosed (paren"), "Unclosed (paren");
    }

    #[test]
    fn every_registry_description_of_an_object_is_free_of_the_word_surface() {
        let registry = registry();
        let config = config();
        let mut all = Vec::new();
        for kind in [ObjectKind::StatusBar, ObjectKind::Dock] {
            all.extend(defaults_fields(&registry, &config, kind));
            all.extend(instance_fields(&registry, &config, kind, "top"));
        }
        assert!(!all.is_empty());
        for field in all {
            let text = format!("{} {}", field.label, field.description.unwrap_or_default());
            assert!(
                !text.to_lowercase().contains("surface"),
                "{}: {text}",
                field.id
            );
        }
    }

    #[test]
    fn product_defaults_are_read_by_kind() {
        let registry = registry();
        let default_of = |id: &str| product_default(registry.param(id).unwrap());
        assert_eq!(default_of("dock.defaults.thickness"), Some(json!(110)));
        assert_eq!(
            default_of("dock.defaults.reserves-space"),
            Some(json!(false))
        );
        assert_eq!(default_of("dock.defaults.on-top"), Some(json!(true)));
        assert_eq!(default_of("dock.edge"), Some(json!("bottom")));
        assert_eq!(
            default_of("modules.label.text"),
            None,
            "(required) is no value"
        );
        assert_eq!(default_of("modules.brand.text"), None, "(none) is no value");
        // Only `(required)` asks for a value: Gloofy's text is optional.
        let field = |id: &str| Field::of(registry.param(id).unwrap(), None, None, true);
        assert!(field("modules.label.text").required);
        assert!(!field("modules.brand.text").required);
        assert_eq!(
            default_of("modules.system-menu.actions"),
            Some(json!(["lock", "sleep", "sign_out", "restart", "shutdown"]))
        );
        assert_eq!(
            default_of("modules.applications.max-visible"),
            Some(json!(0))
        );
    }

    #[test]
    fn numbers_compare_by_value_and_display_with_their_unit() {
        assert!(loosely_equal(&json!(110), &json!(110.0)));
        assert!(!loosely_equal(&json!(110), &json!(111)));
        assert!(loosely_equal(&json!("a"), &json!("a")));
        let registry = registry();
        let fields = defaults_fields(&registry, &config(), ObjectKind::Dock);
        let delay = field(&fields, "auto_hide_delay");
        assert!(delay.display(&json!(800)).starts_with("800"));
        let visibility = field(&fields, VISIBILITY);
        assert_eq!(
            visibility.display(&json!(VISIBILITY_COVER)),
            "Windows can cover"
        );
    }

    // --- model ---------------------------------------------------------------------------------

    fn model() -> SettingsModel {
        let registry = loof_registry::Registry.to_json();
        let mut model = SettingsModel::new();
        model
            .adopt_snapshot(&crate::Snapshot {
                revision: "r1".into(),
                config: config(),
                registry,
                appearance: json!({
                    "available": true,
                    "library": {
                        "active_theme": "gloof",
                        "active_layers": ["wide"],
                        "themes": [
                            { "id": "gloof", "name": "Gloof", "kind": "base" },
                            { "id": "wide", "name": "Wide dock", "kind": "layer" }
                        ],
                        "stack": []
                    }
                }),
                effects: json!({ "available": false }),
            })
            .unwrap();
        model
    }

    #[test]
    fn an_instance_and_a_default_table_report_their_own_changes() {
        let mut model = model();
        assert!(!model.instance_changed("side-dock"));
        let baseline = model.config().baseline().clone();
        model.config_mut().edit(|config| {
            set_instance_field(
                config,
                &baseline,
                ObjectKind::Dock,
                "side-dock",
                "thickness",
                Some(json!(80)),
            );
        });
        assert!(model.instance_changed("side-dock"));
        assert!(!model.instance_changed("main-dock"));
        assert!(!model.defaults_changed(ObjectKind::Dock));
        model.config_mut().edit(|config| {
            set_default_field(
                config,
                &baseline,
                ObjectKind::Dock,
                "edge",
                Some(json!("top")),
            );
        });
        assert!(model.defaults_changed(ObjectKind::Dock));
        assert!(!model.defaults_changed(ObjectKind::StatusBar));
        let pending = model.pending_changes();
        assert_eq!(pending.len(), 1, "both are the Docks entry: {pending:?}");
        assert_eq!(pending[0].entry, crate::Entry::Docks);
        model.discard_all();
        assert!(!model.instance_changed("side-dock"));
    }

    #[test]
    fn the_composition_summary_names_the_base_and_the_layers() {
        let summary = model().composition_summary();
        assert_eq!(summary.base.as_deref(), Some("Gloof"));
        assert_eq!(summary.layers, ["Wide dock"]);
        assert_eq!(
            SettingsModel::new().composition_summary(),
            CompositionSummary::default()
        );
    }

    #[test]
    fn restoring_a_type_through_the_entry_discard_is_equivalent() {
        let mut model = model();
        let baseline = model.config().baseline().clone();
        model.config_mut().edit(|config| {
            restore_defaults(config, &baseline, ObjectKind::Dock);
            add_instance(config, ObjectKind::Dock);
        });
        assert!(model.config().is_dirty());
        model.discard_entry(crate::Entry::Docks);
        assert!(!model.config().is_dirty(), "{:?}", model.config_changes());
    }
}
