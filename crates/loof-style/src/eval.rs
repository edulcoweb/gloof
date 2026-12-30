//! Evaluation of the tokens' value expressions: numbers and units, `var()` with fallback,
//! `calc()`/`min()`/`max()`/`clamp()`, colors (`#hex`, `rgb()`, `oklch()`, `color-mix()` in
//! sRGB), easings. No selector, no cascade: a token is an expression.

use crate::value::{Border, Easing, Kind, Rgba, Shadow, Value};

/// Absent reference, cycle, unsupported syntax or type.
#[derive(Clone, Debug, PartialEq)]
pub struct EvalError(pub String);

fn fail<T>(message: impl Into<String>) -> Result<T, EvalError> {
    Err(EvalError(message.into()))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Unit {
    None,
    Px,
    Percent,
    Ms,
    Deg,
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Num(f32, Unit),
    Hash(String),
    Ident(String),
    Func(String),
    Open,
    Close,
    Comma,
    Slash,
    Op(char),
    Space,
}

fn tokenize(input: &str) -> Result<Vec<Token>, EvalError> {
    let chars: Vec<char> = input.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    let ident_char = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if c.is_whitespace() {
            while i < chars.len() && chars[i].is_whitespace() {
                i += 1;
            }
            tokens.push(Token::Space);
            continue;
        }
        let starts_number = c.is_ascii_digit()
            || (c == '.' && next.is_some_and(|n| n.is_ascii_digit()))
            || ((c == '-' || c == '+')
                && next.is_some_and(|n| n.is_ascii_digit() || n == '.')
                && !matches!(
                    tokens.last(),
                    Some(Token::Num(..) | Token::Close | Token::Ident(_))
                ));
        if starts_number {
            let start = i;
            i += 1;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            if i < chars.len()
                && (chars[i] == 'e' || chars[i] == 'E')
                && chars
                    .get(i + 1)
                    .is_some_and(|n| n.is_ascii_digit() || *n == '-')
            {
                i += 2;
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
            }
            let text: String = chars[start..i].iter().collect();
            let mut value: f32 = text
                .parse()
                .map_err(|_| EvalError(format!("unreadable number \"{text}\"")))?;
            let unit_start = i;
            if i < chars.len() && chars[i] == '%' {
                i += 1;
            } else {
                while i < chars.len() && chars[i].is_ascii_alphabetic() {
                    i += 1;
                }
            }
            let unit_text: String = chars[unit_start..i].iter().collect();
            let unit = match unit_text.to_ascii_lowercase().as_str() {
                "" => Unit::None,
                "px" => Unit::Px,
                "%" => Unit::Percent,
                "ms" => Unit::Ms,
                "s" => {
                    value *= 1000.;
                    Unit::Ms
                }
                "deg" => Unit::Deg,
                "turn" => {
                    value *= 360.;
                    Unit::Deg
                }
                other => return fail(format!("unsupported unit \"{other}\"")),
            };
            tokens.push(Token::Num(value, unit));
            continue;
        }
        match c {
            '(' => tokens.push(Token::Open),
            ')' => tokens.push(Token::Close),
            ',' => tokens.push(Token::Comma),
            '/' => tokens.push(Token::Slash),
            '+' | '-' | '*'
                if !(c == '-' && next.is_some_and(|n| n == '-' || n.is_ascii_alphabetic())) =>
            {
                tokens.push(Token::Op(c))
            }
            '#' => {
                let start = i + 1;
                i += 1;
                while i < chars.len() && chars[i].is_ascii_hexdigit() {
                    i += 1;
                }
                tokens.push(Token::Hash(chars[start..i].iter().collect()));
                continue;
            }
            c if ident_char(c) => {
                let start = i;
                while i < chars.len() && ident_char(chars[i]) {
                    i += 1;
                }
                let name: String = chars[start..i].iter().collect();
                if chars.get(i) == Some(&'(') {
                    i += 1;
                    tokens.push(Token::Func(name.to_ascii_lowercase()));
                } else {
                    tokens.push(Token::Ident(name));
                }
                continue;
            }
            other => return fail(format!("unexpected character \"{other}\"")),
        }
        i += 1;
    }
    Ok(tokens)
}

/// Component of a value: a function's arguments are separated by commas, each being a sequence of
/// components.
#[derive(Clone, Debug, PartialEq)]
enum Node {
    Num(f32, Unit),
    Hash(String),
    Ident(String),
    Func(String, Vec<Vec<Node>>),
    Op(char),
    Slash,
}

fn parse(
    tokens: &[Token],
    position: &mut usize,
    nested: bool,
) -> Result<Vec<Vec<Node>>, EvalError> {
    let mut args = vec![Vec::new()];
    while *position < tokens.len() {
        let token = tokens[*position].clone();
        *position += 1;
        let current = args.last_mut().expect("at least one argument");
        match token {
            Token::Space => {}
            Token::Comma => args.push(Vec::new()),
            Token::Close if nested => return Ok(args),
            Token::Close => return fail("unmatched closing parenthesis"),
            Token::Open => {
                // Grouping parentheses in `calc()`.
                let inner = parse(tokens, position, true)?;
                current.push(Node::Func("calc".into(), inner));
            }
            Token::Func(name) => {
                let inner = parse(tokens, position, true)?;
                current.push(Node::Func(name, inner));
            }
            Token::Num(value, unit) => current.push(Node::Num(value, unit)),
            Token::Hash(hex) => current.push(Node::Hash(hex)),
            Token::Ident(name) => current.push(Node::Ident(name)),
            Token::Op(op) => current.push(Node::Op(op)),
            Token::Slash => current.push(Node::Slash),
        }
    }
    if nested {
        fail("unclosed parenthesis")
    } else {
        Ok(args)
    }
}

