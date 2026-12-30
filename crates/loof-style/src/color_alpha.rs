//! The "token · alpha" value form of a colour: the alpha of a colour belongs to the colour.
//!
//! A Theme or registry colour that carries a transparency of its own is written, in the document and
//! in the registry, as one of two canonical forms:
//!
//! ```text
//! fixed   color-mix(in srgb, {palette.primary.500} 82%, transparent)
//! linked  color-mix(in srgb, {palette.primary.500} calc({material.border.opacity} * 100%), transparent)
//! ```
//!
//! The first argument is the *base*: a reference (`{palette.primary.500}`), another reference, or a
//! literal colour (`#000000`, `rgba(0, 0, 0, 1)`). The second argument is always `transparent`.
//!
//! The evaluator ([`crate::eval`]) already reads both forms as they are written (a registry default
//! or a Theme value has its `{id}` references rewritten into `var()` first, see
//! [`crate::derive::substitute_value_refs`]): no `var()` appears in the canonical text. This module is
//! the pure text side, shared by the Theme migration (`loof-core`) and the colour picker
//! (`loof-settings`): it reads the two forms into `(base, alpha)` and writes them back.
//!
//! No colour maths happens here, and nothing depends on GPUI: the base is kept as text, the alpha is
//! either a number in `0..=1` or the id of an opacity the colour follows.
//!
//! ```
//! use loof_style::color_alpha::{AlphaPart, format_color_alpha, parse_color_alpha};
//!
//! let text = format_color_alpha("{palette.primary.500}", &AlphaPart::Fixed(0.82));
//! assert_eq!(text, "color-mix(in srgb, {palette.primary.500} 82%, transparent)");
//! assert_eq!(
//!     parse_color_alpha(&text),
//!     Some(("{palette.primary.500}".to_owned(), AlphaPart::Fixed(0.82)))
//! );
//!
//! // An alpha linked to an opacity of the Theme.
//! let linked = AlphaPart::Linked("material.border.opacity".to_owned());
//! let text = format_color_alpha("#000000", &linked);
//! assert_eq!(
//!     text,
//!     "color-mix(in srgb, #000000 calc({material.border.opacity} * 100%), transparent)"
//! );
//! assert_eq!(parse_color_alpha(&text), Some(("#000000".to_owned(), linked)));
//!
//! // A fully opaque colour is its base alone, and a bare colour is not a "token · alpha" value.
//! assert_eq!(format_color_alpha("#112233", &AlphaPart::Fixed(1.0)), "#112233");
//! assert_eq!(parse_color_alpha("#112233"), None);
//! ```

/// The transparency of a "token · alpha" colour.
#[derive(Clone, Debug, PartialEq)]
pub enum AlphaPart {
    /// A fixed alpha, `0.0..=1.0` (`82%` is `Fixed(0.82)`).
    Fixed(f32),
    /// An alpha that follows an opacity of the Theme, named by its bare registry id
    /// (`"material.border.opacity"`, without the braces): `calc({id} * 100%)`.
    Linked(String),
}

/// Reads the canonical "token · alpha" form of a colour into its base text and its alpha.
///
/// The base is returned as written: a reference `{id}` or a literal colour. Returns `None` for any
/// value that is not a `color-mix(in srgb, <base> <alpha>, transparent)`: a bare colour has no alpha
/// part (the caller reads its own alpha channel), and a mix of two colours is not an alpha.
///
/// Read-tolerant: a `var({id})` or `var({id}, fallback)` base reads as `{id}` (the fallback is
/// dropped), `var({id})` inside the `calc()` reads as the id, a percentage may be decimal (`7.5%`),
/// and whitespace, line breaks and the case of the keywords are free. A percentage above 100 % or
/// below 0 % is clamped, like the evaluator does.
pub fn parse_color_alpha(value: &str) -> Option<(String, AlphaPart)> {
    let text = value.trim();
    let inner = strip_call(text, "color-mix")?;
    let args = split_top_level(inner, ',');
    let [space, first, second] = args.as_slice() else {
        return None;
    };
    let mut space_words = space.split_whitespace();
    if !space_words.next()?.eq_ignore_ascii_case("in")
        || !space_words.next()?.eq_ignore_ascii_case("srgb")
        || space_words.next().is_some()
    {
        return None;
    }
    if !second.trim().eq_ignore_ascii_case("transparent") {
        return None;
    }
    let words = split_top_level(first.trim(), ' ');
    let (alpha_text, base_words) = words.split_last()?;
    if base_words.is_empty() {
        return None;
    }
    let alpha = parse_alpha(alpha_text)?;
    let base = normalize_base(&base_words.join(" "))?;
    Some((base, alpha))
}

