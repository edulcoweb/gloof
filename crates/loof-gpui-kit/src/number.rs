//! Numeric logic of the slider and the numeric field, without GPUI: bounds, step, decimals, reading
//! of an input, keyboard step. Tested without a window.

/// Range and precision of a numeric value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NumberSpec {
    pub min: f64,
    pub max: f64,
    /// Step of the slider and of the arrows; the value is aligned on `min + n × step`.
    pub step: f64,
    /// Displayed decimals.
    pub decimals: usize,
}

/// Why an input is refused.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NumberError {
    Empty,
    Invalid,
    OutOfRange { min: f64, max: f64 },
}

impl Default for NumberSpec {
    fn default() -> Self {
        Self {
            min: 0.,
            max: 100.,
            step: 1.,
            decimals: 0,
        }
    }
}

impl NumberSpec {
    pub fn new(min: f64, max: f64) -> Self {
        Self {
            min,
            max: max.max(min),
            ..Self::default()
        }
    }

    pub fn step(mut self, step: f64) -> Self {
        self.step = if step > 0. { step } else { 1. };
        self
    }

    pub fn decimals(mut self, decimals: usize) -> Self {
        self.decimals = decimals;
        self
    }

    pub fn span(&self) -> f64 {
        (self.max - self.min).max(f64::EPSILON)
    }

    /// Clamps then aligns to the step (and to the displayed decimals).
    pub fn snap(&self, value: f64) -> f64 {
        let clamped = value.clamp(self.min, self.max);
        let steps = ((clamped - self.min) / self.step).round();
        let snapped = (self.min + steps * self.step).clamp(self.min, self.max);
        let scale = 10f64.powi(self.decimals as i32 + 2);
        (snapped * scale).round() / scale
    }

    /// Position of `value` in the range, between 0 and 1.
    pub fn fraction(&self, value: f64) -> f64 {
        ((value - self.min) / self.span()).clamp(0., 1.)
    }

    /// Value aligned at the `fraction` position (0 to 1) of the range.
    pub fn value_at(&self, fraction: f64) -> f64 {
        self.snap(self.min + fraction.clamp(0., 1.) * self.span())
    }

    /// Text displayed for a value.
    pub fn format(&self, value: f64) -> String {
        format!("{value:.*}", self.decimals)
    }

    /// Reads an input (comma or decimal point). Out of range: refused, not clamped, so that
    /// the user sees their error.
    pub fn parse(&self, text: &str) -> Result<f64, NumberError> {
        let text = text.trim().replace(',', ".");
        if text.is_empty() {
            return Err(NumberError::Empty);
        }
        let value: f64 = text.parse().map_err(|_| NumberError::Invalid)?;
        if !value.is_finite() {
            return Err(NumberError::Invalid);
        }
        if value < self.min || value > self.max {
            return Err(NumberError::OutOfRange {
                min: self.min,
                max: self.max,
            });
        }
        Ok(self.snap(value))
    }

    /// Value after `count` steps (negative to go back), clamped.
    pub fn stepped(&self, value: f64, count: i32) -> f64 {
        self.snap(value + self.step * count as f64)
    }

    /// A step in this direction (`count` > 0: toward `max`, < 0: toward `min`) leads nowhere
    /// anymore: the − or + button has no travel left.
    pub fn at_limit(&self, value: f64, count: i32) -> bool {
        (count < 0 && value <= self.min) || (count > 0 && value >= self.max)
    }

    /// Value after a slider key: arrows (one step), Page (ten steps), Home, End.
    pub fn key(&self, value: f64, key: &str) -> Option<f64> {
        match key {
            "left" | "down" => Some(self.stepped(value, -1)),
            "right" | "up" => Some(self.stepped(value, 1)),
            "pagedown" => Some(self.stepped(value, -10)),
            "pageup" => Some(self.stepped(value, 10)),
            "home" => Some(self.min),
            "end" => Some(self.max),
            _ => None,
        }
        .filter(|next| (next - value).abs() > f64::EPSILON)
    }
}

/// Is a typed character admitted in a numeric field?
pub fn accepts_char(ch: char) -> bool {
    ch.is_ascii_digit() || matches!(ch, '.' | ',' | '-')
}