/// Intermediate value.
#[derive(Clone, Debug, PartialEq)]
enum Eval {
    Num(f32, Unit),
    Color(Rgba),
    Easing(Easing),
    Ident(String),
    Slash,
    Op(char),
    /// Space-separated sequence (border, shadow…).
    Seq(Vec<Eval>),
    /// Comma-separated list (several shadows).
    List(Vec<Eval>),
}

/// Evaluation context: winning raw value of a custom property.
pub struct Scope<'a> {
    pub lookup: &'a dyn Fn(&str) -> Option<String>,
}

struct Evaluator<'a> {
    scope: &'a Scope<'a>,
    stack: Vec<String>,
}

const MAX_DEPTH: usize = 48;

impl Evaluator<'_> {
    fn raw(&mut self, text: &str) -> Result<Eval, EvalError> {
        let tokens = tokenize(text)?;
        let mut position = 0;
        let args = parse(&tokens, &mut position, false)?;
        let mut items = Vec::new();
        for arg in &args {
            items.push(self.sequence(arg)?);
        }
        Ok(if items.len() == 1 {
            items.pop().expect("one item")
        } else {
            Eval::List(items)
        })
    }

    fn sequence(&mut self, nodes: &[Node]) -> Result<Eval, EvalError> {
        let mut items = Vec::new();
        for node in nodes {
            match self.node(node)? {
                // A variable that carries a sequence is inserted into it flat.
                Eval::Seq(inner) => items.extend(inner),
                other => items.push(other),
            }
        }
        if items.iter().any(|item| matches!(item, Eval::Op(_))) {
            return fail("operator outside calc()");
        }
        Ok(match items.len() {
            0 => return fail("empty value"),
            1 => items.pop().expect("one item"),
            _ => Eval::Seq(items),
        })
    }

    fn node(&mut self, node: &Node) -> Result<Eval, EvalError> {
        match node {
            Node::Num(value, unit) => Ok(Eval::Num(*value, *unit)),
            Node::Hash(hex) => hex_color(hex).map(Eval::Color),
            Node::Ident(name) => Ok(named(name)),
            Node::Op(op) => Ok(Eval::Op(*op)),
            Node::Slash => Ok(Eval::Slash),
            Node::Func(name, args) => self.function(name, args),
        }
    }

    fn var(&mut self, args: &[Vec<Node>]) -> Result<Eval, EvalError> {
        let Some([Node::Ident(name)]) = args.first().map(Vec::as_slice) else {
            return fail("var() expects a property name");
        };
        if !name.starts_with("--") {
            return fail(format!("var({name}): invalid name"));
        }
        let fallback = args.get(1..).filter(|rest| !rest.is_empty());
        if self.stack.contains(name) {
            return fail(format!("reference cycle via {name}"));
        }
        if self.stack.len() >= MAX_DEPTH {
            return fail("references nested too deeply");
        }
        match (self.scope.lookup)(name) {
            Some(raw) => {
                self.stack.push(name.clone());
                let result = self.raw(&raw);
                self.stack.pop();
                match (result, fallback) {
                    (Ok(value), _) => Ok(value),
                    // Invalid value at computation: CSS applies the fallback if there is one.
                    (Err(_), Some(fallback)) => self.fallback(fallback),
                    (Err(error), None) => fail(format!("{name}: {}", error.0)),
                }
            }
            None => match fallback {
                Some(fallback) => self.fallback(fallback),
                None => fail(format!("missing reference {name}")),
            },
        }
    }

    fn fallback(&mut self, args: &[Vec<Node>]) -> Result<Eval, EvalError> {
        // The fallback may contain commas: they are part of its value.
        let mut items = Vec::new();
        for arg in args {
            items.push(self.sequence(arg)?);
        }
        Ok(if items.len() == 1 {
            items.pop().expect("one item")
        } else {
            Eval::List(items)
        })
    }

    fn function(&mut self, name: &str, args: &[Vec<Node>]) -> Result<Eval, EvalError> {
        match name {
            "var" => self.var(args),
            "calc" => {
                let [arg] = args else {
                    return fail("calc() expects an expression");
                };
                self.calc(arg)
            }
            "min" | "max" => {
                let mut values = Vec::new();
                for arg in args {
                    values.push(self.calc(arg)?);
                }
                let mut best: Option<(f32, Unit)> = None;
                for value in values {
                    let (v, u) = number(&value)?;
                    best = Some(match best {
                        None => (v, u),
                        Some((b, bu)) => {
                            let unit = common_unit(bu, u, b, v)?;
                            let pick = if name == "min" { b.min(v) } else { b.max(v) };
                            (pick, unit)
                        }
                    });
                }
                let (v, u) = best.ok_or(EvalError("empty min()/max()".into()))?;
                Ok(Eval::Num(v, u))
            }
            "clamp" => {
                let [low, value, high] = args else {
                    return fail("clamp() expects three arguments");
                };
                let (l, lu) = number(&self.calc(low)?)?;
                let (v, vu) = number(&self.calc(value)?)?;
                let (h, hu) = number(&self.calc(high)?)?;
                let unit = common_unit(common_unit(lu, vu, l, v)?, hu, v, h)?;
                Ok(Eval::Num(v.max(l).min(h), unit))
            }
            "rgb" | "rgba" => self.rgb(args).map(Eval::Color),
            "oklch" => self.oklch(args).map(Eval::Color),
            "color-mix" => self.color_mix(args).map(Eval::Color),
            "cubic-bezier" => {
                let mut values = Vec::new();
                for arg in args {
                    values.push(number(&self.calc(arg)?)?.0);
                }
                let [x1, y1, x2, y2] = values[..] else {
                    return fail("cubic-bezier() expects four numbers");
                };
                Ok(Eval::Easing(Easing(x1, y1, x2, y2)))
            }
            other => fail(format!("unsupported function \"{other}()\"")),
        }
    }

    /// `calc()` expression: `+ -` then `* /`, parentheses and `var()` as operands.
    fn calc(&mut self, nodes: &[Node]) -> Result<Eval, EvalError> {
        let mut items = Vec::new();
        for node in nodes {
            let value = match node {
                Node::Op(op) => Eval::Op(*op),
                Node::Slash => Eval::Op('/'),
                other => self.node(other)?,
            };
            match value {
                Eval::Seq(inner) => items.extend(inner),
                other => items.push(other),
            }
        }
        if items.len() == 1 && !matches!(items[0], Eval::Num(..)) {
            // `calc(var(--color))` or a non-numeric value: returned as is.
            return Ok(items.pop().expect("one item"));
        }
        // Multiplicative terms, then sum.
        let mut sum: Option<(f32, Unit)> = None;
        let mut sign = 1.;
        let mut i = 0;
        while i < items.len() {
            let (mut value, mut unit) = number(&items[i])?;
            i += 1;
            while let Some(Eval::Op(op @ ('*' | '/'))) = items.get(i) {
                let (rhs, rhs_unit) = number(
                    items
                        .get(i + 1)
                        .ok_or(EvalError("missing operand".into()))?,
                )?;
                if *op == '*' {
                    unit = match (unit, rhs_unit) {
                        (Unit::None, other) | (other, Unit::None) => other,
                        _ => return fail("product of two quantities with units"),
                    };
                    value *= rhs;
                } else {
                    if rhs_unit != Unit::None {
                        return fail("division by a quantity with a unit");
                    }
                    if rhs == 0. {
                        return fail("division by zero");
                    }
                    value /= rhs;
                }
                i += 2;
            }
            let term = (sign * value, unit);
            sum = Some(match sum {
                None => term,
                Some((acc, acc_unit)) => {
                    let unit = common_unit(acc_unit, term.1, acc, term.0)?;
                    (acc + term.0, unit)
                }
            });
            match items.get(i) {
                None => break,
                Some(Eval::Op('+')) => sign = 1.,
                Some(Eval::Op('-')) => sign = -1.,
                Some(other) => return fail(format!("expected an operator, found {other:?}")),
            }
            i += 1;
        }
        let (value, unit) = sum.ok_or(EvalError("empty calc()".into()))?;
        Ok(Eval::Num(value, unit))
    }

    fn channels(&mut self, args: &[Vec<Node>]) -> Result<(Vec<Eval>, Option<Eval>), EvalError> {
        // Comma syntax `f(a, b, c[, alpha])` or space syntax `f(a b c [/ alpha])`.
        let mut flat = Vec::new();
        for arg in args {
            match self.sequence(arg)? {
                Eval::Seq(items) => flat.extend(items),
                other => flat.push(other),
            }
        }
        if let Some(slash) = flat.iter().position(|item| *item == Eval::Slash) {
            let alpha = flat.get(slash + 1).cloned();
            flat.truncate(slash);
            return Ok((flat, alpha));
        }
        if flat.len() == 4 {
            let alpha = flat.pop();
            return Ok((flat, alpha));
        }
        Ok((flat, None))
    }

    fn rgb(&mut self, args: &[Vec<Node>]) -> Result<Rgba, EvalError> {
        let (channels, alpha) = self.channels(args)?;
        let [r, g, b] = channels.as_slice() else {
            return fail("rgb() expects three components");
        };
        let channel = |value: &Eval| -> Result<f32, EvalError> {
            match number(value)? {
                (v, Unit::Percent) => Ok(v / 100.),
                (v, Unit::None) => Ok(v / 255.),
                _ => fail("invalid rgb() component"),
            }
        };
        Ok(Rgba::new(
            channel(r)?,
            channel(g)?,
            channel(b)?,
            alpha_of(alpha.as_ref())?,
        ))
    }

    fn oklch(&mut self, args: &[Vec<Node>]) -> Result<Rgba, EvalError> {
        let (channels, alpha) = self.channels(args)?;
        let [l, c, h] = channels.as_slice() else {
            return fail("oklch() expects three components");
        };
        let lightness = match number(l)? {
            (v, Unit::Percent) => v / 100.,
            (v, Unit::None) => v,
            _ => return fail("invalid oklch() lightness"),
        };
        let chroma = match number(c)? {
            (v, Unit::Percent) => v / 100. * 0.4,
            (v, Unit::None) => v,
            _ => return fail("invalid oklch() chroma"),
        };
        let hue = match number(h)? {
            (v, Unit::Deg | Unit::None) => v,
            _ => return fail("invalid oklch() hue"),
        };
        let (r, g, b) = oklch_to_srgb(lightness, chroma, hue);
        Ok(Rgba::new(r, g, b, alpha_of(alpha.as_ref())?))
    }

    /// `color-mix(in srgb, A [p%], B [q%])`: mix in premultiplied alpha; a sum of percentages below
    /// 100% reduces the opacity.
    fn color_mix(&mut self, args: &[Vec<Node>]) -> Result<Rgba, EvalError> {
        let [space, first, second] = args else {
            return fail("color-mix() expects a color space and two colors");
        };
        match space.as_slice() {
            [Node::Ident(kw), Node::Ident(name)]
                if kw.eq_ignore_ascii_case("in") && name.eq_ignore_ascii_case("srgb") => {}
            _ => return fail("color-mix(): only the srgb color space is supported"),
        }
        let mut side = |nodes: &[Node]| -> Result<(Rgba, Option<f32>), EvalError> {
            let mut color = None;
            let mut percent = None;
            for node in nodes {
                let value = match node {
                    Node::Func(name, inner) if name == "calc" => self.calc(&inner.concat())?,
                    other => self.node(other)?,
                };
                match value {
                    Eval::Color(c) => color = Some(c),
                    Eval::Num(v, Unit::Percent) => percent = Some(v / 100.),
                    other => return fail(format!("color-mix(): unexpected component {other:?}")),
                }
            }
            Ok((
                color.ok_or(EvalError("color-mix(): missing color".into()))?,
                percent,
            ))
        };
        let (a, pa) = side(first)?;
        let (b, pb) = side(second)?;
        let (pa, pb) = match (pa, pb) {
            (None, None) => (0.5, 0.5),
            (Some(p), None) => (p, 1. - p),
            (None, Some(q)) => (1. - q, q),
            (Some(p), Some(q)) => (p, q),
        };
        let total = pa + pb;
        if total <= 0. {
            return fail("color-mix(): percentages are zero");
        }
        let (wa, wb) = (pa / total, pb / total);
        let alpha = a.a * wa + b.a * wb;
        let channel = |x: f32, y: f32| {
            if alpha <= 0. {
                0.
            } else {
                (x * a.a * wa + y * b.a * wb) / alpha
            }
        };
        Ok(Rgba::new(
            channel(a.r, b.r),
            channel(a.g, b.g),
            channel(a.b, b.b),
            alpha * total.min(1.),
        ))
    }
}

