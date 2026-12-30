//! Theme format 10 → 11: the alpha belongs to the colour, the opacity to the layer.
//!
//! Before format 11 a Theme held 56 opacities. 33 were the sibling of a colour (`<base>.color` and
//! `<base>.opacity`), and the renderer drew `colour.a * opacity`. This removes the 26 that only
//! faded their own colour (the chips, the separators, the Dock frame and items, the indicators, the
//! borders and items of the Surfaces) and keeps the seven that fade a whole layer (the background of
//! the Shell, the Bar, the Dock and the four Surfaces), which now fades the grain and the highlight
//! too. A Theme written before the change must render the same after it: this step folds each removed
//! opacity into the alpha of its colour, and the old opacity of a layer into the alpha of its tint.
//!
//! # What is written
//!
//! The alpha is written in the "token · alpha" form (`loof_style::color_alpha`):
//!
//! | the colour was | the opacity was | the colour becomes |
//! |---|---|---|
//! | a literal `#202020` | `0.9` | `rgba(32, 32, 32, 0.9)` (a literal keeps its notation: `#rrggbbaa` when exact) |
//! | a reference `{palette.plane.bg}` | `0.85` | `color-mix(in srgb, {palette.plane.bg} 85%, transparent)` |
//! | a reference | a reference `{material.opacity}` | `color-mix(in srgb, {palette.plane.bg} calc({material.opacity} * 100%), transparent)` |
//! | not in the document | set | the same form, on the colour the document inherited (the registry default, or the colour of the layer above) |
//! | set | not in the document | the same form, with the opacity the registry gave it by default |
//!
//! The opacity of a layer (`shell.background.opacity`, …) is folded into the tint the same way, then
//! removed: it is back to its default, 1. A tint that did not name its colour keeps inheriting: the
//! new default of `shell.background.color` already carries `{material.opacity}`, so a Theme that only
//! set `material.opacity`, or left the tint alone, needs nothing written.
//!
//! The opacity of a colour is read the way the renderer read it, following the inheritance of the
//! *former* registry (a Bar tint opacity falling back on the Shell's, itself on `material.opacity`):
//! the former defaults are listed in [`FORMER`]. Whatever the document does not say is what the
//! former registry said.
//!
//! `dock.frame.shadow-opacity` was the alpha of a black the renderer hard-coded: it becomes the alpha
//! of the new colour `dock.frame.shadow.color`. The three `surfaces.*.frame.shadow-opacity` were read
//! and never drawn: they are dropped.
//!
//! # What cannot be kept
//!
//! A layer (a document of kind `layer`) composes over a base it does not know. Where it set only an
//! opacity, the colour it fades is taken from the registry default, and where it set only a colour it
//! gets the default opacity: identical over the shipped Theme, a different tint over a base that
//! set its own. Every such case is journaled, like an opacity too unusual to read (an expression).

use std::collections::BTreeMap;

use loof_registry::Registry;
use loof_style::color_alpha::{AlphaPart, format_color_alpha, parse_color_alpha};

/// What an opacity was when the document did not set it, in the registry before format 11.
#[derive(Clone, Copy, Debug)]
enum Former {
    /// A literal (`.82`).
    Literal(f32),
    /// Another opacity (`{shell.background.opacity}`).
    Alias(&'static str),
    /// A foundation of the Theme (`{material.border.opacity}`).
    Foundation(&'static str),
}

/// One `(colour, opacity)` pair of the former registry.
struct Pair {
    color: &'static str,
    opacity: &'static str,
    former: Former,
    /// Former names of the opacity: CSS custom properties of a format 3 document, and former ids.
    names: &'static [&'static str],
    /// The opacity of a layer stays in the registry (its default is 1 now); the others are removed.
    layer: bool,
}

const fn pair(
    color: &'static str,
    opacity: &'static str,
    former: Former,
    names: &'static [&'static str],
    layer: bool,
) -> Pair {
    Pair {
        color,
        opacity,
        former,
        names,
        layer,
    }
}

use Former::{Alias, Foundation, Literal};