/// Writes a colour in its canonical "token · alpha" form: `base` is a reference (`{id}`) or a
/// literal colour, kept as given. `Fixed(1.0)` (or more) is the base alone, which is how a fully
/// opaque colour is written: the form is only used where there is an alpha to show.
///
/// A fixed alpha is written as a percentage with at most two decimals (`0.82` is `82%`, `0.075` is
/// `7.5%`), so that [`parse_color_alpha`] gives it back within `0.0001`.
pub fn format_color_alpha(base: &str, alpha: &AlphaPart) -> String {
    let base = base.trim();
    match alpha {
        AlphaPart::Fixed(value) if *value >= 1.0 => base.to_owned(),
        AlphaPart::Fixed(value) => format!(
            "color-mix(in srgb, {base} {}%, transparent)",
            format_percent(*value)
        ),
        AlphaPart::Linked(id) => {
            format!("color-mix(in srgb, {base} calc({{{id}}} * 100%), transparent)")
        }
    }
}

/// `0.82` as `82`, `0.075` as `7.5`, `0.0` as `0`.
fn format_percent(alpha: f32) -> String {
    let percent = (f64::from(alpha.clamp(0.0, 1.0)) * 100.0 * 100.0).round() / 100.0;
    let mut text = format!("{percent:.2}");
    while text.contains('.') && text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}

fn parse_alpha(text: &str) -> Option<AlphaPart> {
    let text = text.trim();
    if let Some(number) = text.strip_suffix('%') {
        let percent: f32 = number.trim().parse().ok()?;
        return Some(AlphaPart::Fixed((percent / 100.0).clamp(0.0, 1.0)));
    }
    let inner = strip_call(text, "calc")?;
    // `{id} * 100%`, `var({id}) * 100%`, or the factors the other way round.
    let factors: Vec<&str> = split_top_level(inner, ' ')
        .into_iter()
        .filter(|word| !word.is_empty())
        .collect();
    let [left, "*", right] = factors.as_slice() else {
        return None;
    };
    let (reference, percent) = if is_hundred_percent(right) {
        (*left, *right)
    } else {
        (*right, *left)
    };
    if !is_hundred_percent(percent) {
        return None;
    }
    reference_id(reference).map(|id| AlphaPart::Linked(id.to_owned()))
}

fn is_hundred_percent(text: &str) -> bool {
    text.strip_suffix('%')
        .and_then(|number| number.trim().parse::<f32>().ok())
        .is_some_and(|number| (number - 100.0).abs() < f32::EPSILON)
}

/// The id of `{id}` or `var({id})` / `var({id}, fallback)`.
fn reference_id(text: &str) -> Option<&str> {
    let text = text.trim();
    if let Some(id) = bare_reference(text) {
        return Some(id);
    }
    let inner = strip_call(text, "var")?;
    let first = split_top_level(inner, ',').into_iter().next()?;
    bare_reference(first.trim())
}

fn bare_reference(text: &str) -> Option<&str> {
    let id = text.strip_prefix('{')?.strip_suffix('}')?;
    (!id.is_empty() && !id.contains(['{', '}', ' ', ',', '(', ')'])).then_some(id)
}

/// The base text: a reference or a literal colour. `var({id})` reads as `{id}`.
fn normalize_base(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if let Some(id) = reference_id(text)
        && (text.starts_with("var(") || text.starts_with('{'))
    {
        return Some(format!("{{{id}}}"));
    }
    Some(text.to_owned())
}

/// The text between the parentheses of `name( … )`, when `text` is exactly that call.
fn strip_call<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let head = text.get(..name.len())?;
    if !head.eq_ignore_ascii_case(name) {
        return None;
    }
    let rest = text[name.len()..].trim_start().strip_prefix('(')?;
    let inner = rest.trim_end().strip_suffix(')')?;
    // The closing parenthesis must be the one of this call, not of a nested one.
    let mut depth = 0i32;
    for character in inner.chars() {
        match character {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth < 0 {
                    return None;
                }
            }
            _ => {}
        }
    }
    (depth == 0).then_some(inner)
}