fn common_unit(a: Unit, b: Unit, va: f32, vb: f32) -> Result<Unit, EvalError> {
    Ok(match (a, b) {
        (x, y) if x == y => x,
        // `0` without a unit combines with any quantity.
        (Unit::None, other) if va == 0. => other,
        (other, Unit::None) if vb == 0. => other,
        _ => return fail("incompatible units"),
    })
}

fn number(value: &Eval) -> Result<(f32, Unit), EvalError> {
    match value {
        Eval::Num(v, u) => Ok((*v, *u)),
        other => fail(format!("expected a number, found {other:?}")),
    }
}

fn alpha_of(value: Option<&Eval>) -> Result<f32, EvalError> {
    match value {
        None => Ok(1.),
        Some(value) => match number(value)? {
            (v, Unit::Percent) => Ok((v / 100.).clamp(0., 1.)),
            (v, Unit::None) => Ok(v.clamp(0., 1.)),
            _ => fail("invalid alpha"),
        },
    }
}

fn named(name: &str) -> Eval {
    match name.to_ascii_lowercase().as_str() {
        "transparent" => Eval::Color(Rgba::TRANSPARENT),
        "black" => Eval::Color(Rgba::new(0., 0., 0., 1.)),
        "white" => Eval::Color(Rgba::new(1., 1., 1., 1.)),
        "linear" => Eval::Easing(Easing::LINEAR),
        "ease" => Eval::Easing(Easing::EASE),
        "ease-in" => Eval::Easing(Easing::EASE_IN),
        "ease-out" => Eval::Easing(Easing::EASE_OUT),
        "ease-in-out" => Eval::Easing(Easing::EASE_IN_OUT),
        _ => Eval::Ident(name.to_owned()),
    }
}