/// The pairs, parents before the pairs that inherit from them (the fold reads the parent first).
///
/// A colour is named by its current id, the one the fold writes: the document reaches the fold with
/// its renamed ids already followed (`crate::theme_keys::rename_former_ids`). The chip colours were
/// `bar.chips.*.color` in format 10 and 11; format 12 made them `modules.common.chip.*.color`.
/// A removed opacity keeps its former id, being in no registry any more.
const FORMER: &[Pair] = &[
    // The seven layers.
    pair(
        "shell.background.color",
        "shell.background.opacity",
        Foundation("material.opacity"),
        &["--shell-background-opacity"],
        true,
    ),
    pair(
        "bar.background.color",
        "bar.background.opacity",
        Alias("shell.background.opacity"),
        &["--bar-background-opacity"],
        true,
    ),
    pair(
        "dock.background.color",
        "dock.background.opacity",
        Alias("shell.background.opacity"),
        &[
            "--dock-frame-background-opacity",
            "dock.frame.background.opacity",
        ],
        true,
    ),
    pair(
        "surfaces.common.background.color",
        "surfaces.common.background.opacity",
        Alias("shell.background.opacity"),
        &["--popup-surface-background-opacity"],
        true,
    ),
    pair(
        "surfaces.flyout.background.color",
        "surfaces.flyout.background.opacity",
        Alias("surfaces.common.background.opacity"),
        &["--flyout-background-opacity"],
        true,
    ),
    pair(
        "surfaces.overlay.background.color",
        "surfaces.overlay.background.opacity",
        Alias("surfaces.common.background.opacity"),
        &["--overlay-background-opacity"],
        true,
    ),
    pair(
        "surfaces.panel.background.color",
        "surfaces.panel.background.opacity",
        Alias("surfaces.common.background.opacity"),
        &["--panel-background-opacity"],
        true,
    ),
    // The 26 opacities that only faded their own colour.
    pair(
        "modules.common.chip.background.color",
        "bar.chips.background.opacity",
        Literal(0.82),
        &[
            "--bar-module-background-opacity",
            "bar.modules.pill.background.opacity",
        ],
        false,
    ),
    pair(
        "modules.common.chip.border.color",
        "bar.chips.border.opacity",
        Literal(1.0),
        &[
            "--bar-module-border-opacity",
            "bar.modules.pill.border.opacity",
        ],
        false,
    ),
    pair(
        "modules.common.chip.shadow.color",
        "bar.chips.shadow.opacity",
        Literal(0.24),
        &[
            "--bar-module-shadow-opacity",
            "bar.modules.pill.shadow.opacity",
        ],
        false,
    ),
    pair(
        "modules.separator.background.color",
        "modules.separator.background.opacity",
        Literal(1.0),
        &["--separator-background-opacity"],
        false,
    ),
    pair(
        "modules.separator.border.color",
        "modules.separator.border.opacity",
        Literal(1.0),
        &["--separator-border-opacity"],
        false,
    ),
    pair(
        "modules.separator.shadow.color",
        "modules.separator.shadow.opacity",
        Literal(0.0),
        &["--separator-shadow-opacity"],
        false,
    ),
    pair(
        "bar.modules.separator.background.color",
        "bar.modules.separator.background.opacity",
        Alias("modules.separator.background.opacity"),
        &[],
        false,
    ),
    pair(
        "bar.modules.separator.border.color",
        "bar.modules.separator.border.opacity",
        Alias("modules.separator.border.opacity"),
        &[],
        false,
    ),
    pair(
        "bar.modules.separator.shadow.color",
        "bar.modules.separator.shadow.opacity",
        Alias("modules.separator.shadow.opacity"),
        &[],
        false,
    ),
    pair(
        "dock.modules.separator.background.color",
        "dock.modules.separator.background.opacity",
        Alias("modules.separator.background.opacity"),
        &[],
        false,
    ),
    pair(
        "dock.modules.separator.border.color",
        "dock.modules.separator.border.opacity",
        Alias("modules.separator.border.opacity"),
        &[],
        false,
    ),
    pair(
        "dock.modules.separator.shadow.color",
        "dock.modules.separator.shadow.opacity",
        Alias("modules.separator.shadow.opacity"),
        &[],
        false,
    ),
    pair(
        "dock.frame.border.color",
        "dock.frame.border.opacity",
        Foundation("material.border.opacity"),
        &["--dock-frame-border-opacity"],
        false,
    ),
    pair(
        "dock.items.background.color",
        "dock.items.background.opacity",
        Literal(0.0),
        &["--dock-item-background-opacity"],
        false,
    ),
    pair(
        "dock.items.border.color",
        "dock.items.border.opacity",
        Foundation("material.border.opacity"),
        &["--dock-item-border-opacity"],
        false,
    ),
    pair(
        "dock.items.shadow.color",
        "dock.items.shadow.opacity",
        Literal(0.0),
        &["--dock-item-shadow-opacity"],
        false,
    ),
    pair(
        "dock.modules.applications.indicators.counter.shadow.color",
        "dock.modules.applications.indicators.counter.shadow.opacity",
        Literal(0.0),
        &["--window-counter-shadow-opacity"],
        false,
    ),
    pair(
        "dock.modules.applications.indicators.focus.shadow.color",
        "dock.modules.applications.indicators.focus.shadow.opacity",
        Literal(1.0),
        &["--focus-indicator-shadow-opacity"],
        false,
    ),
    pair(
        "dock.modules.applications.indicators.open-window.shadow.color",
        "dock.modules.applications.indicators.open-window.shadow.opacity",
        Literal(1.0),
        &["--open-window-indicator-shadow-opacity"],
        false,
    ),
    pair(
        "surfaces.common.frame.border.color",
        "surfaces.common.frame.border.opacity",
        Foundation("material.border.opacity"),
        &["--popup-surface-frame-border-opacity"],
        false,
    ),
    pair(
        "surfaces.flyout.frame.border.color",
        "surfaces.flyout.frame.border.opacity",
        Alias("surfaces.common.frame.border.opacity"),
        &["--flyout-border-opacity"],
        false,
    ),
    pair(
        "surfaces.panel.frame.border.color",
        "surfaces.panel.frame.border.opacity",
        Alias("surfaces.common.frame.border.opacity"),
        &["--panel-border-opacity"],
        false,
    ),
    pair(
        "surfaces.common.items.background.color",
        "surfaces.common.items.background.opacity",
        Literal(1.0),
        &["--popup-surface-items-background-opacity"],
        false,
    ),
    pair(
        "surfaces.flyout.items.background.color",
        "surfaces.flyout.items.background.opacity",
        Alias("surfaces.common.items.background.opacity"),
        &["--flyout-item-background-opacity"],
        false,
    ),
    pair(
        "surfaces.overlay.items.background.color",
        "surfaces.overlay.items.background.opacity",
        Alias("surfaces.common.items.background.opacity"),
        &["--overlay-item-background-opacity"],
        false,
    ),
    pair(
        "surfaces.panel.items.background.color",
        "surfaces.panel.items.background.opacity",
        Alias("surfaces.common.items.background.opacity"),
        &["--panel-item-background-opacity"],
        false,
    ),
];

/// The opacity of the Dock frame shadow: the alpha of a black the renderer hard-coded.
const DOCK_SHADOW_OPACITY: (&str, &[&str]) = (
    "dock.frame.shadow-opacity",
    &["--dock-frame-shadow-opacity"],
);
const DOCK_SHADOW_COLOR: &str = "dock.frame.shadow.color";
/// What the black of the Dock frame shadow is written as.
const DOCK_SHADOW_BASE: &str = "#000000";

/// The opacities of the frame shadow of the Surfaces: read, never drawn.
const DEAD_SHADOW_OPACITIES: &[(&str, &[&str])] = &[
    (
        "surfaces.common.frame.shadow-opacity",
        &["--popup-surface-frame-shadow-opacity"],
    ),
    (
        "surfaces.flyout.frame.shadow-opacity",
        &["--flyout-shadow-opacity"],
    ),
    (
        "surfaces.panel.frame.shadow-opacity",
        &["--panel-shadow-opacity"],
    ),
];