/// Applies an editing key to the input in progress. `current` is the input (or the displayed value
/// if editing has not started); the first character typed replaces everything, as if
/// the field were selected.
pub fn edit(
    editing: Option<&str>,
    current: &str,
    key: &str,
    key_char: Option<&str>,
) -> Option<String> {
    match key {
        "backspace" => {
            let mut text = editing.unwrap_or(current).to_owned();
            text.pop();
            Some(text)
        }
        "delete" => Some(String::new()),
        _ => {
            let ch = key_char?.chars().next().filter(|c| accepts_char(*c))?;
            let mut text = editing.map(str::to_owned).unwrap_or_default();
            text.push(ch);
            Some(text)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> NumberSpec {
        NumberSpec::new(0., 100.).step(5.)
    }

    #[test]
    fn snap_clamps_and_aligns_on_the_step() {
        assert_eq!(spec().snap(12.), 10.);
        assert_eq!(spec().snap(13.), 15.);
        assert_eq!(spec().snap(-4.), 0.);
        assert_eq!(spec().snap(1e9), 100.);
        let fine = NumberSpec::new(0., 1.).step(0.05).decimals(2);
        assert_eq!(fine.snap(0.333), 0.35);
        assert_eq!(fine.format(0.35), "0.35");
        // Offset range: the alignment starts from `min`.
        assert_eq!(NumberSpec::new(3., 30.).step(10.).snap(14.), 13.);
    }

    #[test]
    fn fraction_and_value_are_inverse() {
        let s = spec();
        assert_eq!(s.fraction(50.), 0.5);
        assert_eq!(s.value_at(0.5), 50.);
        assert_eq!(s.value_at(2.), 100.);
        assert_eq!(s.value_at(-1.), 0.);
        assert_eq!(s.value_at(s.fraction(35.)), 35.);
    }

    #[test]
    fn parse_accepts_comma_and_rejects_out_of_range() {
        let s = NumberSpec::new(0., 2.).step(0.1).decimals(1);
        assert_eq!(s.parse("1,5"), Ok(1.5));
        assert_eq!(s.parse(" 0.3 "), Ok(0.3));
        assert_eq!(s.parse(""), Err(NumberError::Empty));
        assert_eq!(s.parse("abc"), Err(NumberError::Invalid));
        assert_eq!(s.parse("1.2.3"), Err(NumberError::Invalid));
        assert_eq!(s.parse("-"), Err(NumberError::Invalid));
        assert_eq!(
            s.parse("3"),
            Err(NumberError::OutOfRange { min: 0., max: 2. })
        );
        assert_eq!(s.parse("1.04"), Ok(1.));
    }

    #[test]
    fn stepper_buttons_use_the_registry_step_and_stop_at_the_bounds() {
        let s = NumberSpec::new(0., 2.).step(0.25).decimals(2);
        assert_eq!(s.stepped(1., 1), 1.25);
        assert_eq!(s.stepped(1., -1), 0.75);
        // Shift = ten steps, clamped to the bounds.
        assert_eq!(s.stepped(1., 10), 2.);
        assert_eq!(s.stepped(1., -10), 0.);
        assert!(s.at_limit(2., 1) && !s.at_limit(2., -1));
        assert!(s.at_limit(0., -1) && !s.at_limit(0., 1));
        assert!(!s.at_limit(1., 1) && !s.at_limit(1., -1));
        // An off-step value is brought back onto the registry grid, from `min`.
        assert_eq!(NumberSpec::new(3., 30.).step(10.).stepped(14., 1), 23.);
    }

    #[test]
    fn keys_move_by_step_page_and_ends() {
        let s = spec();
        assert_eq!(s.key(50., "right"), Some(55.));
        assert_eq!(s.key(50., "down"), Some(45.));
        assert_eq!(s.key(50., "pageup"), Some(100.));
        assert_eq!(s.key(50., "pagedown"), Some(0.));
        assert_eq!(s.key(50., "home"), Some(0.));
        assert_eq!(s.key(50., "end"), Some(100.));
        assert_eq!(s.key(100., "right"), None, "already at the maximum");
        assert_eq!(s.key(0., "left"), None);
        assert_eq!(s.key(50., "a"), None);
    }

    #[test]
    fn editing_replaces_on_first_char_then_appends() {
        assert_eq!(edit(None, "42", "5", Some("5")), Some("5".into()));
        assert_eq!(edit(Some("5"), "42", "1", Some("1")), Some("51".into()));
        assert_eq!(edit(None, "42", "backspace", None), Some("4".into()));
        assert_eq!(
            edit(Some("5"), "42", "backspace", None),
            Some(String::new())
        );
        assert_eq!(edit(Some("5"), "42", "delete", None), Some(String::new()));
        assert_eq!(edit(None, "42", "a", Some("a")), None, "letter rejected");
        assert_eq!(edit(None, "42", "-", Some("-")), Some("-".into()));
        assert_eq!(edit(None, "42", "left", None), None);
    }
}