fn hex_color(hex: &str) -> Result<Rgba, EvalError> {
    let digit = |i: usize| u8::from_str_radix(&hex[i..i + 1], 16).map(|v| v as f32 / 15.);
    let pair = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).map(|v| v as f32 / 255.);
    let parsed = match hex.len() {
        3 => (digit(0), digit(1), digit(2), Ok(1.)),
        4 => (digit(0), digit(1), digit(2), digit(3)),
        6 => (pair(0), pair(2), pair(4), Ok(1.)),
        8 => (pair(0), pair(2), pair(4), pair(6)),
        _ => return fail(format!("invalid hexadecimal color #{hex}")),
    };
    match parsed {
        (Ok(r), Ok(g), Ok(b), Ok(a)) => Ok(Rgba::new(r, g, b, a)),
        _ => fail(format!("invalid hexadecimal color #{hex}")),
    }
}

/// OKLCH → sRGB (Björn Ottosson's matrices), components clamped to [0, 1].
fn oklch_to_srgb(l: f32, c: f32, h: f32) -> (f32, f32, f32) {
    let (sin, cos) = h.to_radians().sin_cos();
    let (a, b) = (c * cos, c * sin);
    let l_ = l + 0.396_337_78 * a + 0.215_803_76 * b;
    let m_ = l - 0.105_561_346 * a - 0.063_854_17 * b;
    let s_ = l - 0.089_484_18 * a - 1.291_485_5 * b;
    let (l3, m3, s3) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);
    let r = 4.076_741_7 * l3 - 3.307_711_6 * m3 + 0.230_969_94 * s3;
    let g = -1.268_438 * l3 + 2.609_757_4 * m3 - 0.341_319_38 * s3;
    let b = -0.004_196_086_3 * l3 - 0.703_418_6 * m3 + 1.707_614_7 * s3;
    let encode = |x: f32| {
        let x = x.clamp(0., 1.);
        if x <= 0.003_130_8 {
            12.92 * x
        } else {
            1.055 * x.powf(1. / 2.4) - 0.055
        }
    };
    (encode(r), encode(g), encode(b))
}

fn length_of(value: &Eval) -> Result<f32, EvalError> {
    match number(value)? {
        (v, Unit::Px) => Ok(v),
        (0., Unit::None) => Ok(0.),
        (_, unit) => fail(format!("expected a length in px, found unit {unit:?}")),
    }
}

fn color_of(value: &Eval) -> Result<Rgba, EvalError> {
    match value {
        Eval::Color(color) => Ok(*color),
        other => fail(format!("expected a color, found {other:?}")),
    }
}

/// Evaluates `raw` as the declared type `kind`.
pub fn evaluate(raw: &str, kind: Kind, scope: &Scope<'_>) -> Result<Value, EvalError> {
    let mut evaluator = Evaluator {
        scope,
        stack: Vec::new(),
    };
    let value = evaluator.raw(raw)?;
    typed(&value, kind)
}