/// The foundations an opacity may be linked to.
const FOUNDATIONS: &[&str] = &[
    "material.opacity",
    "material.border.opacity",
    "material.shadow-opacity",
    "material.highlight-opacity",
    "material.grain.opacity",
];

/// A readable alpha, or why it is not.
type Alpha = Result<AlphaPart, String>;

/// Every name a pair's opacity may carry in a document, its id first.
fn names_of(pair: &Pair) -> impl Iterator<Item = &'static str> {
    std::iter::once(pair.opacity).chain(pair.names.iter().copied())
}

fn pair_of_opacity(id: &str) -> Option<&'static Pair> {
    FORMER.iter().find(|pair| pair.opacity == id)
}

fn pair_of_color(id: &str) -> Option<&'static Pair> {
    FORMER.iter().find(|pair| pair.color == id)
}

fn first_present(
    values: &BTreeMap<String, String>,
    names: impl Iterator<Item = &'static str>,
) -> Option<&str> {
    names
        .filter_map(|name| values.get(name))
        .map(String::as_str)
        .next()
}

/// The alpha an opacity had: the document's value, or what the former registry gave it.
fn former_alpha(old: &BTreeMap<String, String>, opacity: &str, depth: usize) -> Alpha {
    let Some(pair) = pair_of_opacity(opacity) else {
        return Err(format!("`{opacity}` is not a former opacity"));
    };
    if depth > 8 {
        return Err(format!("`{opacity}` refers to itself"));
    }
    match first_present(old, names_of(pair)) {
        Some(raw) => read_opacity(old, raw, depth),
        None => match pair.former {
            Literal(value) => Ok(AlphaPart::Fixed(value)),
            Foundation(id) => Ok(AlphaPart::Linked(id.to_owned())),
            Alias(id) => former_alpha(old, id, depth + 1),
        },
    }
}

/// The alpha a document value stands for: a number, or a reference to an opacity.
fn read_opacity(old: &BTreeMap<String, String>, raw: &str, depth: usize) -> Alpha {
    let text = raw.trim();
    if let Ok(number) = text.parse::<f32>() {
        return Ok(AlphaPart::Fixed(number.clamp(0.0, 1.0)));
    }
    if let Some(percent) = text
        .strip_suffix('%')
        .and_then(|number| number.trim().parse::<f32>().ok())
    {
        return Ok(AlphaPart::Fixed((percent / 100.0).clamp(0.0, 1.0)));
    }
    if let Some(id) = text
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
    {
        if pair_of_opacity(id).is_some() {
            return former_alpha(old, id, depth + 1);
        }
        if FOUNDATIONS.contains(&id) {
            return Ok(AlphaPart::Linked(id.to_owned()));
        }
        return Err(format!("it refers to `{id}`, which is not an opacity"));
    }
    // A format 3 `var(--shell-background-opacity)` whose name left the registry: the
    // canonicalization could not make it a reference, the former names still know it.
    if let Some(name) = text
        .strip_prefix("var(")
        .and_then(|rest| rest.strip_suffix(')'))
        .map(|inner| inner.split(',').next().unwrap_or(inner).trim())
        && let Some(pair) = FORMER.iter().find(|pair| pair.names.contains(&name))
    {
        return former_alpha(old, pair.opacity, depth + 1);
    }
    Err(format!("`{text}` is not a number or a reference"))
}

/// Whether two alphas are the same.
fn same_alpha(a: &AlphaPart, b: &AlphaPart) -> bool {
    match (a, b) {
        (AlphaPart::Fixed(x), AlphaPart::Fixed(y)) => (x - y).abs() < 0.000_5,
        (AlphaPart::Linked(x), AlphaPart::Linked(y)) => x == y,
        _ => false,
    }
}

/// `(base, alpha)` of a colour value: the token and alpha it carries, or the bare colour at full alpha.
pub(crate) fn split(value: &str) -> (String, AlphaPart) {
    parse_color_alpha(value).unwrap_or_else(|| (value.trim().to_owned(), AlphaPart::Fixed(1.0)))
}

/// What a colour is, for comparing two writings of it: a literal at its final alpha, or a reference
/// (or an unreadable literal) and its alpha part.
#[derive(Debug)]
enum Flat {
    Rgba([f32; 4]),
    Token(String, AlphaPart),
}

/// `r, g, b, a` (each `0..=1`) of a hex or `rgb()`/`rgba()` literal; `None` for any other notation.
fn literal_rgba(text: &str) -> Option<[f32; 4]> {
    let text = text.trim();
    if let Some(hex) = text.strip_prefix('#') {
        if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let digit = |i: usize| {
            u8::from_str_radix(&hex[i..i + 1], 16)
                .ok()
                .map(|v| f32::from(v) / 15.0)
        };
        let pair = |i: usize| {
            u8::from_str_radix(&hex[i..i + 2], 16)
                .ok()
                .map(|v| f32::from(v) / 255.0)
        };
        return match hex.len() {
            3 => Some([digit(0)?, digit(1)?, digit(2)?, 1.0]),
            4 => Some([digit(0)?, digit(1)?, digit(2)?, digit(3)?]),
            6 => Some([pair(0)?, pair(2)?, pair(4)?, 1.0]),
            8 => Some([pair(0)?, pair(2)?, pair(4)?, pair(6)?]),
            _ => None,
        };
    }
    let lower = text.to_ascii_lowercase();
    let inner = lower
        .strip_prefix("rgba(")
        .or_else(|| lower.strip_prefix("rgb("))?
        .strip_suffix(')')?;
    let numbers: Vec<&str> = inner
        .split(|c: char| c == ',' || c == '/' || c.is_whitespace())
        .filter(|part| !part.is_empty())
        .collect();
    let channel = |part: &str| -> Option<f32> {
        match part.strip_suffix('%') {
            Some(percent) => percent.parse::<f32>().ok().map(|v| v / 100.0),
            None => part.parse::<f32>().ok().map(|v| v / 255.0),
        }
    };
    match numbers.as_slice() {
        [r, g, b] => Some([channel(r)?, channel(g)?, channel(b)?, 1.0]),
        [r, g, b, a] => Some([
            channel(r)?,
            channel(g)?,
            channel(b)?,
            parse_alpha(a)?.clamp(0.0, 1.0),
        ]),
        _ => None,
    }
}

