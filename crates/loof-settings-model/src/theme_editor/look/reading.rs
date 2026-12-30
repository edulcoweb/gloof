//! Readable values: the one long form a value is shown in, never raw CSS.
//!
//! ```text
//! color-mix(in srgb, {palette.plane.raised} calc({material.border.opacity} * 100%), transparent)
//!                                                                   →  Raised at 23 %
//! {shape.radius-pill}        →  Pill            999px  →  Pill        24px  →  24 px
//! 0.82                       →  82 %            0.2s   →  200 ms      {shell.background.material} → Windows Blur
//! ```
//!
//! [`read_value`] is pure text work on one value: no resolution of the whole document, only the
//! references that value goes through. The cost is a handful of map lookups per call.

use loof_style::color_alpha::{AlphaPart, parse_color_alpha};
use loof_style::registry::value_set;

use super::tiers::{Tier, has_tiers, tier_of};
use crate::engine::{Values, effective_value_of, js_number_to_string};
use crate::registry::{Param, Registry, pure_alias};
use crate::theme_editor::hierarchy::label_of;

/// How many references a value is followed through before giving up (a cycle guard).
const MAX_HOPS: usize = 8;

/// A value, as the row says it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reading {
    /// The long form: `Raised at 23 %`, `24 px`, `Pill`, `Windows Blur`, `82 %`, `On`.
    pub text: String,
    /// The color of the value, with its hexadecimal and what it follows, for Why:
    /// `Raised #ffffff26 at Border opacity (23 %)`. `None` for anything but a color, and for a color
    /// that is a bare literal.
    pub detail: Option<String>,
    /// The effective value a color swatch is painted with: the references followed down to a
    /// literal (or to the expression that ends the chain; the view resolves the `{id}` it still
    /// carries). `None` for anything but a color.
    pub swatch: Option<String>,
    /// The tier the value follows (`Pill`), `None` for a free value.
    pub tier: Option<Tier>,
    /// The value has no readable form (an unknown expression): `text` is then a neutral word, and
    /// the caller may prefer to hide the value.
    pub unreadable: bool,
}

impl Reading {
    fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }

    fn unreadable(word: &str) -> Self {
        Self {
            text: word.to_owned(),
            unreadable: true,
            ..Self::default()
        }
    }
}

/// The name a color reference goes by in a reading: `Raised`, `Primary`, `Subtle border`.
///
/// The registry label, as the picker lists it (`Primary`, `Hover`, `Attention`, `Motion`,
/// `Pressed`), except for the few ids whose registry label is not what the screen says. `Accent`
/// is the name of `palette.accent.rest`, an alias of its own that follows Primary.
pub fn reference_name(registry: &Registry, id: &str) -> String {
    match id {
        "palette.accent.rest" => "Accent".to_owned(),
        "palette.accent.on" => "On accent".to_owned(),
        "shell.background.color" => "Shared tint".to_owned(),
        _ => label_of(registry, id),
    }
}

/// A reference that reads by its own name, instead of by what it points to.
fn reads_by_name(id: &str) -> bool {
    id.starts_with("palette.") || id == "shell.background.color"
}

/// The colour a colour control edits for `raw`: the references followed down to the value the
/// picker reads. A plain `{id}` is what the engine already follows; `var({id}, fallback)` (the
/// `*.composed.*` colours of the registry) is the same reference, its fallback taken only when `id`
/// gives nothing, as CSS does. Inside an expression (`color-mix(in srgb, var({id}, #fff) 85%,
/// transparent)`), each `var()` becomes the reference it carries, which the picker reads as
/// "token · alpha". Anything else is returned as it is.
pub fn control_color(registry: &Registry, values: &Values, raw: &str) -> String {
    control_color_at(registry, values, raw.trim(), 0)
}

fn control_color_at(registry: &Registry, values: &Values, raw: &str, depth: usize) -> String {
    if depth >= MAX_HOPS {
        return raw.to_owned();
    }
    if let Some(id) = reference_of(raw) {
        let followed = effective_value_of(registry, values, id)
            .ok()
            .filter(|value| !value.trim().is_empty());
        return match followed.or_else(|| var_fallback(raw).map(str::to_owned)) {
            Some(next) => control_color_at(registry, values, next.trim(), depth + 1),
            None => raw.to_owned(),
        };
    }
    vars_as_references(registry, raw, depth)
}

/// The fallback of `var({id}, fallback)`, `None` without one.
fn var_fallback(raw: &str) -> Option<&str> {
    let inner = raw.trim().strip_prefix("var(")?.strip_suffix(')')?;
    let (_, after) = inner.split_once('}')?;
    let fallback = after.trim_start().strip_prefix(',')?.trim();
    (!fallback.is_empty()).then_some(fallback)
}