/// Splits on `separator` outside parentheses and braces. With a space as separator, runs of
/// whitespace count as one and no empty piece is returned; with a comma, the pieces are kept as
/// they are (trimmed).
fn split_top_level(text: &str, separator: char) -> Vec<&str> {
    let mut pieces = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    for (index, character) in text.char_indices() {
        match character {
            '(' | '{' => depth += 1,
            ')' | '}' => depth -= 1,
            c if depth == 0 && (c == separator || (separator == ' ' && c.is_whitespace())) => {
                let piece = text[start..index].trim();
                if separator != ' ' || !piece.is_empty() {
                    pieces.push(piece);
                }
                start = index + character.len_utf8();
            }
            _ => {}
        }
    }
    let piece = text[start..].trim();
    if separator != ' ' || !piece.is_empty() {
        pieces.push(piece);
    }
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::{Scope, evaluate};
    use crate::value::{Kind, Rgba, Value};

    fn fixed(text: &str) -> (String, AlphaPart) {
        parse_color_alpha(text).unwrap_or_else(|| panic!("`{text}` should parse"))
    }

    #[test]
    fn both_canonical_forms_round_trip() {
        for base in [
            "{palette.primary.500}",
            "{shell.background.color}",
            "#000000",
            "#0e0f13",
            "rgba(0, 0, 0, 1)",
            "rgb(14 15 19)",
            "oklch(0.7 0.1 200)",
        ] {
            for alpha in [
                AlphaPart::Fixed(0.0),
                AlphaPart::Fixed(0.24),
                AlphaPart::Fixed(0.5),
                AlphaPart::Fixed(0.82),
                AlphaPart::Fixed(0.075),
                AlphaPart::Linked("material.border.opacity".to_owned()),
                AlphaPart::Linked("material.opacity".to_owned()),
            ] {
                let text = format_color_alpha(base, &alpha);
                let (back_base, back_alpha) = fixed(&text);
                assert_eq!(back_base, base, "{text}");
                match (&alpha, &back_alpha) {
                    (AlphaPart::Fixed(a), AlphaPart::Fixed(b)) => {
                        assert!((a - b).abs() < 0.0001, "{text}: {a} vs {b}")
                    }
                    _ => assert_eq!(alpha, back_alpha, "{text}"),
                }
            }
        }
    }

    #[test]
    fn the_canonical_texts_are_exactly_the_documented_ones() {
        assert_eq!(
            format_color_alpha("{palette.primary.500}", &AlphaPart::Fixed(0.82)),
            "color-mix(in srgb, {palette.primary.500} 82%, transparent)"
        );
        assert_eq!(
            format_color_alpha(
                "{palette.primary.500}",
                &AlphaPart::Linked("material.border.opacity".into())
            ),
            "color-mix(in srgb, {palette.primary.500} calc({material.border.opacity} * 100%), transparent)"
        );
        assert_eq!(
            format_color_alpha("#000000", &AlphaPart::Fixed(0.075)),
            "color-mix(in srgb, #000000 7.5%, transparent)"
        );
        assert_eq!(
            format_color_alpha("{palette.plane.raised}", &AlphaPart::Fixed(0.0)),
            "color-mix(in srgb, {palette.plane.raised} 0%, transparent)"
        );
    }

    #[test]
    fn an_opaque_alpha_is_the_base_alone() {
        assert_eq!(
            format_color_alpha("{palette.primary.500}", &AlphaPart::Fixed(1.0)),
            "{palette.primary.500}"
        );
        assert_eq!(format_color_alpha(" #fff ", &AlphaPart::Fixed(1.5)), "#fff");
    }

    #[test]
    fn a_bare_colour_or_another_function_is_not_a_token_and_alpha() {
        for text in [
            "#112233",
            "{palette.primary.500}",
            "rgba(0, 0, 0, 0.5)",
            "var(--primary-500)",
            "color-mix(in srgb, #000 50%, #fff 50%)",
            "color-mix(in oklab, #000 50%, transparent)",
            "color-mix(in srgb, #000, transparent)",
            "color-mix(in srgb, 50%, transparent)",
            "color-mix(in srgb, #000 calc(0.5 * 100%), transparent)",
            "color-mix(in srgb, #000 calc({a} * 50%), transparent)",
            "color-mix(in srgb, #000 50%, transparent",
            "color-mix(in srgb, #000 50%, transparent) extra",
            "",
        ] {
            assert_eq!(parse_color_alpha(text), None, "`{text}`");
        }
    }

    #[test]
    fn the_reader_tolerates_var_whitespace_decimals_and_case() {
        assert_eq!(
            fixed("color-mix(in srgb, var({palette.primary.500}) 40%, transparent)"),
            ("{palette.primary.500}".to_owned(), AlphaPart::Fixed(0.4))
        );
        assert_eq!(
            fixed("color-mix(in srgb, var({palette.primary.500}, #b853ca) 40%, transparent)"),
            ("{palette.primary.500}".to_owned(), AlphaPart::Fixed(0.4))
        );
        assert_eq!(
            fixed(
                "COLOR-MIX( in  SRGB ,\n   {a.b}   calc( var({material.opacity}) * 100% ) ,\n transparent )"
            ),
            (
                "{a.b}".to_owned(),
                AlphaPart::Linked("material.opacity".to_owned())
            )
        );
        assert_eq!(
            fixed("color-mix(in srgb, {a.b} calc(100% * {material.opacity}), transparent)").1,
            AlphaPart::Linked("material.opacity".to_owned())
        );
        assert_eq!(
            fixed("color-mix(in srgb, #000 7.5%, transparent)").1,
            AlphaPart::Fixed(0.075)
        );
        assert_eq!(
            fixed("color-mix(in srgb, #000 130%, transparent)").1,
            AlphaPart::Fixed(1.0)
        );
        // A comma inside the literal base does not split the arguments.
        assert_eq!(
            fixed("color-mix(in srgb, rgba(10, 20, 30, 0.5) 50%, transparent)"),
            ("rgba(10, 20, 30, 0.5)".to_owned(), AlphaPart::Fixed(0.5))
        );
    }

    #[test]
    fn a_fixed_percentage_keeps_two_decimals_at_most() {
        for (alpha, expected) in [
            (0.98, "98"),
            (0.3, "30"),
            (0.47, "47"),
            (0.001, "0.1"),
            (0.0049, "0.49"),
            (0.123456, "12.35"),
            (0.0, "0"),
        ] {
            assert_eq!(format_percent(alpha), expected, "{alpha}");
        }
    }

    /// The evaluator reads the canonical forms as they are written once the `{id}` references are
    /// rewritten into `var()`, including with a literal base and in a Theme value.
    #[test]
    fn the_evaluator_reads_the_canonical_forms() {
        let lookup = |name: &str| -> Option<String> {
            match name {
                "--primary-500" => Some("#b853ca".into()),
                "--material-border-opacity" => Some("0.18".into()),
                _ => None,
            }
        };
        let scope = Scope { lookup: &lookup };
        let read = |text: &str| -> Rgba {
            let raw = crate::derive::substitute_value_refs(text);
            match evaluate(&raw, Kind::Color, &scope).unwrap_or_else(|e| panic!("{text}: {e:?}")) {
                Value::Color(color) => color,
                other => panic!("{other:?}"),
            }
        };
        let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
        let fixed = read(&format_color_alpha(
            "{palette.primary.500}",
            &AlphaPart::Fixed(0.82),
        ));
        assert!(near(fixed.a, 0.82), "{fixed:?}");
        assert!(near(fixed.r, 0xb8 as f32 / 255.), "{fixed:?}");
        let linked = read(&format_color_alpha(
            "{palette.primary.500}",
            &AlphaPart::Linked("material.border.opacity".into()),
        ));
        assert!(near(linked.a, 0.18), "{linked:?}");
        let literal = read(&format_color_alpha("#000000", &AlphaPart::Fixed(0.24)));
        assert!(near(literal.a, 0.24) && near(literal.r, 0.), "{literal:?}");
        let literal_linked = read(&format_color_alpha(
            "rgba(0, 0, 0, 1)",
            &AlphaPart::Linked("material.border.opacity".into()),
        ));
        assert!(near(literal_linked.a, 0.18), "{literal_linked:?}");
        // The alpha of a base that already has one is multiplied, not replaced.
        let nested = read(&format_color_alpha(
            "rgba(0, 0, 0, 0.5)",
            &AlphaPart::Fixed(0.5),
        ));
        assert!(near(nested.a, 0.25), "{nested:?}");
        let zero = read(&format_color_alpha(
            "{palette.primary.500}",
            &AlphaPart::Fixed(0.),
        ));
        assert!(near(zero.a, 0.), "{zero:?}");
    }
}
