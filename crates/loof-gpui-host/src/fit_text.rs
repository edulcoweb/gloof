//! The common rule of text Modules on a side edge of the Dock: a
//! Module keeps within the thickness of an item and never widens the capsule. Its text is made of
//! tokens (values, separators, spaces); it takes one line per group (a run between spaces), or else
//! wraps greedily at its separators, the separator at a break disappearing, at the largest size
//! that fits, common to every line, from the Theme's text size down to its smallest size; beyond
//! the Theme's number of lines, or at the smallest size, it ends with an ellipsis.
//!
//! Nothing here is tied to a Module or to a size: the budget, the sizes and the lines come from
//! the Theme, the widths from the measure the caller passes (the window's text system), so every
//! locale, format and font is measured, never estimated.

/// What a token of a text Module is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A value: digits, a name, a free text. Never cut in two.
    Value,
    /// A separator (`/`, `:`, `-`…): a line may break there, and the separator then disappears.
    Separator,
    /// A space: it separates two groups, each on its own line when the text does not fit.
    Space,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    pub text: String,
    pub kind: Kind,
}

impl Token {
    pub fn new(text: impl Into<String>, kind: Kind) -> Self {
        Self {
            text: text.into(),
            kind,
        }
    }
}

/// The Theme's text of the Dock's text Modules (`dock.modules.text.*`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextFit {
    /// Size on one line, and the largest one on a side edge.
    pub size: f32,
    /// Smallest size on a side edge.
    pub min_size: f32,
    /// Most lines on a side edge.
    pub max_lines: usize,
}

impl Default for TextFit {
    fn default() -> Self {
        Self {
            size: 13.,
            min_size: 9.,
            max_lines: 3,
        }
    }
}

/// Step between two sizes tried, in logical pixels.
const STEP: f32 = 0.5;
const ELLIPSIS: char = '…';

/// Lines and their common size.
#[derive(Clone, Debug, PartialEq)]
pub struct Fitted {
    pub lines: Vec<String>,
    pub size: f32,
}

/// The tokens laid within `budget`, by `measure(text, size)` (its width in logical pixels).
pub fn fit(
    tokens: &[Token],
    budget: f32,
    theme: TextFit,
    measure: impl Fn(&str, f32) -> f32,
) -> Fitted {
    let groups = groups(tokens);
    let max_lines = theme.max_lines.max(1);
    let largest = theme.size.max(1.);
    let smallest = theme.min_size.clamp(1., largest);
    let fits = |lines: &[String], size: f32| {
        lines.len() <= max_lines
            && lines
                .iter()
                .all(|line| measure(line, size) <= budget + 0.01)
    };
    let mut size = largest;
    loop {
        // One line per group first, then a wrap at the separators: fewer lines win at a size.
        let plain: Vec<String> = groups.iter().map(|group| joined(group)).collect();
        if fits(&plain, size) {
            return Fitted { lines: plain, size };
        }
        let wrapped = wrap_all(&groups, size, budget, &measure);
        if fits(&wrapped, size) {
            return Fitted {
                lines: wrapped,
                size,
            };
        }
        if size <= smallest {
            break;
        }
        size = (size - STEP).max(smallest);
    }
    // At the smallest size: the first lines, the last one ending with an ellipsis if text is left
    // over, each one cut to the budget.
    let wrapped = wrap_all(&groups, smallest, budget, &measure);
    let left_over = wrapped.len() > max_lines;
    let mut lines: Vec<String> = wrapped.into_iter().take(max_lines).collect();
    let last = lines.len().saturating_sub(1);
    for (at, line) in lines.iter_mut().enumerate() {
        let forced = left_over && at == last;
        *line = cut(line, forced, smallest, budget, &measure);
    }
    Fitted {
        lines,
        size: smallest,
    }
}

/// Runs of tokens between spaces.
fn groups(tokens: &[Token]) -> Vec<Vec<&Token>> {
    let mut groups: Vec<Vec<&Token>> = vec![Vec::new()];
    for token in tokens {
        if token.kind == Kind::Space {
            if groups.last().is_some_and(|group| !group.is_empty()) {
                groups.push(Vec::new());
            }
        } else {
            groups.last_mut().expect("one group").push(token);
        }
    }
    groups.retain(|group| !group.is_empty());
    groups
}

fn joined(tokens: &[&Token]) -> String {
    tokens.iter().map(|token| token.text.as_str()).collect()
}

fn wrap_all(
    groups: &[Vec<&Token>],
    size: f32,
    budget: f32,
    measure: &impl Fn(&str, f32) -> f32,
) -> Vec<String> {
    groups
        .iter()
        .flat_map(|group| wrap(group, size, budget, measure))
        .collect()
}

/// A greedy wrap of one group at its separators; the separators at a break disappear.
fn wrap(
    group: &[&Token],
    size: f32,
    budget: f32,
    measure: &impl Fn(&str, f32) -> f32,
) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line: Vec<&Token> = Vec::new();
    let mut pending: Vec<&Token> = Vec::new();
    for token in group {
        if token.kind == Kind::Separator {
            pending.push(token);
            continue;
        }
        let mut trial = line.clone();
        trial.extend(pending.iter().copied());
        trial.push(token);
        if !line.is_empty() && measure(&joined(&trial), size) > budget {
            lines.push(joined(&line));
            line = vec![token];
        } else {
            line = trial;
        }
        pending.clear();
    }
    // Trailing separators stay with the text: they are part of it, not a break.
    line.extend(pending);
    if !line.is_empty() {
        lines.push(joined(&line));
    }
    lines
}