fn flat(base: &str, alpha: &AlphaPart) -> Flat {
    match (alpha, literal_rgba(base)) {
        (AlphaPart::Fixed(a), Some([r, g, b, own])) => Flat::Rgba([r, g, b, own * a]),
        _ => Flat::Token(base.to_owned(), alpha.clone()),
    }
}

fn same_flat(a: &Flat, b: &Flat) -> bool {
    match (a, b) {
        (Flat::Rgba(x), Flat::Rgba(y)) => x.iter().zip(y).all(|(x, y)| (x - y).abs() < 0.002),
        (Flat::Token(x, ax), Flat::Token(y, ay)) => x == y && same_alpha(ax, ay),
        _ => false,
    }
}

/// The colour a document value stands for, as `(base, own alpha)` multiplied by `opacity`; `None` when
/// the two alphas cannot be one (a linked alpha on a linked alpha).
fn faded_flat(base: &str, own: &AlphaPart, opacity: &AlphaPart) -> Option<Flat> {
    let alpha = match (own, opacity) {
        (AlphaPart::Fixed(a), AlphaPart::Fixed(b)) => AlphaPart::Fixed(a * b),
        (AlphaPart::Fixed(a), linked) if (a - 1.0).abs() < 0.000_5 => linked.clone(),
        (linked, AlphaPart::Fixed(b)) if (b - 1.0).abs() < 0.000_5 => linked.clone(),
        _ => return None,
    };
    Some(flat(base, &alpha))
}

/// The colour a pair's colour stood for before the fold, without any opacity: the document's own
/// value, else what its registry default inherits (the registry default has the alpha of the former
/// opacity folded in already, which is dropped here).
fn former_base(old: &BTreeMap<String, String>, color: &str, depth: usize) -> (String, AlphaPart) {
    if let Some(raw) = old.get(color) {
        return split(raw);
    }
    let Some(param) = Registry.param(color) else {
        return (String::new(), AlphaPart::Fixed(1.0));
    };
    let default = param.default.trim();
    if depth <= 8
        && let Some(parent) = default
            .strip_prefix('{')
            .and_then(|rest| rest.strip_suffix('}'))
        && pair_of_color(parent).is_some()
    {
        return former_base(old, parent, depth + 1);
    }
    // The default is `base · alpha` where the alpha is the former opacity default: only the base was
    // the colour.
    match parse_color_alpha(default) {
        Some((base, _)) => (base, AlphaPart::Fixed(1.0)),
        None => (default.to_owned(), AlphaPart::Fixed(1.0)),
    }
}

/// What a colour resolves to, as `(base, alpha)`, in the document being written (`new`) when it holds
/// no value for it: its registry default, or the colour it inherits.
fn inherited(new: &BTreeMap<String, String>, color: &str, depth: usize) -> (String, AlphaPart) {
    let Some(param) = Registry.param(color) else {
        return (String::new(), AlphaPart::Fixed(1.0));
    };
    let default = param.default.trim();
    if depth <= 8
        && let Some(parent) = default
            .strip_prefix('{')
            .and_then(|rest| rest.strip_suffix('}'))
        && pair_of_color(parent).is_some()
    {
        return match new.get(parent) {
            Some(value) => split(value),
            None => inherited(new, parent, depth + 1),
        };
    }
    split(default)
}

/// A literal colour with its alpha multiplied by `factor`, in its own notation. `None` when the
/// notation is not one this knows how to rewrite.
fn scale_literal(literal: &str, factor: f32) -> Option<String> {
    let text = literal.trim();
    let scaled_alpha =
        |alpha: f32| ((alpha * factor).clamp(0.0, 1.0) * 10_000.0).round() / 10_000.0;
    if let Some(hex) = text.strip_prefix('#') {
        if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let digit = |i: usize| u8::from_str_radix(&hex[i..i + 1], 16).ok().map(|v| v * 17);
        let pair = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
        let (r, g, b, a) = match hex.len() {
            3 => (digit(0)?, digit(1)?, digit(2)?, 255),
            4 => (digit(0)?, digit(1)?, digit(2)?, digit(3)?),
            6 => (pair(0)?, pair(2)?, pair(4)?, 255),
            8 => (pair(0)?, pair(2)?, pair(4)?, pair(6)?),
            _ => return None,
        };
        let alpha = scaled_alpha(f32::from(a) / 255.0);
        if (alpha - 1.0).abs() < 0.000_5 {
            return Some(format!("#{r:02x}{g:02x}{b:02x}"));
        }
        let byte = alpha * 255.0;
        if (byte - byte.round()).abs() < 0.02 {
            return Some(format!("#{r:02x}{g:02x}{b:02x}{:02x}", byte.round() as u8));
        }
        return Some(format!("rgba({r}, {g}, {b}, {})", trim_number(alpha)));
    }
    let lower = text.to_ascii_lowercase();
    let function = ["rgba(", "rgb(", "oklch("]
        .into_iter()
        .find(|name| lower.starts_with(name))?;
    let inner = text[function.len()..].trim().strip_suffix(')')?;
    if inner.contains('(') {
        return None;
    }
    let name = &text[..function.len() - 1];
    if let Some((channels, alpha)) = inner.split_once('/') {
        // Modern syntax: `rgb(r g b / a)`.
        let alpha = parse_alpha(alpha)?;
        return Some(format!(
            "{name}({} / {})",
            channels.trim(),
            trim_number(scaled_alpha(alpha))
        ));
    }
    if inner.contains(',') {
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
        let (channels, alpha) = match parts.as_slice() {
            [r, g, b] => ([*r, *g, *b], 1.0),
            [r, g, b, a] => ([*r, *g, *b], parse_alpha(a)?),
            _ => return None,
        };
        let name = if name.eq_ignore_ascii_case("rgb") {
            "rgba"
        } else {
            name
        };
        return Some(format!(
            "{name}({}, {}, {}, {})",
            channels[0],
            channels[1],
            channels[2],
            trim_number(scaled_alpha(alpha))
        ));
    }
    let words: Vec<&str> = inner.split_whitespace().collect();
    if words.len() == 3 {
        return Some(format!(
            "{name}({} / {})",
            inner.trim(),
            trim_number(scaled_alpha(1.0))
        ));
    }
    None
}