/// The property a text is a bare `var(--name)` of, if it is nothing else.
fn bare_var(text: &str) -> Option<&str> {
    let name = text.trim().strip_prefix("var(")?.strip_suffix(')')?.trim();
    (name.starts_with("--") && !name.contains(|c: char| c.is_whitespace() || "(),".contains(c)))
        .then_some(name)
}

/// Evaluates the token `name` itself (detection of the cycles that go through it).
pub fn evaluate_token(name: &str, kind: Kind, scope: &Scope<'_>) -> Result<Value, EvalError> {
    let Some(raw) = (scope.lookup)(name) else {
        return fail(format!("token without a value {name}"));
    };
    // A free icon is text (`lucide:wifi`), not a CSS expression: it is read as it is written, except
    // for a bare reference to another icon (`var(--vol-icon)`, the default of a variation of an
    // object), which is followed to the text it names.
    if kind == Kind::IconKey {
        let mut text = raw;
        let mut seen = vec![name.to_owned()];
        while let Some(target) = bare_var(&text) {
            if seen.iter().any(|name| name == target) || seen.len() >= MAX_DEPTH {
                return fail(format!("reference cycle via {target}"));
            }
            let Some(next) = (scope.lookup)(target) else {
                return fail(format!("missing reference {target}"));
            };
            seen.push(target.to_owned());
            text = next;
        }
        return crate::icons::parse_icon_key(&text)
            .map(Value::IconKey)
            .or_else(fail);
    }
    let mut evaluator = Evaluator {
        scope,
        stack: vec![name.to_owned()],
    };
    let value = evaluator.raw(&raw)?;
    typed(&value, kind)
}