/// `line` cut to `budget` with an ellipsis; `forced` ends it with one even if it fits.
fn cut(
    line: &str,
    forced: bool,
    size: f32,
    budget: f32,
    measure: &impl Fn(&str, f32) -> f32,
) -> String {
    if !forced && measure(line, size) <= budget + 0.01 {
        return line.to_owned();
    }
    let mut chars: Vec<char> = line.chars().collect();
    loop {
        let candidate: String = chars.iter().chain(std::iter::once(&ELLIPSIS)).collect();
        if chars.is_empty() || measure(&candidate, size) <= budget + 0.01 {
            return candidate;
        }
        chars.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every character is `0.6 × size` wide: close enough to a proportional font for the rule.
    fn measure(text: &str, size: f32) -> f32 {
        text.chars().count() as f32 * size * 0.6
    }

    fn clock(text: &str) -> Vec<Token> {
        // `22/10/2026  17:14` as the date and time blocks spell it.
        let mut tokens = Vec::new();
        let mut value = String::new();
        for c in text.chars() {
            let kind = match c {
                ' ' => Some(Kind::Space),
                '/' | ':' | '-' | '.' | ',' => Some(Kind::Separator),
                _ => None,
            };
            match kind {
                Some(kind) => {
                    if !value.is_empty() {
                        tokens.push(Token::new(std::mem::take(&mut value), Kind::Value));
                    }
                    tokens.push(Token::new(c.to_string(), kind));
                }
                None => value.push(c),
            }
        }
        if !value.is_empty() {
            tokens.push(Token::new(value, Kind::Value));
        }
        tokens
    }

    #[test]
    fn a_text_that_fits_stays_on_one_line_at_its_size() {
        let fitted = fit(&clock("17:14"), 60., TextFit::default(), measure);
        assert_eq!(fitted.lines, ["17:14"]);
        assert_eq!(fitted.size, 13.);
    }

    #[test]
    fn groups_take_a_line_each_before_the_text_shrinks() {
        // 10 characters at 13 px are 78 wide; each group fits in 80.
        let fitted = fit(
            &clock("22/10/2026  17:14"),
            80.,
            TextFit::default(),
            measure,
        );
        assert_eq!(fitted.lines, ["22/10/2026", "17:14"]);
        assert_eq!(fitted.size, 13.);
    }

    #[test]
    fn a_narrow_budget_wraps_at_the_separators_and_drops_them() {
        // The default clock in a 32 px item: three lines, separators at the breaks gone.
        let fitted = fit(
            &clock("22/10/2026  17:14"),
            32.,
            TextFit::default(),
            measure,
        );
        assert_eq!(fitted.lines, ["22/10", "2026", "17:14"]);
        assert!(fitted.size < 13. && fitted.size >= 9., "{}", fitted.size);
        assert!(
            fitted
                .lines
                .iter()
                .all(|line| measure(line, fitted.size) <= 32.)
        );
    }

    #[test]
    fn the_largest_size_that_fits_wins_and_is_common() {
        let fitted = fit(
            &clock("22/10/2026  17:14"),
            32.,
            TextFit::default(),
            measure,
        );
        // At the next larger step, the same lines no longer fit.
        let larger = fitted.size + STEP;
        assert!(fitted.lines.iter().any(|line| measure(line, larger) > 32.));
    }

    #[test]
    fn beyond_the_lines_or_the_smallest_size_the_text_ends_with_an_ellipsis() {
        let theme = TextFit {
            max_lines: 2,
            ..TextFit::default()
        };
        let fitted = fit(&clock("22/10/2026  17:14"), 32., theme, measure);
        assert_eq!(fitted.size, 9.);
        assert_eq!(fitted.lines.len(), 2);
        assert!(fitted.lines[1].ends_with(ELLIPSIS), "{:?}", fitted.lines);
        // A single value wider than the budget at the smallest size is cut.
        let fitted = fit(
            &[Token::new("Wednesday", Kind::Value)],
            20.,
            TextFit::default(),
            measure,
        );
        assert_eq!(fitted.lines.len(), 1);
        assert!(fitted.lines[0].ends_with(ELLIPSIS));
        assert!(measure(&fitted.lines[0], 9.) <= 20.);
    }

    #[test]
    fn the_theme_bounds_are_honoured_whatever_they_are() {
        // A Theme with a smaller text and more lines: the same rule, nothing tied to 13 or 3.
        let theme = TextFit {
            size: 11.,
            min_size: 7.,
            max_lines: 6,
        };
        let fitted = fit(
            &clock("Thursday 22 October 2026  17:14"),
            40.,
            theme,
            measure,
        );
        assert!(fitted.size <= 11. && fitted.size >= 7.);
        assert!(fitted.lines.len() <= 6);
        assert!(
            fitted
                .lines
                .iter()
                .all(|line| measure(line, fitted.size) <= 40.01)
        );
        // An inverted minimum is read as the size itself.
        let odd = TextFit {
            size: 10.,
            min_size: 14.,
            max_lines: 0,
        };
        let fitted = fit(&clock("17:14"), 100., odd, measure);
        assert_eq!((fitted.lines.len(), fitted.size), (1, 10.));
    }
}