fn parse_alpha(text: &str) -> Option<f32> {
    let text = text.trim();
    match text.strip_suffix('%') {
        Some(percent) => percent.trim().parse::<f32>().ok().map(|p| p / 100.0),
        None => text.parse().ok(),
    }
}

pub(crate) fn trim_number(value: f32) -> String {
    let mut text = format!("{value:.4}");
    while text.contains('.') && text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}

fn is_reference(base: &str) -> bool {
    base.starts_with('{') && base.ends_with('}')
}

/// A colour (`base` at its own alpha `own`) faded by `opacity`: the value to write.
pub(crate) fn combine(base: &str, own: &AlphaPart, opacity: &AlphaPart) -> String {
    match (own, opacity) {
        (AlphaPart::Fixed(own), AlphaPart::Fixed(opacity)) => {
            if is_reference(base) || parse_color_alpha(base).is_some() {
                return format_color_alpha(base, &AlphaPart::Fixed(own * opacity));
            }
            let factor = own * opacity;
            if (factor - 1.0).abs() < 0.000_05 {
                return base.to_owned();
            }
            scale_literal(base, factor)
                .unwrap_or_else(|| format_color_alpha(base, &AlphaPart::Fixed(factor)))
        }
        (AlphaPart::Fixed(own), linked) => {
            let inner = format_color_alpha(base, &AlphaPart::Fixed(*own));
            format_color_alpha(&inner, linked)
        }
        (linked_own, opacity) => {
            let inner = format_color_alpha(base, linked_own);
            format_color_alpha(&inner, opacity)
        }
    }
}

/// Folds every removed opacity into its colour (see the module documentation). `values` is a
/// document of format 10, already free of renamed ids and canonicalized; returns the journal, one
/// line per change worth telling, and removes from `unknown` the CSS names of the opacities it
/// handled. `layer` is whether the document is a layer. It runs once, when the format number goes
/// from 10 or less to 11: folding twice would fade a colour twice.
pub(crate) fn fold_alpha_into_colors(
    values: &mut BTreeMap<String, String>,
    layer: bool,
    unknown: &mut Vec<String>,
) -> Vec<String> {
    let old = values.clone();
    let mut journal = Vec::new();
    let handled = |names: &[&str]| -> Vec<String> {
        names
            .iter()
            .filter(|name| name.starts_with("--"))
            .map(|name| (*name).to_owned())
            .collect()
    };

    for pair in FORMER {
        let present = first_present(&old, names_of(pair)).is_some();
        let alpha = former_alpha(&old, pair.opacity, 0);
        // The colour is written when the document names it, or when what it inherits is not what
        // it faded to.
        let (base, own) = former_base(&old, pair.color, 0);
        let mut target = None;
        match &alpha {
            Ok(alpha) => {
                let text = combine(&base, &own, alpha);
                let (inherited_base, inherited_alpha) = inherited(values, pair.color, 0);
                let is_default = faded_flat(&base, &own, alpha).is_some_and(|wanted| {
                    same_flat(&wanted, &flat(&inherited_base, &inherited_alpha))
                });
                // A colour the document did not name, or named with what it inherits anyway (the
                // same reduction the earlier formats apply to every document), needs no key.
                if is_default {
                    values.remove(pair.color);
                }
                // A `var(--x)` the migration could not rewrite into a reference (an unknown CSS name) is
                // not a colour the evaluator reads: it falls back to the layer below, with or without
                // an alpha, so it is left as written.
                let unreadable = old
                    .get(pair.color)
                    .is_some_and(|raw| raw.trim_start().starts_with("var("));
                if !is_default && !unreadable && !base.is_empty() {
                    target = Some(text);
                }
            }
            Err(reason) => {
                if present {
                    journal.push(format!(
                        "{}: dropped, {reason}; `{}` keeps its own alpha",
                        pair.opacity, pair.color
                    ));
                }
            }
        }
        if let Some(text) = target {
            let changed = old.get(pair.color).map(String::as_str) != Some(text.as_str());
            if changed {
                let before = old
                    .get(pair.color)
                    .map_or_else(|| "inherited".to_owned(), Clone::clone);
                let detail = match first_present(&old, names_of(pair)) {
                    Some(raw) => format!("opacity {raw}"),
                    None => "its default opacity".to_owned(),
                };
                let mut line = format!(
                    "{}: folded {detail} into the colour ({before} -> {text})",
                    pair.color
                );
                if layer && (!old.contains_key(pair.color) || !present) {
                    line.push_str(" [layer: the colour below is assumed to be the default one]");
                }
                journal.push(line);
            }
            values.insert(pair.color.to_owned(), text);
        }
        for name in names_of(pair) {
            values.remove(name);
        }
        unknown.retain(|entry| !handled(pair.names).contains(entry));
    }

    // The Dock frame shadow: the alpha of a black the renderer hard-coded.
    let (shadow_id, shadow_names) = DOCK_SHADOW_OPACITY;
    if let Some(raw) = first_present(
        &old,
        std::iter::once(shadow_id).chain(shadow_names.iter().copied()),
    ) {
        match read_opacity(&old, raw, 0) {
            Ok(alpha) => {
                let text = combine(DOCK_SHADOW_BASE, &AlphaPart::Fixed(1.0), &alpha);
                let (default_base, default_alpha) = inherited(values, DOCK_SHADOW_COLOR, 0);
                let same = faded_flat(DOCK_SHADOW_BASE, &AlphaPart::Fixed(1.0), &alpha)
                    .is_some_and(|wanted| same_flat(&wanted, &flat(&default_base, &default_alpha)));
                if !same {
                    journal.push(format!(
                        "{DOCK_SHADOW_COLOR}: {shadow_id} {raw} became the alpha of the shadow colour ({text})"
                    ));
                    values.insert(DOCK_SHADOW_COLOR.to_owned(), text);
                }
            }
            Err(reason) => journal.push(format!("{shadow_id}: dropped, {reason}")),
        }
    }
    values.remove(shadow_id);
    for name in shadow_names {
        values.remove(*name);
    }
    unknown.retain(|entry| !handled(shadow_names).contains(entry));

    for (id, names) in DEAD_SHADOW_OPACITIES {
        let had = first_present(&old, std::iter::once(*id).chain(names.iter().copied())).is_some();
        values.remove(*id);
        for name in *names {
            values.remove(*name);
        }
        unknown.retain(|entry| !handled(names).contains(entry));
        if had {
            journal.push(format!("{id}: dropped, the Surfaces draw no shadow"));
        }
    }

    // A value that still points at a removed opacity (`calc({bar.chips.background.opacity} * 2)`)
    // reads what the opacity was.
    let keys: Vec<String> = values.keys().cloned().collect();
    for key in keys {
        let Some(value) = values.get(&key).cloned() else {
            continue;
        };
        if !value.contains('{') {
            continue;
        }
        if let Some(rewritten) = rewrite_references(&old, &value, &mut journal, &key) {
            values.insert(key, rewritten);
        }
    }
    journal
}