/// Every `var({id}[, fallback])` of `text` as `{id}` when the registry knows `id`, otherwise as its
/// fallback (itself rewritten). A `var()` that cannot be read is left as it is.
fn vars_as_references(registry: &Registry, text: &str, depth: usize) -> String {
    if depth >= MAX_HOPS || !text.contains("var(") {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("var(") {
        out.push_str(&rest[..start]);
        let open = start + "var".len();
        let Some(close) = matching_paren(rest, open) else {
            out.push_str(&rest[start..]);
            return out;
        };
        let whole = &rest[start..=close];
        let replaced = reference_of(whole).and_then(|id| {
            if registry.param(id).is_some() {
                Some(format!("{{{id}}}"))
            } else {
                var_fallback(whole)
                    .map(|fallback| vars_as_references(registry, fallback, depth + 1))
            }
        });
        out.push_str(replaced.as_deref().unwrap_or(whole));
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    out
}

/// The index of the `)` that closes the `(` at `open`.
fn matching_paren(text: &str, open: usize) -> Option<usize> {
    let mut level = 0usize;
    for (index, character) in text[open..].char_indices() {
        match character {
            '(' => level += 1,
            ')' => {
                level = level.checked_sub(1)?;
                if level == 0 {
                    return Some(open + index);
                }
            }
            _ => {}
        }
    }
    None
}

/// The id a value is a reference to: `{id}` or `var({id}[, fallback])`.
pub(crate) fn reference_of(raw: &str) -> Option<&str> {
    let text = raw.trim();
    if let Some(id) = pure_alias(text) {
        return Some(id);
    }
    let inner = text
        .strip_prefix("var(")?
        .strip_suffix(')')?
        .trim_start()
        .strip_prefix('{')?;
    let end = inner.find('}')?;
    let after = inner[end + 1..].trim_start();
    (after.is_empty() || after.starts_with(',')).then(|| &inner[..end])
}

/// Reads the value `raw` of the parameter `id`. `raw` is what the document writes, or the registry
/// default; `values` is the document the references in it are read from (the stacked values).
pub fn read_value(registry: &Registry, values: &Values, id: &str, raw: &str) -> Reading {
    let raw = raw.trim();
    let Some(param) = registry.param(id) else {
        return Reading::plain(raw);
    };
    let tier = tier_of(registry, values, raw);
    let mut reading = match param.kind.as_str() {
        "color" => read_color(registry, values, raw),
        "bool" => read_bool(registry, values, raw),
        "enum" | "material" => read_choice(registry, values, param, raw),
        "set" => read_set(registry, values, param, raw),
        "length" => read_length(registry, values, param, raw, tier),
        "number" | "integer" | "percent" | "duration" => read_number(registry, values, param, raw),
        _ => read_text(registry, values, raw),
    };
    reading.tier = tier;
    reading
}

/// The value with its references followed (`{a}` → what `a` is worth), for the kinds read as text.
fn followed(registry: &Registry, values: &Values, raw: &str) -> Option<String> {
    match reference_of(raw) {
        Some(id) => effective_value_of(registry, values, id).ok(),
        None => Some(raw.to_owned()),
    }
}

fn read_bool(registry: &Registry, values: &Values, raw: &str) -> Reading {
    match followed(registry, values, raw).as_deref().map(str::trim) {
        Some("1" | "true") => Reading::plain("On"),
        Some("0" | "false" | "") => Reading::plain("Off"),
        _ => Reading::unreadable("Custom"),
    }
}

fn read_choice(registry: &Registry, values: &Values, param: &Param, raw: &str) -> Reading {
    let Some(value) = followed(registry, values, raw) else {
        return Reading::unreadable("Custom");
    };
    let value = value.trim();
    let label = param
        .value_labels
        .iter()
        .flatten()
        .find(|(key, _)| key == value)
        .map_or_else(|| value.to_owned(), |(_, label)| label.clone());
    Reading::plain(label)
}

/// A set: the labels of its values, in their order (`Orbit, Flow, Depth`).
fn read_set(registry: &Registry, values: &Values, param: &Param, raw: &str) -> Reading {
    let Some(value) = followed(registry, values, raw) else {
        return Reading::unreadable("Custom");
    };
    let labels: Vec<String> = value_set::names(&value)
        .map(|name| {
            param
                .value_labels
                .iter()
                .flatten()
                .find(|(key, _)| key == name)
                .map_or_else(|| name.to_owned(), |(_, label)| label.clone())
        })
        .collect();
    Reading::plain(labels.join(", "))
}

fn read_text(registry: &Registry, values: &Values, raw: &str) -> Reading {
    match followed(registry, values, raw) {
        Some(value) if !value.contains('(') => Reading::plain(value.trim()),
        _ => Reading::unreadable("Custom value"),
    }
}

// ---------------------------------------------------------------------------------------------
// Numbers and lengths
// ---------------------------------------------------------------------------------------------

/// `12.5`, never `12.500000001`: two decimals at most, the trailing zeros dropped.
fn format_number(value: f64) -> String {
    js_number_to_string((value * 100.).round() / 100.)
}

fn is_radius(param: &Param) -> bool {
    param
        .id
        .split('.')
        .any(|segment| segment.starts_with("radius"))
}

/// A number from 0 to 1 is a fraction of a whole (an opacity), and reads as a percentage.
fn is_fraction(param: &Param) -> bool {
    param.kind == "number" && param.min == Some(0.) && param.max.is_some_and(|max| max <= 1.)
}

fn read_length(
    registry: &Registry,
    values: &Values,
    param: &Param,
    raw: &str,
    tier: Option<Tier>,
) -> Reading {
    if let Some(tier) = tier {
        return Reading::plain(tier.label());
    }
    let Some(quantity) = quantity(registry, values, raw, 0) else {
        return Reading::unreadable("Custom length");
    };
    let radius = is_radius(param) || has_tiers(registry, param);
    Reading::plain(match quantity.unit {
        Unit::Percent => format!("{} %", format_number(quantity.value)),
        Unit::Ms => format!("{} ms", format_number(quantity.value)),
        Unit::Seconds => format!("{} ms", format_number(quantity.value * 1000.)),
        Unit::Bare | Unit::Px if radius && quantity.value >= 999. => "Pill".to_owned(),
        Unit::Bare | Unit::Px => format!("{} px", format_number(quantity.value)),
    })
}

fn read_number(registry: &Registry, values: &Values, param: &Param, raw: &str) -> Reading {
    let Some(quantity) = quantity(registry, values, raw, 0) else {
        return Reading::unreadable("Custom value");
    };
    let value = quantity.value;
    let unit = param.unit.as_deref().filter(|unit| !unit.is_empty());
    Reading::plain(match quantity.unit {
        Unit::Percent => format!("{} %", format_number(value)),
        Unit::Ms => format!("{} ms", format_number(value)),
        Unit::Seconds => format!("{} ms", format_number(value * 1000.)),
        Unit::Px => format!("{} px", format_number(value)),
        Unit::Bare if is_fraction(param) => format!("{} %", format_percent(value)),
        Unit::Bare if param.kind == "duration" => format!("{} ms", format_number(value)),
        Unit::Bare => match unit {
            Some(unit) => format!("{} {unit}", format_number(value)),
            None => format_number(value),
        },
    })
}

/// `0.82` as `82`, `0.075` as `7.5`: a percentage with two decimals at most.
fn format_percent(fraction: f64) -> String {
    format_number(fraction * 100.)
}

// ---------------------------------------------------------------------------------------------
// A small evaluator: `12px`, `0.2s`, `calc({a} * 2 + 4px)`, `var({a}, 8px)`
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unit {
    Bare,
    Px,
    Ms,
    Seconds,
    Percent,
}

#[derive(Clone, Copy, Debug)]
struct Quantity {
    value: f64,
    unit: Unit,
}

/// The number-with-unit that `text` is worth, references followed. `None` for a color, a word, or
/// anything the four operations cannot make sense of.
fn quantity(registry: &Registry, values: &Values, text: &str, depth: usize) -> Option<Quantity> {
    if depth > MAX_HOPS {
        return None;
    }
    let mut calc = Calc {
        registry,
        values,
        chars: text.trim().chars().collect(),
        position: 0,
        depth,
    };
    let result = calc.sum()?;
    calc.skip_space();
    (calc.position == calc.chars.len()).then_some(result)
}

struct Calc<'a> {
    registry: &'a Registry,
    values: &'a Values,
    chars: Vec<char>,
    position: usize,
    depth: usize,
}

impl Calc<'_> {
    fn skip_space(&mut self) {
        while self
            .chars
            .get(self.position)
            .is_some_and(|c| c.is_whitespace())
        {
            self.position += 1;
        }
    }

    fn peek(&mut self) -> Option<char> {
        self.skip_space();
        self.chars.get(self.position).copied()
    }

    fn eat(&mut self, expected: char) -> bool {
        if self.peek() == Some(expected) {
            self.position += 1;
            true
        } else {
            false
        }
    }

    fn sum(&mut self) -> Option<Quantity> {
        let mut total = self.product()?;
        loop {
            let negative = match self.peek() {
                Some('+') => false,
                Some('-') => true,
                _ => return Some(total),
            };
            self.position += 1;
            let rhs = self.product()?;
            let (lhs_value, rhs_value, unit) = same_unit(total, rhs)?;
            total = Quantity {
                value: if negative {
                    lhs_value - rhs_value
                } else {
                    lhs_value + rhs_value
                },
                unit,
            };
        }
    }

    fn product(&mut self) -> Option<Quantity> {
        let mut total = self.atom()?;
        loop {
            let divide = match self.peek() {
                Some('*') => false,
                Some('/') => true,
                _ => return Some(total),
            };
            self.position += 1;
            let rhs = self.atom()?;
            total = match (total.unit, rhs.unit, divide) {
                (unit, Unit::Bare, false) | (Unit::Bare, unit, false) => Quantity {
                    value: total.value * rhs.value,
                    unit,
                },
                (unit, Unit::Bare, true) if rhs.value != 0. => Quantity {
                    value: total.value / rhs.value,
                    unit,
                },
                (left, right, true) if left == right && rhs.value != 0. => Quantity {
                    value: total.value / rhs.value,
                    unit: Unit::Bare,
                },
                _ => return None,
            };
        }
    }

    fn atom(&mut self) -> Option<Quantity> {
        match self.peek()? {
            '(' => {
                self.position += 1;
                let inner = self.sum()?;
                self.eat(')').then_some(inner)
            }
            '{' => {
                self.position += 1;
                let id = self.until('}')?;
                self.reference(&id)
            }
            c if c.is_ascii_digit() || matches!(c, '.' | '-' | '+') => self.number(),
            c if c.is_ascii_alphabetic() => {
                let word = self.word();
                match word.as_str() {
                    "calc" => {
                        self.eat('(').then_some(())?;
                        let inner = self.sum()?;
                        self.eat(')').then_some(inner)
                    }
                    "var" => self.var(),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn word(&mut self) -> String {
        let start = self.position;
        while self
            .chars
            .get(self.position)
            .is_some_and(|c| c.is_ascii_alphabetic() || *c == '-')
        {
            self.position += 1;
        }
        self.chars[start..self.position].iter().collect()
    }

    /// The text up to the closing `end`, which is consumed.
    fn until(&mut self, end: char) -> Option<String> {
        let start = self.position;
        let offset = self.chars[start..].iter().position(|c| *c == end)?;
        self.position = start + offset + 1;
        Some(self.chars[start..start + offset].iter().collect())
    }

    fn number(&mut self) -> Option<Quantity> {
        let start = self.position;
        if matches!(self.chars.get(self.position), Some('+' | '-')) {
            self.position += 1;
        }
        while self
            .chars
            .get(self.position)
            .is_some_and(|c| c.is_ascii_digit() || *c == '.')
        {
            self.position += 1;
        }
        let value: f64 = self.chars[start..self.position]
            .iter()
            .collect::<String>()
            .parse()
            .ok()?;
        let unit_start = self.position;
        if self.chars.get(self.position) == Some(&'%') {
            self.position += 1;
        } else {
            while self
                .chars
                .get(self.position)
                .is_some_and(|c| c.is_ascii_alphabetic())
            {
                self.position += 1;
            }
        }
        let unit = match self.chars[unit_start..self.position]
            .iter()
            .collect::<String>()
            .to_ascii_lowercase()
            .as_str()
        {
            "" => Unit::Bare,
            "px" => Unit::Px,
            "ms" => Unit::Ms,
            "s" => Unit::Seconds,
            "%" => Unit::Percent,
            _ => return None,
        };
        Some(Quantity { value, unit })
    }

    /// `var({id})` or `var({id}, fallback)`; the position is just after `var`.
    fn var(&mut self) -> Option<Quantity> {
        self.eat('(').then_some(())?;
        self.eat('{').then_some(())?;
        let id = self.until('}')?;
        let referenced = self.reference(&id);
        if self.eat(',') {
            let start = self.position;
            let mut open = 1;
            while let Some(c) = self.chars.get(self.position) {
                match c {
                    '(' => open += 1,
                    ')' => {
                        open -= 1;
                        if open == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
                self.position += 1;
            }
            let fallback: String = self.chars[start..self.position].iter().collect();
            self.eat(')').then_some(())?;
            return referenced
                .or_else(|| quantity(self.registry, self.values, &fallback, self.depth + 1));
        }
        self.eat(')').then_some(())?;
        referenced
    }

    fn reference(&self, id: &str) -> Option<Quantity> {
        let value = effective_value_of(self.registry, self.values, id).ok()?;
        quantity(self.registry, self.values, &value, self.depth + 1)
    }
}

/// Two quantities that can be added: the same unit, or seconds against milliseconds, or a zero.
fn same_unit(left: Quantity, right: Quantity) -> Option<(f64, f64, Unit)> {
    if left.unit == right.unit {
        return Some((left.value, right.value, left.unit));
    }
    match (left.unit, right.unit) {
        (Unit::Seconds, Unit::Ms) => Some((left.value * 1000., right.value, Unit::Ms)),
        (Unit::Ms, Unit::Seconds) => Some((left.value, right.value * 1000., Unit::Ms)),
        (_, Unit::Bare) if right.value == 0. => Some((left.value, 0., left.unit)),
        (Unit::Bare, _) if left.value == 0. => Some((0., right.value, right.unit)),
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------------
// Colors
// ---------------------------------------------------------------------------------------------

/// A literal color in its hexadecimal form: `#rrggbb`, or `#rrggbbaa` when it is not opaque. Reads
/// `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `rgb()` and `rgba()` (commas, or spaces and a slash),
/// and `transparent`. `None` for anything else.
pub fn hex_of(text: &str) -> Option<String> {
    let text = text.trim().to_ascii_lowercase();
    if text == "transparent" {
        return Some("#00000000".to_owned());
    }
    if let Some(digits) = text.strip_prefix('#') {
        if !digits.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let long: String = match digits.len() {
            3 | 4 => digits.chars().flat_map(|c| [c, c]).collect(),
            6 | 8 => digits.to_owned(),
            _ => return None,
        };
        return Some(
            match long.strip_suffix("ff").filter(|rest| rest.len() == 6) {
                Some(opaque) => format!("#{opaque}"),
                None => format!("#{long}"),
            },
        );
    }
    let inner = text
        .strip_prefix("rgba(")
        .or_else(|| text.strip_prefix("rgb("))?
        .strip_suffix(')')?;
    let parts: Vec<&str> = inner
        .split([',', '/', ' '])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    if !(3..=4).contains(&parts.len()) {
        return None;
    }
    let channel = |part: &str| -> Option<u8> {
        let value = match part.strip_suffix('%') {
            Some(percent) => percent.parse::<f64>().ok()? * 2.55,
            None => part.parse::<f64>().ok()?,
        };
        Some(value.round().clamp(0., 255.) as u8)
    };
    let (red, green, blue) = (channel(parts[0])?, channel(parts[1])?, channel(parts[2])?);
    let alpha = match parts.get(3) {
        None => 1.,
        Some(part) => match part.strip_suffix('%') {
            Some(percent) => percent.parse::<f64>().ok()? / 100.,
            None => part.parse::<f64>().ok()?,
        },
    }
    .clamp(0., 1.);
    let alpha = (alpha * 255.).round() as u8;
    Some(if alpha == 255 {
        format!("#{red:02x}{green:02x}{blue:02x}")
    } else {
        format!("#{red:02x}{green:02x}{blue:02x}{alpha:02x}")
    })
}

/// The literal color a reference ends on (`{palette.plane.raised}` → `#ffffff26`).
fn literal_of(registry: &Registry, values: &Values, id: &str) -> Option<String> {
    let value = effective_value_of(registry, values, id).ok()?;
    hex_of(&value)
}

/// `Raised`, `Accent`, or the hexadecimal of a literal base, for a `color-mix` base text.
fn base_name(registry: &Registry, values: &Values, base: &str) -> Option<(String, Option<String>)> {
    match pure_alias(base) {
        Some(id) => Some((
            read_reference(registry, values, id, 0).0,
            literal_of(registry, values, id),
        )),
        None => hex_of(base).map(|hex| (hex.clone(), Some(hex))),
    }
}

/// The reading of a reference to `id`: a name, plus the detail `Name #hex`.
fn read_reference(
    registry: &Registry,
    values: &Values,
    id: &str,
    depth: usize,
) -> (String, Option<String>) {
    let name = reference_name(registry, id);
    let through = registry
        .param(id)
        .is_some_and(|param| param.kind == "color")
        && !reads_by_name(id)
        && depth < MAX_HOPS;
    if through {
        // Another setting of the Theme: it reads as what it is worth, not by its name.
        let raw = values
            .get(id)
            .cloned()
            .or_else(|| registry.param(id).map(|param| param.default.clone()));
        if let Some(raw) = raw {
            let reading = read_color_at(registry, values, &raw, depth + 1);
            if !reading.unreadable {
                return (reading.text, reading.detail);
            }
        }
    }
    let detail = literal_of(registry, values, id).map(|hex| format!("{name} {hex}"));
    (name, detail)
}

fn read_color(registry: &Registry, values: &Values, raw: &str) -> Reading {
    let mut reading = read_color_at(registry, values, raw, 0);
    reading.swatch = swatch_of(registry, values, raw);
    reading
}

fn swatch_of(registry: &Registry, values: &Values, raw: &str) -> Option<String> {
    let swatch = match reference_of(raw) {
        Some(id) => effective_value_of(registry, values, id).ok(),
        None => Some(raw.trim().to_owned()),
    };
    // `auto` is no colour: it has no swatch to draw (the picker draws its own).
    swatch.filter(|swatch| !swatch.eq_ignore_ascii_case(AUTO))
}

/// The word of a colour that is chosen for the consumer (`modules.<type>.icon-color`).
pub const AUTO: &str = "auto";

fn read_color_at(registry: &Registry, values: &Values, raw: &str, depth: usize) -> Reading {
    let raw = raw.trim();
    // `auto` (`value_type = "auto-color"`): the colour the icon has when none is set.
    if raw.eq_ignore_ascii_case(AUTO) {
        return Reading::plain("Auto");
    }
    if let Some(id) = reference_of(raw) {
        let (text, detail) = read_reference(registry, values, id, depth);
        return Reading {
            text,
            detail,
            ..Reading::default()
        };
    }
    if let Some((base, alpha)) = parse_color_alpha(raw) {
        let Some((name, hex)) = base_name(registry, values, &base) else {
            return Reading::unreadable("Custom color");
        };
        let (percent, alpha_detail) = match &alpha {
            AlphaPart::Fixed(fraction) => {
                let percent = format_percent(f64::from(*fraction));
                (percent.clone(), format!("{percent} %"))
            }
            AlphaPart::Linked(id) => {
                let fraction = effective_value_of(registry, values, id)
                    .ok()
                    .and_then(|value| quantity(registry, values, &value, 0))
                    .map_or(0., |quantity| quantity.value);
                let percent = format_percent(fraction);
                let label = label_of(registry, id);
                (percent.clone(), format!("{label} ({percent} %)"))
            }
        };
        let detail = match hex {
            Some(hex) => format!("{name} {hex} at {alpha_detail}"),
            None => format!("{name} at {alpha_detail}"),
        };
        return Reading {
            text: format!("{name} at {percent} %"),
            detail: Some(detail),
            ..Reading::default()
        };
    }
    match hex_of(raw) {
        Some(hex) => Reading::plain(hex),
        None => Reading::unreadable("Custom color"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registry() -> Registry {
        Registry::from_value(&serde_json::json!({
            "facets": [], "roots": [], "nodes": [], "macros": [],
            "params": [
                { "id": "palette.plane.raised", "label": "Raised", "kind": "color", "default": "#14161c", "document": "theme", "level": "simple" },
                { "id": "palette.primary.500", "label": "Primary", "kind": "color", "default": "#b853ca", "document": "theme", "level": "simple" },
                { "id": "palette.primary.400", "label": "Hover", "kind": "color", "default": "#be61ce", "document": "theme", "level": "simple" },
                { "id": "material.border.opacity", "label": "Border opacity", "kind": "number", "default": ".18", "min": 0, "max": 1, "document": "theme", "level": "simple" },
                { "id": "shape.radius", "label": "Default radius", "kind": "length", "default": "8px", "document": "theme", "level": "simple" },
                { "id": "shape.radius-sm", "label": "Small radius", "kind": "length", "default": "5px", "document": "theme", "level": "simple" },
                { "id": "shape.radius-lg", "label": "Large radius", "kind": "length", "default": "20px", "document": "theme", "level": "simple" },
                { "id": "shape.radius-pill", "label": "Radius pill", "kind": "length", "default": "999px", "document": "theme", "level": "advanced" },
                { "id": "dock.frame.radius", "label": "Radius", "kind": "length", "default": "{shape.radius-lg}", "document": "theme", "level": "simple" },
                { "id": "dock.gap", "label": "Gap", "kind": "length", "default": "6px", "document": "theme", "level": "simple" },
                { "id": "dock.double", "label": "Double gap", "kind": "length", "default": "calc({dock.gap} * 2 + 1px)", "document": "theme", "level": "simple" },
                { "id": "dock.var", "label": "Var", "kind": "length", "default": "var({dock.nothing}, 9px)", "document": "theme", "level": "simple" },
                { "id": "dock.border", "label": "Border color", "kind": "color", "default": "color-mix(in srgb, {palette.primary.500} calc({material.border.opacity} * 100%), transparent)", "document": "theme", "level": "simple" },
                { "id": "dock.fill", "label": "Fill color", "kind": "color", "default": "{palette.plane.raised}", "document": "theme", "level": "simple" },
                { "id": "dock.tint", "label": "Tint", "kind": "color", "default": "{dock.fill}", "document": "theme", "level": "simple" },
                { "id": "dock.opacity", "label": "Opacity", "kind": "number", "default": "1", "min": 0, "max": 1, "document": "theme", "level": "simple" },
                { "id": "dock.scale", "label": "Scale", "kind": "number", "default": "0.92", "min": 0.5, "max": 2, "document": "theme", "level": "simple" },
                { "id": "dock.duration", "label": "Duration", "kind": "duration", "default": "0.2s", "document": "theme", "level": "simple" },
                { "id": "dock.delay", "label": "Delay", "kind": "number", "default": "180", "unit": "ms", "document": "theme", "level": "simple" },
                { "id": "dock.on", "label": "On", "kind": "bool", "default": "1", "document": "theme", "level": "simple" },
                { "id": "dock.mode", "label": "Mode", "kind": "enum", "default": "content", "values": ["content", "fill"], "value_labels": [["content", "Fit content"], ["fill", "Full width"]], "document": "theme", "level": "simple" },
                { "id": "dock.moves", "label": "Moves", "kind": "set", "default": "orbit", "min_items": 1, "values": ["drift", "orbit", "flow"], "value_labels": [["drift", "Drift"], ["orbit", "Orbit"], ["flow", "Flow"]], "document": "theme", "level": "simple" }
            ]
        }))
        .unwrap()
    }

    fn values(entries: &[(&str, &str)]) -> Values {
        entries
            .iter()
            .map(|(id, value)| ((*id).to_owned(), (*value).to_owned()))
            .collect()
    }

    fn text(registry: &Registry, values: &Values, id: &str, raw: &str) -> String {
        read_value(registry, values, id, raw).text
    }

    /// A set reads as the labels of its values, in their order.
    #[test]
    fn a_set_reads_as_the_labels_of_its_values() {
        let registry = registry();
        let none = Values::new();
        assert_eq!(text(&registry, &none, "dock.moves", "orbit"), "Orbit");
        assert_eq!(
            text(&registry, &none, "dock.moves", "drift,flow"),
            "Drift, Flow"
        );
    }

    #[test]
    fn a_color_mix_of_a_reference_reads_as_the_name_and_the_percentage() {
        let registry = registry();
        let none = Values::new();
        let fixed = "color-mix(in srgb, {palette.plane.raised} 23%, transparent)";
        let reading = read_value(&registry, &none, "dock.border", fixed);
        assert_eq!(reading.text, "Raised at 23 %");
        assert_eq!(reading.detail.as_deref(), Some("Raised #14161c at 23 %"));
        let half = "color-mix(in srgb, {palette.primary.500} 7.5%, transparent)";
        assert_eq!(
            text(&registry, &none, "dock.border", half),
            "Primary at 7.5 %"
        );
    }

    #[test]
    fn a_linked_alpha_reads_as_its_current_percentage_and_names_the_opacity_in_the_detail() {
        let registry = registry();
        let theme = values(&[("material.border.opacity", "0.23")]);
        let linked = "color-mix(in srgb, {palette.plane.raised} calc({material.border.opacity} * 100%), transparent)";
        let reading = read_value(&registry, &theme, "dock.border", linked);
        assert_eq!(reading.text, "Raised at 23 %");
        assert_eq!(
            reading.detail.as_deref(),
            Some("Raised #14161c at Border opacity (23 %)")
        );
        // The registry default of the line: the accent at the registry's opacity.
        let default = read_value(
            &registry,
            &Values::new(),
            "dock.border",
            &registry.param("dock.border").unwrap().default,
        );
        assert_eq!(default.text, "Primary at 18 %");
    }

    #[test]
    fn a_reference_reads_by_its_name_and_a_literal_by_its_hexadecimal() {
        let registry = registry();
        let none = Values::new();
        assert_eq!(
            text(&registry, &none, "dock.fill", "{palette.plane.raised}"),
            "Raised"
        );
        assert_eq!(
            text(&registry, &none, "dock.fill", "{palette.primary.500}"),
            "Primary"
        );
        assert_eq!(
            text(&registry, &none, "dock.fill", "{palette.primary.400}"),
            "Hover"
        );
        assert_eq!(
            text(&registry, &none, "dock.fill", "#EDE0D3DE"),
            "#ede0d3de"
        );
        assert_eq!(text(&registry, &none, "dock.fill", "#abc"), "#aabbcc");
        assert_eq!(
            text(&registry, &none, "dock.fill", "rgba(255, 255, 255, .72)"),
            "#ffffffb8"
        );
        assert_eq!(text(&registry, &none, "dock.fill", "rgb(0 0 0)"), "#000000");
        // A setting of the Theme reads as what it is worth.
        assert_eq!(text(&registry, &none, "dock.tint", "{dock.fill}"), "Raised");
        let reading = read_value(&registry, &none, "dock.tint", "{dock.fill}");
        assert_eq!(reading.swatch.as_deref(), Some("#14161c"));
    }

    #[test]
    fn a_var_with_a_fallback_is_the_colour_it_refers_to_for_the_control() {
        let registry = registry();
        let none = Values::new();
        // The `*.composed.*` form: the reference, followed down to its colour.
        assert_eq!(
            control_color(&registry, &none, "var({dock.tint}, #f7f8f8)"),
            "#14161c"
        );
        let theme = values(&[("palette.plane.raised", "#202020")]);
        assert_eq!(
            control_color(&registry, &theme, "var({palette.plane.raised}, #f7f8f8)"),
            "#202020"
        );
        // An id nobody knows: the fallback, as CSS takes it.
        assert_eq!(
            control_color(
                &registry,
                &none,
                "var({dock.nothing}, rgba(255,255,255,.055))"
            ),
            "rgba(255,255,255,.055)"
        );
        // Inside a colour-mix: the reference, which the picker reads as "token · alpha".
        assert_eq!(
            control_color(
                &registry,
                &none,
                "color-mix(in srgb, var({palette.primary.500}, #b853ca) 85%, transparent)"
            ),
            "color-mix(in srgb, {palette.primary.500} 85%, transparent)"
        );
        // What the engine already gave is left alone.
        for plain in [
            "#abcdef",
            "color-mix(in srgb, {palette.plane.raised} 23%, transparent)",
        ] {
            assert_eq!(control_color(&registry, &none, plain), plain);
        }
        // It reads as the colour it refers to, never as raw CSS.
        let reading = read_value(
            &registry,
            &none,
            "dock.fill",
            "var({palette.plane.raised}, #fff)",
        );
        assert_eq!(reading.text, "Raised");
    }

    #[test]
    fn an_unknown_expression_is_unreadable_never_raw_css() {
        let registry = registry();
        let none = Values::new();
        let reading = read_value(
            &registry,
            &none,
            "dock.fill",
            "color-mix(in oklab, red, blue)",
        );
        assert!(reading.unreadable);
        assert!(!reading.text.contains('('), "{}", reading.text);
        let length = read_value(&registry, &none, "dock.gap", "min(4px, 2vw)");
        assert!(length.unreadable && !length.text.contains('('));
    }

    #[test]
    fn lengths_read_in_pixels_and_the_pill_is_a_word() {
        let registry = registry();
        let none = Values::new();
        assert_eq!(text(&registry, &none, "dock.gap", "6px"), "6 px");
        assert_eq!(text(&registry, &none, "dock.gap", "1.5px"), "1.5 px");
        assert_eq!(text(&registry, &none, "dock.gap", "0"), "0 px");
        assert_eq!(text(&registry, &none, "dock.frame.radius", "24px"), "24 px");
        assert_eq!(text(&registry, &none, "dock.frame.radius", "999px"), "Pill");
        assert_eq!(
            text(&registry, &none, "dock.gap", "999px"),
            "999 px",
            "only radii are pills"
        );
    }

    #[test]
    fn a_tier_reads_as_its_label_and_carries_the_tier() {
        let registry = registry();
        let none = Values::new();
        let reading = read_value(&registry, &none, "dock.frame.radius", "{shape.radius-pill}");
        assert_eq!(
            (reading.text.as_str(), reading.tier),
            ("Pill", Some(Tier::Pill))
        );
        let default = read_value(&registry, &none, "dock.frame.radius", "{shape.radius-lg}");
        assert_eq!(
            (default.text.as_str(), default.tier),
            ("Large", Some(Tier::Large))
        );
        let free = read_value(&registry, &none, "dock.frame.radius", "24px");
        assert_eq!(free.tier, None);
    }

    #[test]
    fn calc_and_var_are_evaluated_over_the_references() {
        let registry = registry();
        let none = Values::new();
        let registry_default = registry.param("dock.double").unwrap().default.clone();
        assert_eq!(
            text(&registry, &none, "dock.double", &registry_default),
            "13 px"
        );
        let wide = values(&[("dock.gap", "10px")]);
        assert_eq!(
            text(&registry, &wide, "dock.double", &registry_default),
            "21 px"
        );
        let fallback = registry.param("dock.var").unwrap().default.clone();
        assert_eq!(text(&registry, &none, "dock.var", &fallback), "9 px");
        assert_eq!(text(&registry, &none, "dock.gap", "calc(100% / 4)"), "25 %");
    }

    #[test]
    fn numbers_read_as_percentages_milliseconds_or_plain() {
        let registry = registry();
        let none = Values::new();
        assert_eq!(text(&registry, &none, "dock.opacity", "0.82"), "82 %");
        assert_eq!(text(&registry, &none, "dock.opacity", "0.075"), "7.5 %");
        assert_eq!(text(&registry, &none, "dock.opacity", ".23"), "23 %");
        assert_eq!(text(&registry, &none, "dock.scale", "0.92"), "0.92");
        assert_eq!(text(&registry, &none, "dock.duration", "0.2s"), "200 ms");
        assert_eq!(text(&registry, &none, "dock.duration", "260"), "260 ms");
        assert_eq!(text(&registry, &none, "dock.delay", "180"), "180 ms");
    }

    #[test]
    fn switches_and_choices_read_as_their_labels() {
        let registry = registry();
        let none = Values::new();
        assert_eq!(text(&registry, &none, "dock.on", "1"), "On");
        assert_eq!(text(&registry, &none, "dock.on", "0"), "Off");
        assert_eq!(
            text(&registry, &none, "dock.mode", "content"),
            "Fit content"
        );
        assert_eq!(text(&registry, &none, "dock.mode", "fill"), "Full width");
        assert_eq!(text(&registry, &none, "ghost", "whatever"), "whatever");
    }

    #[test]
    fn the_color_swatch_is_the_value_the_references_end_on() {
        let registry = registry();
        let none = Values::new();
        let reading = read_value(&registry, &none, "dock.fill", "{palette.primary.500}");
        assert_eq!(reading.swatch.as_deref(), Some("#b853ca"));
        let literal = read_value(&registry, &none, "dock.fill", "#ede0d3de");
        assert_eq!(literal.swatch.as_deref(), Some("#ede0d3de"));
        assert_eq!(read_value(&registry, &none, "dock.gap", "6px").swatch, None);
    }
}