fn typed(value: &Eval, kind: Kind) -> Result<Value, EvalError> {
    Ok(match kind {
        Kind::Color => Value::Color(color_of(value)?),
        // `auto` is the one word that is no colour: it stays `None` through the references that
        // lead to it (`{modules.common.icon-color}`), and anything else must be a colour.
        Kind::AutoColor => Value::AutoColor(match value {
            Eval::Ident(word) if word.eq_ignore_ascii_case("auto") => None,
            other => Some(color_of(other)?),
        }),
        Kind::Material => Value::Material(match value {
            Eval::Ident(name) => match name.as_str() {
                "off" => crate::value::Material::Off,
                "wallpaper" => crate::value::Material::Wallpaper,
                "blur" => crate::value::Material::Blur,
                "custom-glass" => crate::value::Material::CustomGlass,
                "acrylic" => crate::value::Material::Acrylic,
                "thin" => crate::value::Material::Thin,
                "mica" => crate::value::Material::Mica,
                "mica-alt" => crate::value::Material::MicaAlt,
                _ => return fail(format!("unknown material {name}")),
            },
            other => return fail(format!("expected a material, found {other:?}")),
        }),
        // A set of patterns: one name, or several separated by commas.
        Kind::GlassMotionPattern => {
            let names: Vec<&Eval> = match value {
                Eval::List(items) => items.iter().collect(),
                single => vec![single],
            };
            let mut set = crate::GlassMotionPatterns::empty();
            for name in names {
                set = match name {
                    Eval::Ident(name) => match crate::GlassMotionPattern::from_name(name) {
                        Some(pattern) => set.with(pattern),
                        None => return fail(format!("unknown glass motion {name}")),
                    },
                    other => return fail(format!("expected a glass motion, found {other:?}")),
                };
            }
            Value::GlassMotionPattern(set)
        }
        Kind::GlassMotionTarget => Value::GlassMotionTarget(match value {
            Eval::Ident(name) => match name.as_str() {
                "background" => crate::GlassMotionTarget::Background,
                "neon" => crate::GlassMotionTarget::Neon,
                "both" => crate::GlassMotionTarget::Both,
                _ => return fail(format!("unknown motion target {name}")),
            },
            other => return fail(format!("expected a motion target, found {other:?}")),
        }),
        Kind::PopupMotion => Value::PopupMotion(match value {
            Eval::Ident(name) => match name.as_str() {
                "none" => crate::PopupMotion::None,
                "fade" => crate::PopupMotion::Fade,
                "zoom" => crate::PopupMotion::Zoom,
                "reverse" => crate::PopupMotion::Reverse,
                _ => return fail(format!("unknown popup animation {name}")),
            },
            other => return fail(format!("expected a popup animation, found {other:?}")),
        }),
        Kind::PopupEasing => Value::PopupEasing(match value {
            Eval::Ident(name) => match name.as_str() {
                "emphasized" => crate::PopupEasing::Emphasized,
                "accelerate" => crate::PopupEasing::Accelerate,
                "late-surge" => crate::PopupEasing::LateSurge,
                "snap" => crate::PopupEasing::Snap,
                "custom" => crate::PopupEasing::Custom,
                _ => return fail(format!("unknown popup easing {name}")),
            },
            // The CSS names are read as the curves they stand for (`named`).
            Eval::Easing(curve) => match *curve {
                Easing::LINEAR => crate::PopupEasing::Linear,
                Easing::EASE => crate::PopupEasing::Ease,
                Easing::EASE_IN => crate::PopupEasing::EaseIn,
                Easing::EASE_OUT => crate::PopupEasing::EaseOut,
                other => return fail(format!("unknown popup easing {other:?}")),
            },
            other => return fail(format!("expected a popup easing, found {other:?}")),
        }),
        Kind::PopupOrigin => Value::PopupOrigin(match value {
            Eval::Ident(name) => match name.as_str() {
                // The two origins of version 2 that version 3 no longer has are the trigger.
                "auto" | "nearest-edge" => crate::PopupOrigin::Trigger,
                word => match crate::PopupOrigin::from_word(word) {
                    Some(origin) => origin,
                    None => return fail(format!("unknown popup origin {name}")),
                },
            },
            other => return fail(format!("expected a popup origin, found {other:?}")),
        }),
        Kind::DockExtent => Value::DockExtent(match value {
            Eval::Ident(name) => match name.as_str() {
                "content" => crate::DockExtent::Content,
                "fill" => crate::DockExtent::Fill,
                _ => return fail(format!("unknown Dock extent {name}")),
            },
            other => return fail(format!("expected a Dock extent, found {other:?}")),
        }),
        Kind::DockLiquid => Value::DockLiquid(match value {
            Eval::Ident(name) => match name.as_str() {
                "water" => crate::DockLiquid::Water,
                "honey" => crate::DockLiquid::Honey,
                "mercury" => crate::DockLiquid::Mercury,
                _ => return fail(format!("unknown Dock liquid {name}")),
            },
            other => return fail(format!("expected a Dock liquid, found {other:?}")),
        }),
        Kind::UnpinAnimation => Value::UnpinAnimation(match value {
            Eval::Ident(name) => match name.as_str() {
                "fade" => crate::UnpinAnimation::Fade,
                "poof" => crate::UnpinAnimation::Poof,
                "burn" => crate::UnpinAnimation::Burn,
                "zap" => crate::UnpinAnimation::Zap,
                "pop" => crate::UnpinAnimation::Pop,
                "swirl" => crate::UnpinAnimation::Swirl,
                "shatter" => crate::UnpinAnimation::Shatter,
                "none" => crate::UnpinAnimation::None,
                _ => return fail(format!("unknown unpin animation {name}")),
            },
            other => return fail(format!("unpin animation expected, found {other:?}")),
        }),
        Kind::UngroupAnimation => Value::UngroupAnimation(match value {
            Eval::Ident(name) => match name.as_str() {
                "dislock" => crate::UngroupAnimation::Dislock,
                "burst" => crate::UngroupAnimation::Burst,
                "fade" => crate::UngroupAnimation::Fade,
                "zap" => crate::UngroupAnimation::Zap,
                "none" => crate::UngroupAnimation::None,
                _ => return fail(format!("unknown ungroup animation {name}")),
            },
            other => return fail(format!("ungroup animation expected, found {other:?}")),
        }),
        Kind::LaunchAnimation => Value::LaunchAnimation(match value {
            Eval::Ident(name) => match name.as_str() {
                "bounce" => crate::LaunchAnimation::Bounce,
                "pulse" => crate::LaunchAnimation::Pulse,
                "rise" => crate::LaunchAnimation::Rise,
                "orbit" => crate::LaunchAnimation::Orbit,
                "ripple" => crate::LaunchAnimation::Ripple,
                "none" => crate::LaunchAnimation::None,
                _ => return fail(format!("unknown launch animation {name}")),
            },
            other => return fail(format!("launch animation expected, found {other:?}")),
        }),
        Kind::FocusAnimation => Value::FocusAnimation(match value {
            Eval::Ident(name) => match name.as_str() {
                "press" => crate::FocusAnimation::Press,
                "pulse" => crate::FocusAnimation::Pulse,
                "light-up" => crate::FocusAnimation::LightUp,
                "lift" => crate::FocusAnimation::Lift,
                "ripple" => crate::FocusAnimation::Ripple,
                "none" => crate::FocusAnimation::None,
                _ => return fail(format!("unknown focus animation {name}")),
            },
            other => return fail(format!("focus animation expected, found {other:?}")),
        }),
        Kind::CloseAnimation => Value::CloseAnimation(match value {
            Eval::Ident(name) => match name.as_str() {
                "deflate" => crate::CloseAnimation::Deflate,
                "fade" => crate::CloseAnimation::Fade,
                "shrink-to-dot" => crate::CloseAnimation::ShrinkToDot,
                "sink" => crate::CloseAnimation::Sink,
                "dissolve" => crate::CloseAnimation::Dissolve,
                "none" => crate::CloseAnimation::None,
                _ => return fail(format!("unknown close animation {name}")),
            },
            other => return fail(format!("close animation expected, found {other:?}")),
        }),
        Kind::AttentionAnimation => Value::AttentionAnimation(match value {
            Eval::Ident(name) => match name.as_str() {
                "glow" => crate::AttentionAnimation::Glow,
                "pulse" => crate::AttentionAnimation::Pulse,
                "bounce" => crate::AttentionAnimation::Bounce,
                "ring" => crate::AttentionAnimation::Ring,
                "wiggle" => crate::AttentionAnimation::Wiggle,
                "breathe" => crate::AttentionAnimation::Breathe,
                "dot" => crate::AttentionAnimation::Dot,
                "none" => crate::AttentionAnimation::None,
                _ => return fail(format!("unknown attention animation {name}")),
            },
            other => return fail(format!("attention animation expected, found {other:?}")),
        }),
        Kind::FollowAnimation => Value::FollowAnimation(match value {
            Eval::Ident(name) => match name.as_str() {
                "slide" => crate::FollowAnimation::Slide,
                "none" => crate::FollowAnimation::None,
                _ => return fail(format!("unknown follow animation {name}")),
            },
            other => return fail(format!("follow animation expected, found {other:?}")),
        }),
        Kind::MagnificationAnimation => Value::MagnificationAnimation(match value {
            Eval::Ident(name) => match name.as_str() {
                "wave" => crate::MagnificationAnimation::Wave,
                "none" => crate::MagnificationAnimation::None,
                _ => return fail(format!("unknown magnification animation {name}")),
            },
            other => {
                return fail(format!("magnification animation expected, found {other:?}"));
            }
        }),
        Kind::DragAnimation => Value::DragAnimation(match value {
            Eval::Ident(name) => match name.as_str() {
                "organic" => crate::DragAnimation::Organic,
                "none" => crate::DragAnimation::None,
                _ => return fail(format!("unknown drag animation {name}")),
            },
            other => return fail(format!("drag animation expected, found {other:?}")),
        }),
        Kind::IconKey => return fail("an icon key is read as text"),
        Kind::IconPack => Value::IconPack(match value {
            Eval::Ident(name) => match crate::icons::IconPack::parse(name) {
                Some(pack) => pack,
                None => return fail(format!("unknown icon pack {name}")),
            },
            other => return fail(format!("icon pack expected, found {other:?}")),
        }),
        Kind::Length => Value::Length(length_of(value)?),
        Kind::Number => match number(value)? {
            (v, Unit::None) => Value::Number(v),
            (_, unit) => return fail(format!("expected a unitless number, found unit {unit:?}")),
        },
        Kind::Duration => match number(value)? {
            (v, Unit::Ms) => Value::Duration(v),
            (0., Unit::None) => Value::Duration(0.),
            (_, unit) => return fail(format!("expected a duration, found unit {unit:?}")),
        },
        Kind::Easing => match value {
            Eval::Easing(easing) => Value::Easing(*easing),
            other => return fail(format!("expected an easing, found {other:?}")),
        },
        Kind::Border => {
            let items = match value {
                Eval::Seq(items) => items.clone(),
                other => vec![other.clone()],
            };
            let mut width = None;
            let mut color = None;
            let mut none = false;
            for item in &items {
                match item {
                    Eval::Num(..) => width = Some(length_of(item)?),
                    Eval::Color(c) => color = Some(*c),
                    Eval::Ident(style) if style == "none" || style == "hidden" => none = true,
                    Eval::Ident(_) => {}
                    other => return fail(format!("border: unexpected component {other:?}")),
                }
            }
            Value::Border(Border {
                width: if none { 0. } else { width.unwrap_or(0.) },
                color: color.unwrap_or(Rgba::TRANSPARENT),
            })
        }
        Kind::Shadow => {
            let first = match value {
                Eval::List(shadows) => shadows
                    .first()
                    .cloned()
                    .unwrap_or(Eval::Ident("none".into())),
                other => other.clone(),
            };
            if first == Eval::Ident("none".into()) {
                return Ok(Value::Shadow(Shadow {
                    x: 0.,
                    y: 0.,
                    blur: 0.,
                    spread: 0.,
                    color: Rgba::TRANSPARENT,
                }));
            }
            let items = match first {
                Eval::Seq(items) => items,
                other => vec![other],
            };
            let mut lengths = Vec::new();
            let mut color = None;
            for item in &items {
                match item {
                    Eval::Num(..) => lengths.push(length_of(item)?),
                    Eval::Color(c) => color = Some(*c),
                    Eval::Ident(inset) if inset == "inset" => {
                        return fail("inset shadows are not supported");
                    }
                    other => return fail(format!("shadow: unexpected component {other:?}")),
                }
            }
            if !(2..=4).contains(&lengths.len()) {
                return fail("shadow: expected two to four lengths");
            }
            Value::Shadow(Shadow {
                x: lengths[0],
                y: lengths[1],
                blur: lengths.get(2).copied().unwrap_or(0.),
                spread: lengths.get(3).copied().unwrap_or(0.),
                color: color.unwrap_or(Rgba::new(0., 0., 0., 1.)),
            })
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn with(vars: &[(&str, &str)], raw: &str, kind: Kind) -> Result<Value, EvalError> {
        let map: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        let lookup = move |name: &str| map.get(name).cloned();
        evaluate(raw, kind, &Scope { lookup: &lookup })
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn lengths_numbers_and_durations() {
        assert_eq!(with(&[], "32px", Kind::Length), Ok(Value::Length(32.)));
        assert_eq!(with(&[], "0", Kind::Length), Ok(Value::Length(0.)));
        assert_eq!(with(&[], ".72", Kind::Number), Ok(Value::Number(0.72)));
        assert_eq!(with(&[], ".16s", Kind::Duration), Ok(Value::Duration(160.)));
        assert_eq!(
            with(&[], "340ms", Kind::Duration),
            Ok(Value::Duration(340.))
        );
        assert!(with(&[], "12", Kind::Length).is_err());
        assert!(with(&[], "2em", Kind::Length).is_err());
    }

    #[test]
    fn var_follows_references_fallbacks_and_detects_cycles() {
        let vars = [
            ("--a", "var(--b)"),
            ("--b", "12px"),
            ("--x", "var(--y)"),
            ("--y", "var(--x)"),
        ];
        assert_eq!(
            with(&vars, "var(--a)", Kind::Length),
            Ok(Value::Length(12.))
        );
        assert_eq!(
            with(&vars, "var(--missing, 4px)", Kind::Length),
            Ok(Value::Length(4.))
        );
        assert_eq!(
            with(&vars, "var(--missing, var(--b))", Kind::Length),
            Ok(Value::Length(12.))
        );
        let cycle = with(&vars, "var(--x)", Kind::Length).unwrap_err();
        assert!(cycle.0.contains("cycle"), "{cycle:?}");
        assert!(with(&vars, "var(--missing)", Kind::Length).is_err());
    }

    #[test]
    fn calc_respects_precedence_and_units() {
        let vars = [("--icon-size", "32px"), ("--pad", "2px")];
        assert_eq!(
            with(
                &vars,
                "calc(var(--icon-size) + var(--pad) * 2)",
                Kind::Length
            ),
            Ok(Value::Length(36.))
        );
        assert_eq!(
            with(&vars, "calc(var(--icon-size) * .26)", Kind::Length).map(|v| match v {
                Value::Length(l) => close(l, 8.32),
                _ => false,
            }),
            Ok(true)
        );
        assert_eq!(
            with(&vars, "calc((4px + 2px) / 2)", Kind::Length),
            Ok(Value::Length(3.))
        );
        assert_eq!(
            with(&vars, "calc(-1 * 2px)", Kind::Length),
            Ok(Value::Length(-2.))
        );
        assert!(with(&vars, "calc(2px * 3px)", Kind::Length).is_err());
        assert!(with(&vars, "calc(2px + 3)", Kind::Length).is_err());
        assert_eq!(
            with(&[], "max(4px, 9px)", Kind::Length),
            Ok(Value::Length(9.))
        );
        assert_eq!(
            with(&[], "clamp(1px, 9px, 5px)", Kind::Length),
            Ok(Value::Length(5.))
        );
    }

    #[test]
    fn colors_from_hex_rgb_and_oklch() {
        assert_eq!(
            with(&[], "#b853ca", Kind::Color),
            Ok(Value::Color(Rgba::new(
                184. / 255.,
                83. / 255.,
                202. / 255.,
                1.
            )))
        );
        assert_eq!(
            with(&[], "#fff8", Kind::Color)
                .map(|v| matches!(v, Value::Color(c) if close(c.a, 8. / 15.))),
            Ok(true)
        );
        assert_eq!(
            with(&[], "rgba(0,0,0,1)", Kind::Color),
            Ok(Value::Color(Rgba::new(0., 0., 0., 1.)))
        );
        let vars = [("--o", ".48")];
        assert_eq!(
            with(&vars, "rgb(0 0 0 / var(--o, .5))", Kind::Color),
            Ok(Value::Color(Rgba::new(0., 0., 0., 0.48)))
        );
        // oklch(62.8 % 0.2577 29.23) ≈ pure sRGB red.
        let Value::Color(red) = with(&[], "oklch(62.8% 0.2577 29.23)", Kind::Color).unwrap() else {
            panic!()
        };
        assert!(red.r > 0.99 && red.g < 0.02 && red.b < 0.02, "{red:?}");
        assert_eq!(
            with(&[], "transparent", Kind::Color),
            Ok(Value::Color(Rgba::TRANSPARENT))
        );
    }

    #[test]
    fn shell_material_choices_are_closed_and_follow_variables() {
        use crate::value::Material;
        let choices = [
            ("off", Material::Off),
            ("wallpaper", Material::Wallpaper),
            ("blur", Material::Blur),
            ("custom-glass", Material::CustomGlass),
            ("acrylic", Material::Acrylic),
            ("thin", Material::Thin),
            ("mica", Material::Mica),
            ("mica-alt", Material::MicaAlt),
        ];
        for (raw, choice) in choices {
            assert_eq!(with(&[], raw, Kind::Material), Ok(Value::Material(choice)));
        }
        let vars = [("--shell-background-material", "custom-glass")];
        assert_eq!(
            with(&vars, "var(--shell-background-material)", Kind::Material),
            Ok(Value::Material(Material::CustomGlass))
        );
        assert!(with(&[], "unknown", Kind::Material).is_err());
    }

    #[test]
    fn color_mix_blends_premultiplied_and_scales_alpha() {
        let vars = [("--c", "#ff0000"), ("--opacity", ".72")];
        let Value::Color(mixed) = with(
            &vars,
            "color-mix(in srgb, var(--c) calc(var(--opacity) * 100%), transparent)",
            Kind::Color,
        )
        .unwrap() else {
            panic!()
        };
        // Mix with transparent: same hue, 72% opacity.
        assert!(
            close(mixed.r, 1.) && close(mixed.g, 0.) && close(mixed.a, 0.72),
            "{mixed:?}"
        );
        let Value::Color(half) =
            with(&[], "color-mix(in srgb, #000000, #ffffff)", Kind::Color).unwrap()
        else {
            panic!()
        };
        assert!(close(half.r, 0.5) && close(half.a, 1.));
        let Value::Color(partial) = with(
            &[],
            "color-mix(in srgb, #000000 20%, #ffffff 30%)",
            Kind::Color,
        )
        .unwrap() else {
            panic!()
        };
        assert!(
            close(partial.r, 0.6) && close(partial.a, 0.5),
            "{partial:?}"
        );
        assert!(with(&[], "color-mix(in oklab, #000, #fff)", Kind::Color).is_err());
    }

    #[test]
    fn effect_durations_multiply_a_unitless_parameter() {
        // `--focus-slide-duration` of the gloof-dock-focus-follow Effect.
        let vars = [("--duration-ms", "420")];
        assert_eq!(
            with(&vars, "calc(var(--duration-ms) * 1ms)", Kind::Duration),
            Ok(Value::Duration(420.))
        );
    }

    #[test]
    fn easings_borders_and_shadows() {
        assert_eq!(
            with(&[], "ease-out", Kind::Easing),
            Ok(Value::Easing(Easing::EASE_OUT))
        );
        assert_eq!(
            with(&[], "cubic-bezier(.34, 1.56, .64, 1)", Kind::Easing),
            Ok(Value::Easing(Easing(0.34, 1.56, 0.64, 1.)))
        );
        let vars = [("--w", "1px"), ("--col", "#ffffff")];
        assert_eq!(
            with(&vars, "var(--w, 1px) solid var(--col)", Kind::Border),
            Ok(Value::Border(Border {
                width: 1.,
                color: Rgba::new(1., 1., 1., 1.)
            }))
        );
        assert_eq!(
            with(&[], "none", Kind::Border).map(|v| matches!(v, Value::Border(b) if b.width == 0.)),
            Ok(true)
        );
        let vars = [("--o", ".48")];
        assert_eq!(
            with(&vars, "0 10px 34px rgb(0 0 0 / var(--o))", Kind::Shadow),
            Ok(Value::Shadow(Shadow {
                x: 0.,
                y: 10.,
                blur: 34.,
                spread: 0.,
                color: Rgba::new(0., 0., 0., 0.48)
            }))
        );
        assert!(with(&[], "inset 0 1px 2px #000", Kind::Shadow).is_err());
    }
}