/// `value` with every `{removed.opacity}` replaced by what that opacity was.
fn rewrite_references(
    old: &BTreeMap<String, String>,
    value: &str,
    journal: &mut Vec<String>,
    key: &str,
) -> Option<String> {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    let mut changed = false;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[start..]);
            rest = "";
            break;
        };
        let id = &after[..end];
        let removed = pair_of_opacity(id).is_some_and(|pair| !pair.layer)
            || id == DOCK_SHADOW_OPACITY.0
            || DEAD_SHADOW_OPACITIES.iter().any(|(dead, _)| *dead == id);
        if removed {
            let replacement = match pair_of_opacity(id)
                .map(|pair| former_alpha(old, pair.opacity, 0))
            {
                Some(Ok(AlphaPart::Fixed(number))) => Some(trim_number(number)),
                Some(Ok(AlphaPart::Linked(foundation))) => Some(format!("{{{foundation}}}")),
                _ if id == DOCK_SHADOW_OPACITY.0 => Some("{material.shadow-opacity}".to_owned()),
                _ => None,
            };
            match replacement {
                Some(text) => {
                    journal.push(format!("{key}: `{{{id}}}` read as {text}"));
                    out.push_str(&text);
                    changed = true;
                }
                None => {
                    out.push('{');
                    out.push_str(id);
                    out.push('}');
                }
            }
        } else {
            out.push('{');
            out.push_str(id);
            out.push('}');
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    changed.then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    fn fold(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        let mut values = doc(pairs);
        fold_alpha_into_colors(&mut values, false, &mut Vec::new());
        values
    }

    #[test]
    fn a_literal_keeps_its_notation_and_takes_the_alpha() {
        let out = fold(&[
            ("surfaces.common.background.color", "#202020"),
            ("surfaces.common.background.opacity", "0.9"),
            ("modules.common.chip.background.color", "#313244"),
            ("bar.chips.background.opacity", "0.2"),
            ("modules.common.chip.border.color", "rgba(10, 20, 30, 0.5)"),
            ("bar.chips.border.opacity", "0.5"),
            ("dock.items.border.color", "rgb(10 20 30 / 0.5)"),
            ("dock.items.border.opacity", "0.5"),
            ("dock.items.shadow.color", "#000"),
            ("dock.items.shadow.opacity", "0.2"),
        ]);
        assert_eq!(
            out["surfaces.common.background.color"],
            "rgba(32, 32, 32, 0.9)"
        );
        assert_eq!(out["modules.common.chip.background.color"], "#31324433");
        assert_eq!(
            out["modules.common.chip.border.color"],
            "rgba(10, 20, 30, 0.25)"
        );
        assert_eq!(out["dock.items.border.color"], "rgb(10 20 30 / 0.25)");
        // An alpha a byte can hold stays a hex colour.
        assert_eq!(out["dock.items.shadow.color"], "#00000033");
        assert!(!out.keys().any(|key| key.ends_with(".opacity")), "{out:?}");
    }

    #[test]
    fn a_reference_becomes_a_token_and_its_alpha() {
        let out = fold(&[
            (
                "surfaces.flyout.items.background.color",
                "{palette.plane.bg}",
            ),
            ("surfaces.flyout.items.background.opacity", "0.85"),
            ("dock.frame.border.color", "{palette.border.default}"),
            ("dock.frame.border.opacity", "0.15"),
        ]);
        assert_eq!(
            out["surfaces.flyout.items.background.color"],
            "color-mix(in srgb, {palette.plane.bg} 85%, transparent)"
        );
        assert_eq!(
            out["dock.frame.border.color"],
            "color-mix(in srgb, {palette.border.default} 15%, transparent)"
        );
    }

    #[test]
    fn an_opacity_that_is_a_reference_becomes_a_linked_alpha() {
        let out = fold(&[
            ("modules.common.chip.background.color", "{palette.plane.bg}"),
            ("bar.chips.background.opacity", "{material.opacity}"),
            ("dock.items.shadow.opacity", "{material.shadow-opacity}"),
        ]);
        assert_eq!(
            out["modules.common.chip.background.color"],
            "color-mix(in srgb, {palette.plane.bg} calc({material.opacity} * 100%), transparent)"
        );
        // The colour was not in the document: it was the registry black.
        assert_eq!(
            out["dock.items.shadow.color"],
            "color-mix(in srgb, #000000 calc({material.shadow-opacity} * 100%), transparent)"
        );
    }

    #[test]
    fn an_opacity_without_its_colour_fades_the_colour_the_document_inherited() {
        let out = fold(&[
            ("bar.chips.background.opacity", "0"),
            (
                "modules.separator.border.opacity",
                "{material.border.opacity}",
            ),
        ]);
        assert_eq!(
            out["modules.common.chip.background.color"],
            "color-mix(in srgb, {palette.plane.raised} 0%, transparent)"
        );
        assert_eq!(
            out["modules.separator.border.color"],
            "color-mix(in srgb, {palette.border.subtle} calc({material.border.opacity} * 100%), transparent)"
        );
    }

    #[test]
    fn a_colour_without_its_opacity_takes_the_former_default() {
        let out = fold(&[
            ("modules.common.chip.background.color", "#112233"),
            ("dock.frame.border.color", "{palette.primary.700}"),
        ]);
        assert_eq!(
            out["modules.common.chip.background.color"],
            "rgba(17, 34, 51, 0.82)"
        );
        assert_eq!(
            out["dock.frame.border.color"],
            "color-mix(in srgb, {palette.primary.700} calc({material.border.opacity} * 100%), transparent)"
        );
    }

    #[test]
    fn nothing_is_written_when_the_defaults_already_say_it() {
        for pairs in [
            vec![],
            vec![
                ("material.opacity", "0.5"),
                ("material.border.opacity", "0.3"),
            ],
            vec![("shell.background.opacity", "{material.opacity}")],
            vec![("bar.chips.background.opacity", "0.82")],
            vec![("dock.frame.border.opacity", "{material.border.opacity}")],
        ] {
            let out = fold(&pairs);
            let expected: BTreeMap<String, String> = pairs
                .iter()
                .filter(|(key, _)| key.starts_with("material."))
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect();
            assert_eq!(out, expected, "{pairs:?}");
        }
    }

    #[test]
    fn a_layer_opacity_moves_into_the_tint_and_the_inheritance_follows() {
        // Catppuccin shape: the Shell opacity and a Flyout of its own.
        let out = fold(&[
            ("shell.background.opacity", "0.3"),
            ("surfaces.flyout.background.opacity", "0.47"),
        ]);
        assert_eq!(
            out["shell.background.color"],
            "color-mix(in srgb, {palette.plane.surface} 30%, transparent)"
        );
        assert_eq!(
            out["surfaces.flyout.background.color"],
            "color-mix(in srgb, {palette.plane.surface} 47%, transparent)"
        );
        // The Bar, the Dock, the Panel and the Overlay inherit the tint and need nothing.
        for id in [
            "bar.background.color",
            "dock.background.color",
            "surfaces.common.background.color",
            "surfaces.panel.background.color",
            "surfaces.overlay.background.color",
        ] {
            assert!(!out.contains_key(id), "{id}");
        }
        assert!(!out.contains_key("shell.background.opacity"));
        assert!(!out.contains_key("surfaces.flyout.background.opacity"));
    }

    #[test]
    fn a_tint_named_by_the_document_takes_the_opacity_it_inherited() {
        // Nord shape: the Bar names its tint, and the opacity it inherited is the glass setting.
        let out = fold(&[
            ("bar.background.color", "{palette.plane.bg}"),
            ("material.opacity", "0.6"),
        ]);
        assert_eq!(
            out["bar.background.color"],
            "color-mix(in srgb, {palette.plane.bg} calc({material.opacity} * 100%), transparent)"
        );
        // With a Shell opacity of the document, the tint takes that one.
        let out = fold(&[
            ("bar.background.color", "{palette.plane.bg}"),
            ("shell.background.opacity", "0.4"),
        ]);
        assert_eq!(
            out["bar.background.color"],
            "color-mix(in srgb, {palette.plane.bg} 40%, transparent)"
        );
        assert_eq!(
            out["shell.background.color"],
            "color-mix(in srgb, {palette.plane.surface} 40%, transparent)"
        );
    }

    #[test]
    fn a_surface_that_sets_its_own_opacity_leaves_the_inherited_tint_of_the_others() {
        // Gloof shape: the Overlay opacity is linked to the shadow opacity.
        let out = fold(&[(
            "surfaces.overlay.background.opacity",
            "{material.shadow-opacity}",
        )]);
        assert_eq!(
            out["surfaces.overlay.background.color"],
            "color-mix(in srgb, {palette.plane.surface} calc({material.shadow-opacity} * 100%), transparent)"
        );
        assert!(!out.contains_key("shell.background.color"));
        assert!(!out.contains_key("surfaces.flyout.background.color"));
    }

    #[test]
    fn the_dock_shadow_opacity_is_the_alpha_of_a_new_colour() {
        let out = fold(&[("dock.frame.shadow-opacity", "0")]);
        assert_eq!(out["dock.frame.shadow.color"], "#00000000");
        assert!(!out.contains_key("dock.frame.shadow-opacity"));
        let out = fold(&[("dock.frame.shadow-opacity", "0.35")]);
        assert_eq!(out["dock.frame.shadow.color"], "rgba(0, 0, 0, 0.35)");
        // The default said the same: nothing to write.
        let out = fold(&[("dock.frame.shadow-opacity", "{material.shadow-opacity}")]);
        assert!(out.is_empty(), "{out:?}");
    }

    #[test]
    fn the_surface_frame_shadows_that_were_never_drawn_are_dropped() {
        let mut values = doc(&[
            ("surfaces.flyout.frame.shadow-opacity", "0.5"),
            ("surfaces.common.frame.shadow-opacity", "0.1"),
            ("bar.layout.gap", "8px"),
        ]);
        let journal = fold_alpha_into_colors(&mut values, false, &mut Vec::new());
        assert_eq!(values, doc(&[("bar.layout.gap", "8px")]));
        assert_eq!(journal.len(), 2, "{journal:?}");
    }

    #[test]
    fn css_names_of_a_format_3_document_are_read_and_leave_the_loss_report() {
        let mut values = doc(&[
            ("modules.common.chip.background.color", "{palette.plane.bg}"),
            ("--bar-module-background-opacity", "0.5"),
        ]);
        let mut unknown = vec![
            "--bar-module-background-opacity".to_owned(),
            "--other".to_owned(),
        ];
        fold_alpha_into_colors(&mut values, false, &mut unknown);
        assert_eq!(
            values["modules.common.chip.background.color"],
            "color-mix(in srgb, {palette.plane.bg} 50%, transparent)"
        );
        assert!(!values.contains_key("--bar-module-background-opacity"));
        assert_eq!(unknown, ["--other"]);
    }

    #[test]
    fn a_reference_to_a_removed_opacity_reads_what_it_was() {
        let out = fold(&[
            ("bar.chips.background.opacity", "0.4"),
            (
                "dock.items.gap",
                "calc({bar.chips.background.opacity} * 10px)",
            ),
        ]);
        assert_eq!(out["dock.items.gap"], "calc(0.4 * 10px)");
    }

    #[test]
    fn an_unreadable_opacity_is_dropped_and_journaled() {
        let mut values = doc(&[
            ("modules.common.chip.background.color", "#112233"),
            ("bar.chips.background.opacity", "calc(0.5 + 0.1)"),
        ]);
        let journal = fold_alpha_into_colors(&mut values, false, &mut Vec::new());
        assert_eq!(
            values,
            doc(&[("modules.common.chip.background.color", "#112233")])
        );
        assert_eq!(journal.len(), 1, "{journal:?}");
    }

    #[test]
    fn a_colour_that_already_has_an_alpha_keeps_it_and_takes_the_opacity() {
        let out = fold(&[
            (
                "modules.common.chip.background.color",
                "color-mix(in srgb, {palette.plane.bg} 50%, transparent)",
            ),
            ("bar.chips.background.opacity", "0.5"),
            ("modules.common.chip.border.color", "rgba(0, 0, 0, .5)"),
            ("bar.chips.border.opacity", "0.5"),
            (
                "dock.items.border.color",
                "color-mix(in srgb, {palette.primary.500} calc({material.opacity} * 100%), transparent)",
            ),
            ("dock.items.border.opacity", "0.5"),
        ]);
        assert_eq!(
            out["modules.common.chip.background.color"],
            "color-mix(in srgb, {palette.plane.bg} 25%, transparent)"
        );
        assert_eq!(
            out["modules.common.chip.border.color"],
            "rgba(0, 0, 0, 0.25)"
        );
        // Two alphas that cannot be one: the second fades the first.
        assert_eq!(
            out["dock.items.border.color"],
            "color-mix(in srgb, color-mix(in srgb, {palette.primary.500} calc({material.opacity} * 100%), transparent) 50%, transparent)"
        );
    }

    /// What the migration writes is what the evaluator reads: the colour resolves to the alpha the
    /// opacity gave it, for a fixed, a linked and a nested alpha.
    #[test]
    fn what_is_written_resolves_to_the_alpha_it_replaces() {
        let resolution = crate::style::LegacyResolution::new();
        let alpha_of = |values: &BTreeMap<String, String>, id: &str| match resolution
            .resolve(values)
            .get(id)
        {
            Some(loof_style::Value::Color(color)) => (color.a * 1000.).round() / 1000.,
            other => panic!("{id}: {other:?}"),
        };
        let mut values = doc(&[
            ("material.opacity", "0.6"),
            ("material.border.opacity", "0.3"),
            ("modules.common.chip.background.color", "{palette.plane.bg}"),
            ("bar.chips.background.opacity", "0.5"),
            ("modules.common.chip.border.color", "{palette.plane.bg}"),
            ("bar.chips.border.opacity", "{material.border.opacity}"),
            ("dock.items.border.color", "{palette.plane.bg}"),
            ("dock.items.border.opacity", "0.5"),
            ("dock.background.opacity", "0.5"),
            ("dock.items.shadow.opacity", "{material.opacity}"),
            ("dock.frame.shadow-opacity", "0.2"),
        ]);
        fold_alpha_into_colors(&mut values, false, &mut Vec::new());
        assert_eq!(
            alpha_of(&values, "modules.common.chip.background.color"),
            0.5
        );
        assert_eq!(alpha_of(&values, "modules.common.chip.border.color"), 0.3);
        assert_eq!(alpha_of(&values, "dock.items.border.color"), 0.5);
        assert_eq!(alpha_of(&values, "dock.items.shadow.color"), 0.6);
        assert_eq!(alpha_of(&values, "dock.frame.shadow.color"), 0.2);
        // The Dock tint: `0.5` of the layer moved into the alpha of the tint, `material.opacity` (0.6)
        // no longer reaches it, and the layer opacity is gone from the document.
        assert_eq!(alpha_of(&values, "dock.background.color"), 0.5);
        assert!(!values.contains_key("dock.background.opacity"));
    }

    #[test]
    fn a_layer_says_which_colour_it_assumed() {
        let mut values = doc(&[("bar.chips.background.opacity", "0.5")]);
        let journal = fold_alpha_into_colors(&mut values, true, &mut Vec::new());
        assert_eq!(journal.len(), 1, "{journal:?}");
        assert!(journal[0].contains("[layer:"), "{journal:?}");
        let mut values = doc(&[("bar.chips.background.opacity", "0.5")]);
        let journal = fold_alpha_into_colors(&mut values, false, &mut Vec::new());
        assert!(!journal[0].contains("[layer:"), "{journal:?}");
    }

    #[test]
    fn a_var_the_migration_could_not_rewrite_is_left_as_written() {
        let out = fold(&[
            ("modules.common.chip.background.color", "var(--not-a-token)"),
            ("bar.chips.background.opacity", "0.5"),
        ]);
        assert_eq!(
            out["modules.common.chip.background.color"],
            "var(--not-a-token)"
        );
        assert!(!out.contains_key("bar.chips.background.opacity"));
    }
}
