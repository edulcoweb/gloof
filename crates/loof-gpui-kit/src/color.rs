//! Color picker logic, without GPUI: hue-saturation-value, OKLCH, alpha,
//! reading and writing of color formats (`#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `rgb()`,
//! `rgba()`, `oklch()`), hexadecimal input and keyboard movement. Tested without a window.
//!
//! The accepted formats are those of the core (`loof_style::eval`) restricted to the grammar of
//! the former Settings editor (`assets/shared/color.js`, oracle `color.test.js`): no color name
//! (except `transparent`), no `color-mix()` nor `var()`.

use gpui::Rgba;

use crate::tokens::{format_hex, parse_hex};

/// Color as hue (0–360°), saturation and value (0–1). The picker keeps the hue even when
/// the input or the value makes it indeterminate (gray, black): going through RGB would lose it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hsv {
    pub h: f32,
    pub s: f32,
    pub v: f32,
}

impl Hsv {
    pub fn new(h: f32, s: f32, v: f32) -> Self {
        Self {
            h: h.rem_euclid(360.),
            s: s.clamp(0., 1.),
            v: v.clamp(0., 1.),
        }
    }

    pub fn from_rgba(color: Rgba) -> Self {
        let max = color.r.max(color.g).max(color.b);
        let min = color.r.min(color.g).min(color.b);
        let delta = max - min;
        let h = if delta <= f32::EPSILON {
            0.
        } else if max == color.r {
            60. * ((color.g - color.b) / delta).rem_euclid(6.)
        } else if max == color.g {
            60. * ((color.b - color.r) / delta + 2.)
        } else {
            60. * ((color.r - color.g) / delta + 4.)
        };
        let s = if max <= f32::EPSILON { 0. } else { delta / max };
        Self::new(h, s, max)
    }

    pub fn to_rgba(self) -> Rgba {
        let c = self.v * self.s;
        let x = c * (1. - ((self.h / 60.) % 2. - 1.).abs());
        let m = self.v - c;
        let (r, g, b) = match (self.h / 60.).floor() as i32 {
            0 => (c, x, 0.),
            1 => (x, c, 0.),
            2 => (0., c, x),
            3 => (0., x, c),
            4 => (x, 0., c),
            _ => (c, 0., x),
        };
        Rgba {
            r: r + m,
            g: g + m,
            b: b + m,
            a: 1.,
        }
    }

    /// Like [`Hsv::from_rgba`], but the hue of `previous` is kept when the color has none
    /// (gray, black, white): going from one model to the other must not lose the chosen hue.
    pub fn from_rgba_keeping_hue(color: Rgba, previous: Hsv) -> Self {
        let next = Self::from_rgba(color);
        if next.s <= 1e-4 || next.v <= 1e-4 {
            Self::new(previous.h, next.s, next.v)
        } else {
            next
        }
    }

    /// The pure hue (saturation and value at full), background of the saturation/value square.
    pub fn hue_color(self) -> Rgba {
        Hsv::new(self.h, 1., 1.).to_rgba()
    }

    /// Position (x = saturation, y = 1 − value) in the square, between 0 and 1.
    pub fn square_position(self) -> (f32, f32) {
        (self.s, 1. - self.v)
    }

    /// Sets saturation and value from a position (0–1) in the square.
    pub fn with_square_position(self, x: f32, y: f32) -> Self {
        Hsv::new(self.h, x, 1. - y)
    }

    /// Movement in the square with arrow keys: 1% per step, 10% with Shift.
    pub fn square_key(self, key: &str, big: bool) -> Option<Self> {
        let step = if big { 0.10 } else { 0.01 };
        let next = match key {
            "left" => Hsv::new(self.h, self.s - step, self.v),
            "right" => Hsv::new(self.h, self.s + step, self.v),
            "up" => Hsv::new(self.h, self.s, self.v + step),
            "down" => Hsv::new(self.h, self.s, self.v - step),
            _ => return None,
        };
        (next != self).then_some(next)
    }

    /// Hue movement with arrow keys: 1° per step, 15° with Shift; Home and End at the bounds.
    pub fn hue_key(self, key: &str, big: bool) -> Option<Self> {
        let step = if big { 15. } else { 1. };
        let h = match key {
            "left" | "down" => self.h - step,
            "right" | "up" => self.h + step,
            "home" => 0.,
            "end" => 359.,
            _ => return None,
        };
        let next = Hsv::new(h, self.s, self.v);
        (next != self).then_some(next)
    }
}

/// Reads a hexadecimal input (`#rgb`, `#rrggbb`, with or without `#`).
pub fn parse_input(text: &str) -> Option<Rgba> {
    let digits = text.trim().trim_start_matches('#');
    matches!(digits.len(), 3 | 6)
        .then(|| parse_hex(digits))
        .flatten()
}

/// Displayed hexadecimal text of a color (`#rrggbb`).
pub fn display(color: Rgba) -> String {
    format_hex(color)
}

/// Applies a key to the hexadecimal input: hex digits (six at most), backspace.
/// The first character typed replaces everything.
pub fn edit_hex(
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
            let ch = key_char?
                .chars()
                .next()
                .filter(|c| c.is_ascii_hexdigit() || *c == '#')?;
            let mut text = editing.map(str::to_owned).unwrap_or_default();
            if ch == '#' {
                return text.is_empty().then(|| "#".to_owned());
            }
            if text.trim_start_matches('#').len() >= 6 {
                return None;
            }
            text.push(ch);
            Some(text)
        }
    }
}

// ── OKLCH ────────────────────────────────────────────────────────────────────────────────────

/// Maximum chroma of the OKLCH plane (the former Settings plane goes from 0 to 0.5; the sRGB gamut
/// stops around 0.37).
pub const OKLCH_MAX_CHROMA: f32 = 0.5;

fn srgb_to_linear(value: f64) -> f64 {
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(value: f64) -> f64 {
    if value <= 0.003_130_8 {
        12.92 * value
    } else {
        1.055 * value.powf(1. / 2.4) - 0.055
    }
}

/// OKLCH color: lightness (0–1), chroma (0–0.5) and hue (0–360°). The picker keeps it
/// alongside the HSV model: the hue and chroma survive an indeterminate value (gray).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Oklch {
    pub l: f32,
    pub c: f32,
    pub h: f32,
}

impl Oklch {
    pub fn new(l: f32, c: f32, h: f32) -> Self {
        Self {
            l: l.clamp(0., 1.),
            c: c.clamp(0., OKLCH_MAX_CHROMA),
            h: h.rem_euclid(360.),
        }
    }

    /// OKLCH of an sRGB color (alpha is ignored). Björn Ottosson's matrices, like
    /// `srgbToOklch` of `color.js`.
    pub fn from_rgba(color: Rgba) -> Self {
        let r = srgb_to_linear(f64::from(color.r));
        let g = srgb_to_linear(f64::from(color.g));
        let b = srgb_to_linear(f64::from(color.b));
        let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b).cbrt();
        let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
        let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
        let lightness = 0.210_454_255_3 * l + 0.793_617_785 * m - 0.004_072_046_8 * s;
        let a = 1.977_998_495_1 * l - 2.428_592_205 * m + 0.450_593_709_9 * s;
        let b_axis = 0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766 * s;
        Self::new(
            lightness as f32,
            (a * a + b_axis * b_axis).sqrt() as f32,
            b_axis.atan2(a).to_degrees() as f32,
        )
    }

    /// Like [`Oklch::from_rgba`], but the hue of `previous` is kept when the color has none
    /// any more (almost zero chroma).
    pub fn from_rgba_keeping_hue(color: Rgba, previous: Oklch) -> Self {
        let next = Self::from_rgba(color);
        if next.c < 2e-3 {
            Self::new(next.l, next.c, previous.h)
        } else {
            next
        }
    }

    fn linear(self, chroma: f64) -> [f64; 3] {
        let angle = f64::from(self.h).to_radians();
        let a = chroma * angle.cos();
        let b = chroma * angle.sin();
        let lightness = f64::from(self.l);
        let l = lightness + 0.396_337_777_4 * a + 0.215_803_757_3 * b;
        let m = lightness - 0.105_561_345_8 * a - 0.063_854_172_8 * b;
        let s = lightness - 0.089_484_177_5 * a - 1.291_485_548 * b;
        let (l3, m3, s3) = (l.powi(3), m.powi(3), s.powi(3));
        [
            4.076_741_662_1 * l3 - 3.307_711_591_3 * m3 + 0.230_969_929_2 * s3,
            -1.268_438_004_6 * l3 + 2.609_757_401_1 * m3 - 0.341_319_396_5 * s3,
            -0.004_196_086_3 * l3 - 0.703_418_614_7 * m3 + 1.707_614_701 * s3,
        ]
    }

    /// The greatest chroma, at most that of the color, that stays within the sRGB gamut
    /// (bisection in 18 steps, like `oklchToSrgb` of `color.js`).
    fn fitted_chroma(self) -> f64 {
        let chroma = f64::from(self.c);
        let inside = |rgb: [f64; 3]| rgb.iter().all(|v| (-0.000_01..=1.000_01).contains(v));
        if inside(self.linear(chroma)) {
            return chroma;
        }
        let (mut low, mut high) = (0., chroma);
        for _ in 0..18 {
            let candidate = (low + high) / 2.;
            if inside(self.linear(candidate)) {
                low = candidate;
            } else {
                high = candidate;
            }
        }
        low
    }

    /// The same color brought back into the sRGB gamut by reducing the chroma: this is what the
    /// picker displays and writes.
    pub fn gamut_mapped(self) -> Self {
        Self::new(self.l, self.fitted_chroma() as f32, self.h)
    }

    /// The opaque sRGB color (chroma reduced to the gamut if needed).
    pub fn to_rgba(self) -> Rgba {
        let rgb = self.linear(self.fitted_chroma());
        let channel = |v: f64| linear_to_srgb(v).clamp(0., 1.) as f32;
        Rgba {
            r: channel(rgb[0]),
            g: channel(rgb[1]),
            b: channel(rgb[2]),
            a: 1.,
        }
    }

    /// Position (x = chroma over 0–0.5, y = 1 − lightness) in the plane, between 0 and 1.
    pub fn plane_position(self) -> (f32, f32) {
        ((self.c / OKLCH_MAX_CHROMA).clamp(0., 1.), 1. - self.l)
    }

    /// Sets chroma and lightness from a position (0–1) in the plane.
    pub fn with_plane_position(self, x: f32, y: f32) -> Self {
        Self::new(1. - y, x * OKLCH_MAX_CHROMA, self.h)
    }

    /// Movement in the plane with arrow keys: 0.01 per step, 0.05 with Shift (chroma left and
    /// right, lightness up and down).
    pub fn plane_key(self, key: &str, big: bool) -> Option<Self> {
        let step = if big { 0.05 } else { 0.01 };
        let next = match key {
            "left" => Self::new(self.l, self.c - step, self.h),
            "right" => Self::new(self.l, self.c + step, self.h),
            "up" => Self::new(self.l + step, self.c, self.h),
            "down" => Self::new(self.l - step, self.c, self.h),
            _ => return None,
        };
        (next != self).then_some(next)
    }

    /// Hue movement with arrow keys: 1° per step, 15° with Shift; Home and End at the bounds.
    pub fn hue_key(self, key: &str, big: bool) -> Option<Self> {
        let step = if big { 15. } else { 1. };
        let h = match key {
            "left" | "down" => self.h - step,
            "right" | "up" => self.h + step,
            "home" => 0.,
            "end" => 359.,
            _ => return None,
        };
        let next = Self::new(self.l, self.c, h);
        (next != self).then_some(next)
    }
}

/// Pure OKLCH hue for the hue strip (lightness 65%, chroma 0.22: the strip of the
/// former Settings), out-of-gamut brought back into the gamut.
pub fn oklch_hue_color(hue: f32) -> Rgba {
    Oklch::new(0.65, 0.22, hue).to_rgba()
}

// ── Alpha ────────────────────────────────────────────────────────────────────────────────────

/// Alpha as a whole percentage, like the former Settings slider's output.
pub fn alpha_percent(alpha: f32) -> u32 {
    (alpha.clamp(0., 1.) * 100.).round() as u32
}

/// Alpha slider movement with arrow keys: 1% per step, 10% with Shift; Home = transparent,
/// End = opaque. The result lands on a whole percentage.
pub fn alpha_key(alpha: f32, key: &str, big: bool) -> Option<f32> {
    let step = if big { 10 } else { 1 };
    let percent = alpha_percent(alpha) as i32;
    let next = match key {
        "left" | "down" => percent - step,
        "right" | "up" => percent + step,
        "home" => 0,
        "end" => 100,
        _ => return None,
    }
    .clamp(0, 100);
    (next != percent).then_some(next as f32 / 100.)
}

// ── Formats ──────────────────────────────────────────────────────────────────────────────────

/// Notation family of a color: the one in which a value is read and rewritten.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ColorFormat {
    /// `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`; writes `#rrggbb`, or `#rrggbbaa` if translucent.
    #[default]
    Hex,
    /// `rgb()` and `rgba()`; writes `rgb(r, g, b)`, or `rgba(r, g, b, a)` if translucent.
    Rgb,
    /// `oklch()`; writes `oklch(L% C H)`, or `oklch(L% C H / a)` if translucent.
    Oklch,
}

/// A value read: the sRGB color, the family in which it was written and, for OKLCH, the exact
/// triplet read (round trip without rounding drift).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParsedColor {
    pub color: Rgba,
    pub format: ColorFormat,
    pub oklch: Option<Oklch>,
}

/// Why an input is not a color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorError {
    Empty,
    Unrecognised,
    HexLength,
    RgbChannel,
    Alpha,
    OklchLightness,
    OklchChroma,
}

impl ColorError {
    /// Message displayed under the field (English, like the interface).
    pub fn message(self) -> &'static str {
        match self {
            Self::Empty => "Enter a color.",
            Self::Unrecognised => "Enter a valid HEX, RGBA or OKLCH color.",
            Self::HexLength => "HEX has 3, 4, 6 or 8 digits.",
            Self::RgbChannel => "RGB channels go from 0 to 255.",
            Self::Alpha => "Alpha goes from 0 to 1.",
            Self::OklchLightness => "OKLCH lightness goes from 0% to 100%.",
            Self::OklchChroma => "OKLCH chroma goes from 0 to 0.5.",
        }
    }
}

impl std::fmt::Display for ColorError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

fn rgba_of(r: f64, g: f64, b: f64, a: f64) -> Rgba {
    Rgba {
        r: r as f32,
        g: g as f32,
        b: b as f32,
        a: a as f32,
    }
}

fn parse_hex_digits(digits: &str) -> Result<ParsedColor, ColorError> {
    if !digits.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(ColorError::Unrecognised);
    }
    let byte = |range: std::ops::Range<usize>| u8::from_str_radix(&digits[range], 16).unwrap_or(0);
    let nibble = |i: usize| byte(i..i + 1) * 17;
    let (r, g, b, a) = match digits.len() {
        3 => (nibble(0), nibble(1), nibble(2), 255),
        4 => (nibble(0), nibble(1), nibble(2), nibble(3)),
        6 => (byte(0..2), byte(2..4), byte(4..6), 255),
        8 => (byte(0..2), byte(2..4), byte(4..6), byte(6..8)),
        _ => return Err(ColorError::HexLength),
    };
    Ok(ParsedColor {
        color: rgba_of(
            f64::from(r) / 255.,
            f64::from(g) / 255.,
            f64::from(b) / 255.,
            f64::from(a) / 255.,
        ),
        format: ColorFormat::Hex,
        oklch: None,
    })
}

/// A simple CSS number (sign, digits, one dot) with an optional `%` or unit.
fn number(token: &str, unit: &str) -> Option<(f64, bool)> {
    let (body, percent) = match token.strip_suffix('%') {
        Some(body) => (body, true),
        None => (
            token
                .strip_suffix(unit)
                .filter(|_| !unit.is_empty())
                .unwrap_or(token),
            false,
        ),
    };
    let digits = body.strip_prefix(['+', '-']).unwrap_or(body);
    let valid = !digits.is_empty()
        && digits.chars().filter(|c| *c == '.').count() <= 1
        && digits.chars().all(|c| c.is_ascii_digit() || c == '.')
        && digits.chars().any(|c| c.is_ascii_digit());
    if !valid {
        return None;
    }
    body.parse::<f64>().ok().map(|value| (value, percent))
}

fn alpha_of(token: &str) -> Result<f64, ColorError> {
    let (value, percent) = number(token, "").ok_or(ColorError::Unrecognised)?;
    let value = if percent { value / 100. } else { value };
    (0. ..=1.)
        .contains(&value)
        .then_some(value)
        .ok_or(ColorError::Alpha)
}

fn parse_rgb(inner: &str) -> Result<ParsedColor, ColorError> {
    let (channels, alpha): (Vec<&str>, Option<&str>) = if inner.contains(',') {
        if inner.contains('/') {
            return Err(ColorError::Unrecognised);
        }
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
        if !matches!(parts.len(), 3 | 4) || parts.iter().any(|p| p.is_empty() || p.contains(' ')) {
            return Err(ColorError::Unrecognised);
        }
        (parts[..3].to_vec(), parts.get(3).copied())
    } else {
        let (left, alpha) = match inner.split_once('/') {
            Some((left, alpha)) => (left, Some(alpha.trim())),
            None => (inner, None),
        };
        let channels: Vec<&str> = left.split_whitespace().collect();
        if channels.len() != 3 || alpha.is_some_and(|a| a.is_empty() || a.contains(' ')) {
            return Err(ColorError::Unrecognised);
        }
        (channels, alpha)
    };
    let mut rgb = [0.; 3];
    for (slot, token) in rgb.iter_mut().zip(&channels) {
        let (value, percent) = number(token, "").ok_or(ColorError::Unrecognised)?;
        let (value, max) = if percent {
            (value, 100.)
        } else {
            (value, 255.)
        };
        if !(0. ..=max).contains(&value) {
            return Err(ColorError::RgbChannel);
        }
        *slot = value / max;
    }
    let alpha = alpha.map_or(Ok(1.), alpha_of)?;
    Ok(ParsedColor {
        color: rgba_of(rgb[0], rgb[1], rgb[2], alpha),
        format: ColorFormat::Rgb,
        oklch: None,
    })
}

fn parse_oklch(inner: &str) -> Result<ParsedColor, ColorError> {
    if inner.contains(',') {
        return Err(ColorError::Unrecognised);
    }
    let (left, alpha) = match inner.split_once('/') {
        Some((left, alpha)) => (left, Some(alpha.trim())),
        None => (inner, None),
    };
    let parts: Vec<&str> = left.split_whitespace().collect();
    if parts.len() != 3 || alpha.is_some_and(|a| a.is_empty() || a.contains(' ')) {
        return Err(ColorError::Unrecognised);
    }
    let (l, l_percent) = number(parts[0], "").ok_or(ColorError::Unrecognised)?;
    let (c, c_percent) = number(parts[1], "").ok_or(ColorError::Unrecognised)?;
    let (h, h_percent) = number(parts[2], "deg").ok_or(ColorError::Unrecognised)?;
    if h_percent {
        return Err(ColorError::Unrecognised);
    }
    let lightness = if l_percent { l / 100. } else { l };
    if !(0. ..=1.).contains(&lightness) {
        return Err(ColorError::OklchLightness);
    }
    // As a percentage, 100% of chroma is 0.4 (CSS Color 4, and the core).
    let chroma = if c_percent { c / 100. * 0.4 } else { c };
    if !(0. ..=f64::from(OKLCH_MAX_CHROMA)).contains(&chroma) {
        return Err(ColorError::OklchChroma);
    }
    let alpha = alpha.map_or(Ok(1.), alpha_of)?;
    let oklch = Oklch::new(lightness as f32, chroma as f32, h.rem_euclid(360.) as f32);
    let mut color = oklch.to_rgba();
    color.a = alpha as f32;
    Ok(ParsedColor {
        color,
        format: ColorFormat::Oklch,
        oklch: Some(oklch),
    })
}

/// Reads a color value: `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `rgb()`/`rgba()` (commas or
/// spaces, channels from 0 to 255 or as a percentage, alpha from 0 to 1 or as a percentage),
/// `oklch()` (`L%` or 0–1, chroma up to 0.5, hue in degrees, `/ alpha`) and `transparent`. Strict:
/// it is what the registry accepts for a parameter of type `color`.
pub fn parse_color(text: &str) -> Result<ParsedColor, ColorError> {
    let value = text.trim();
    if value.is_empty() {
        return Err(ColorError::Empty);
    }
    if let Some(digits) = value.strip_prefix('#') {
        return parse_hex_digits(digits);
    }
    let lower = value.to_ascii_lowercase();
    if lower == "transparent" {
        return Ok(ParsedColor {
            color: Rgba::default(),
            format: ColorFormat::Hex,
            oklch: None,
        });
    }
    let Some((name, rest)) = lower.split_once('(') else {
        return Err(ColorError::Unrecognised);
    };
    let Some(inner) = rest.strip_suffix(')') else {
        return Err(ColorError::Unrecognised);
    };
    match name.trim() {
        "rgb" | "rgba" => parse_rgb(inner),
        "oklch" => parse_oklch(inner),
        _ => Err(ColorError::Unrecognised),
    }
}

/// Like [`parse_color`] for keyboard input: the `#` of a hexadecimal is optional.
pub fn parse_color_input(text: &str) -> Result<ParsedColor, ColorError> {
    let value = text.trim();
    if !value.is_empty()
        && !value.starts_with('#')
        && value.chars().all(|c| c.is_ascii_hexdigit())
        && matches!(value.len(), 3 | 4 | 6 | 8)
    {
        return parse_hex_digits(value);
    }
    parse_color(text)
}

/// The color of a value, whatever its notation (`None` if it is not one).
pub fn color_of(text: &str) -> Option<Rgba> {
    parse_color(text).ok().map(|parsed| parsed.color)
}

/// The notation of a color value (`None` if it is not one).
pub fn format_of(text: &str) -> Option<ColorFormat> {
    parse_color(text).ok().map(|parsed| parsed.format)
}

/// Useful decimals: `toFixed` then trailing zeros removed (`decimal` of `color.js`).
fn decimal(value: f64, digits: usize) -> String {
    let text = format!("{value:.digits$}");
    let text = if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text
    };
    if text == "-0" { "0".to_owned() } else { text }
}

fn byte(channel: f32) -> u8 {
    (channel.clamp(0., 1.) * 255.).round() as u8
}

/// Opacity threshold below which the alpha is written (above it, the color is written opaque).
const ALPHA_EPSILON: f32 = 0.9995;

/// `oklch(L% C H)` or `oklch(L% C H / a)` of a triplet.
pub fn serialize_oklch(color: Oklch, alpha: f32) -> String {
    let body = format!(
        "{}% {} {}",
        decimal(f64::from(color.l) * 100., 2),
        decimal(f64::from(color.c), 4),
        decimal(f64::from(color.h), 2)
    );
    if alpha < ALPHA_EPSILON {
        format!("oklch({body} / {})", decimal(f64::from(alpha), 3))
    } else {
        format!("oklch({body})")
    }
}

/// Writes a color in a notation.
pub fn serialize_color(color: Rgba, format: ColorFormat) -> String {
    match format {
        ColorFormat::Hex => {
            let mut text = format_hex(color);
            if color.a < ALPHA_EPSILON {
                text.push_str(&format!("{:02x}", byte(color.a)));
            }
            text
        }
        ColorFormat::Rgb => {
            let (r, g, b) = (byte(color.r), byte(color.g), byte(color.b));
            if color.a < ALPHA_EPSILON {
                format!("rgba({r}, {g}, {b}, {})", decimal(f64::from(color.a), 3))
            } else {
                format!("rgb({r}, {g}, {b})")
            }
        }
        ColorFormat::Oklch => serialize_oklch(Oklch::from_rgba(color), color.a),
    }
}

/// Writes `color` in the notation of `original` (`#rrggbbaa` if `original` is not a
/// readable color): what an editor must write when the user changes a color written
/// in a certain way.
pub fn write_like(original: &str, color: Rgba) -> String {
    serialize_color(color, format_of(original).unwrap_or_default())
}

/// Checkerboard behind a translucent color: the dark cells of a `width` × `height` area
/// (the top-left cell is light). Origin and sizes in pixels; edge cells clipped.
pub fn checker_cells(width: f32, height: f32, cell: f32) -> Vec<(f32, f32, f32, f32)> {
    let mut cells = Vec::new();
    if width <= 0. || height <= 0. || cell <= 0. {
        return cells;
    }
    let (columns, rows) = (
        (width / cell).ceil() as usize,
        (height / cell).ceil() as usize,
    );
    for row in 0..rows {
        for column in 0..columns {
            if (row + column) % 2 == 1 {
                let (x, y) = (column as f32 * cell, row as f32 * cell);
                cells.push((x, y, cell.min(width - x), cell.min(height - y)));
            }
        }
    }
    cells
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokens::hex;

    fn close(a: Rgba, b: Rgba) -> bool {
        (a.r - b.r).abs() < 0.01 && (a.g - b.g).abs() < 0.01 && (a.b - b.b).abs() < 0.01
    }

    #[test]
    fn rgb_hsv_round_trip_on_the_palette() {
        for value in [
            0xb853ca, 0x47c78a, 0xe8b34b, 0x4cc2ff, 0xffffff, 0x000000, 0x808080, 0xff0000,
        ] {
            let rgb = hex(value);
            assert!(close(Hsv::from_rgba(rgb).to_rgba(), rgb), "{value:06x}");
        }
    }

    #[test]
    fn primaries_have_the_expected_hue() {
        assert_eq!(Hsv::from_rgba(hex(0xff0000)).h, 0.);
        assert!((Hsv::from_rgba(hex(0x00ff00)).h - 120.).abs() < 0.01);
        assert!((Hsv::from_rgba(hex(0x0000ff)).h - 240.).abs() < 0.01);
        let grey = Hsv::from_rgba(hex(0x808080));
        assert_eq!((grey.h, grey.s), (0., 0.));
    }

    #[test]
    fn hue_survives_a_grey_selection() {
        let colour = Hsv::new(200., 0.6, 0.8);
        let grey = colour.with_square_position(0., 0.2);
        assert_eq!(
            grey.h, 200.,
            "the hue is kept when the saturation drops to 0"
        );
        assert_eq!(grey.s, 0.);
    }

    #[test]
    fn square_position_maps_saturation_and_inverted_value() {
        let c = Hsv::new(10., 0.25, 0.75);
        assert_eq!(c.square_position(), (0.25, 0.25));
        assert_eq!(c.with_square_position(1., 1.), Hsv::new(10., 1., 0.));
        assert_eq!(
            c.with_square_position(2., -1.),
            Hsv::new(10., 1., 1.),
            "clamped"
        );
    }

    #[test]
    fn keys_move_square_and_hue_and_stop_at_edges() {
        let c = Hsv::new(100., 0.5, 0.5);
        assert!((c.square_key("right", false).unwrap().s - 0.51).abs() < 1e-6);
        assert!((c.square_key("up", true).unwrap().v - 0.6).abs() < 1e-6);
        assert_eq!(Hsv::new(0., 1., 1.).square_key("right", false), None);
        assert_eq!(c.hue_key("right", false).unwrap().h, 101.);
        assert_eq!(c.hue_key("left", true).unwrap().h, 85.);
        assert_eq!(
            Hsv::new(0., 1., 1.).hue_key("left", false).unwrap().h,
            359.,
            "the hue wraps around"
        );
        assert_eq!(c.hue_key("x", false), None);
    }

    #[test]
    fn hex_input_accepts_three_and_six_digits() {
        assert_eq!(display(parse_input("#B853CA").unwrap()), "#b853ca");
        assert_eq!(display(parse_input("fa0").unwrap()), "#ffaa00");
        assert!(parse_input("#12").is_none());
        assert!(parse_input("#1234").is_none());
        assert!(parse_input("zzzzzz").is_none());
    }

    #[test]
    fn hex_editing_limits_to_six_digits_and_one_hash() {
        assert_eq!(edit_hex(None, "#b853ca", "a", Some("a")), Some("a".into()));
        assert_eq!(
            edit_hex(Some("#b853c"), "", "a", Some("a")),
            Some("#b853ca".into())
        );
        assert_eq!(edit_hex(Some("#b853ca"), "", "1", Some("1")), None);
        assert_eq!(edit_hex(Some("ab"), "", "#", Some("#")), None);
        assert_eq!(edit_hex(None, "x", "#", Some("#")), Some("#".into()));
        assert_eq!(edit_hex(None, "x", "g", Some("g")), None);
        assert_eq!(
            edit_hex(Some("#ab"), "", "backspace", None),
            Some("#a".into())
        );
    }

    // ── Formats, alpha and OKLCH (oracle: assets/shared/color.test.js) ──────────────────────

    fn convert(value: &str, format: ColorFormat) -> String {
        serialize_color(parse_color(value).unwrap().color, format)
    }

    #[test]
    fn converts_between_hex_rgba_and_oklch() {
        // color.test.js : « color runtime converts between HEX, RGBA and OKLCH ».
        assert_eq!(convert("#b853ca", ColorFormat::Hex), "#b853ca");
        assert_eq!(convert("#b853ca80", ColorFormat::Hex), "#b853ca80");
        assert_eq!(
            convert("rgba(184, 83, 202, 0.5)", ColorFormat::Rgb),
            "rgba(184, 83, 202, 0.5)"
        );
        assert!(convert("#b853ca", ColorFormat::Oklch).starts_with("oklch("));
        assert!(convert("oklch(65% 0.2 310 / 0.4)", ColorFormat::Rgb).ends_with(", 0.4)"));
    }

    #[test]
    fn rejects_what_the_constrained_editor_grammar_rejects() {
        // color.test.js : « rejects values outside the constrained editor grammar ».
        assert_eq!(parse_color("red"), Err(ColorError::Unrecognised));
        assert_eq!(
            parse_color("rgba(256, 0, 0, 1)"),
            Err(ColorError::RgbChannel)
        );
        assert_eq!(
            parse_color("oklch(101% 0.2 10)"),
            Err(ColorError::OklchLightness)
        );
        assert_eq!(
            parse_color("oklch(60% 0.7 10)"),
            Err(ColorError::OklchChroma)
        );
        assert_eq!(parse_color(""), Err(ColorError::Empty));
        assert_eq!(parse_color("rgba(1, 2, 3, 1.5)"), Err(ColorError::Alpha));
        assert_eq!(parse_color("#12"), Err(ColorError::HexLength));
        assert_eq!(parse_color("#12345"), Err(ColorError::HexLength));
        assert_eq!(parse_color("#zzzzzz"), Err(ColorError::Unrecognised));
        assert_eq!(parse_color("rgb(1 2)"), Err(ColorError::Unrecognised));
        assert_eq!(parse_color("rgb(1, 2, 3"), Err(ColorError::Unrecognised));
        assert_eq!(parse_color("rgb(1, 2 3)"), Err(ColorError::Unrecognised));
        assert_eq!(
            parse_color("oklch(60%, 0.2, 10)"),
            Err(ColorError::Unrecognised)
        );
        assert_eq!(
            parse_color("hsl(10 20% 30%)"),
            Err(ColorError::Unrecognised)
        );
        assert_eq!(parse_color("var(--x)"), Err(ColorError::Unrecognised));
        assert_eq!(parse_color("rgb(1e2, 0, 0)"), Err(ColorError::Unrecognised));
    }

    #[test]
    fn every_hex_notation_is_read() {
        let short = parse_color("#fa0").unwrap();
        assert_eq!(serialize_color(short.color, ColorFormat::Hex), "#ffaa00");
        let short_alpha = parse_color("#fa08").unwrap();
        assert_eq!(
            serialize_color(short_alpha.color, ColorFormat::Hex),
            "#ffaa0088"
        );
        let long = parse_color("#B853CA80").unwrap();
        assert_eq!(long.format, ColorFormat::Hex);
        assert!((long.color.a - 128. / 255.).abs() < 1e-6);
        // The `#` is optional in input, not in a value.
        assert!(parse_color("b853ca").is_err());
        assert_eq!(
            parse_color_input("b853ca").unwrap().color,
            parse_color("#b853ca").unwrap().color
        );
        assert_eq!(
            parse_color_input("abcd").unwrap().color,
            parse_color("#abcd").unwrap().color
        );
        assert!(parse_color_input("12").is_err());
        assert!(parse_color_input("red").is_err());
    }

    #[test]
    fn rgb_accepts_commas_spaces_percentages_and_slash_alpha() {
        let reference = parse_color("rgb(184, 83, 202)").unwrap().color;
        for text in [
            "rgb(184 83 202)",
            "RGB( 184 , 83 , 202 )",
            "rgba(184, 83, 202, 1)",
            "rgb(184 83 202 / 100%)",
            "rgb(184 83 202 / 1)",
        ] {
            assert_eq!(parse_color(text).unwrap().color, reference, "{text}");
        }
        assert_eq!(
            parse_color("rgb(100% 0% 50%)").unwrap().color,
            Rgba {
                r: 1.,
                g: 0.,
                b: 0.5,
                a: 1.
            }
        );
        let half = parse_color("rgb(0 0 0 / 50%)").unwrap().color;
        assert_eq!(half.a, 0.5);
        assert_eq!(parse_color("rgba(0,0,0,.25)").unwrap().color.a, 0.25);
        assert_eq!(
            parse_color("rgb(1, 2, 3)").unwrap().format,
            ColorFormat::Rgb
        );
    }

    #[test]
    fn oklch_accepts_percent_or_unit_lightness_degrees_and_alpha() {
        let reference = parse_color("oklch(65% 0.2 310)").unwrap();
        assert_eq!(reference.format, ColorFormat::Oklch);
        assert_eq!(reference.oklch, Some(Oklch::new(0.65, 0.2, 310.)));
        for text in [
            "oklch(0.65 0.2 310)",
            "oklch(65% .2 310deg)",
            "OKLCH( 65%  0.2  310 )",
            "oklch(65% 50% 310)",
        ] {
            assert_eq!(parse_color(text).unwrap().color, reference.color, "{text}");
        }
        let translucent = parse_color("oklch(65% 0.2 -50 / 40%)").unwrap();
        assert!((translucent.color.a - 0.4).abs() < 1e-6);
        assert_eq!(
            translucent.oklch.unwrap().h,
            310.,
            "the hue is wrapped into 0–360"
        );
        // 100% of chroma is 0.4: 150% exceeds the 0.5 ceiling.
        assert_eq!(
            parse_color("oklch(65% 150% 10)"),
            Err(ColorError::OklchChroma)
        );
        assert_eq!(
            parse_color("oklch(1.5 0.2 10)"),
            Err(ColorError::OklchLightness)
        );
        assert_eq!(
            parse_color("oklch(50% 0.2 10%)"),
            Err(ColorError::Unrecognised)
        );
    }

    #[test]
    fn oklch_matches_the_css_reference_and_the_core() {
        // The core tests `oklch(62.8% 0.2577 29.23)` ≈ pure red.
        let red = parse_color("oklch(62.8% 0.2577 29.23)").unwrap().color;
        assert_eq!(serialize_color(red, ColorFormat::Hex), "#ff0000");
        let white = Oklch::from_rgba(hex(0xffffff));
        assert!((white.l - 1.).abs() < 1e-3 && white.c < 1e-3);
        let black = Oklch::from_rgba(hex(0x000000));
        assert!(black.l.abs() < 1e-6);
    }

    #[test]
    fn rgb_oklch_round_trip_on_the_palette() {
        for value in [
            0xb853ca, 0x47c78a, 0xe8b34b, 0x4cc2ff, 0xffffff, 0x000000, 0x808080, 0xff0000,
            0x00ff00, 0x0000ff, 0x5361ca,
        ] {
            let rgb = hex(value);
            let back = Oklch::from_rgba(rgb).to_rgba();
            assert_eq!(format_hex(back), format_hex(rgb), "{value:06x}");
            // Through the `oklch()` text: 4 decimals of chroma, 2 of hue, at most one level of
            // difference.
            let text = serialize_color(rgb, ColorFormat::Oklch);
            let reread = parse_color(&text).unwrap().color;
            for (a, b) in [(rgb.r, reread.r), (rgb.g, reread.g), (rgb.b, reread.b)] {
                assert!((a - b).abs() <= 1.01 / 255., "{value:06x} via {text}");
            }
        }
    }

    #[test]
    fn out_of_gamut_oklch_is_brought_back_by_reducing_chroma() {
        let wild = Oklch::new(0.6, 0.45, 150.);
        let mapped = wild.gamut_mapped();
        assert!(mapped.c < wild.c && mapped.l == wild.l && mapped.h == wild.h);
        let rgb = mapped.to_rgba();
        assert!([rgb.r, rgb.g, rgb.b].iter().all(|v| (0. ..=1.).contains(v)));
        // Within the gamut, nothing moves.
        let tame = Oklch::new(0.65, 0.1, 310.);
        assert_eq!(tame.gamut_mapped(), tame);
    }

    #[test]
    fn alpha_is_written_only_when_translucent_and_in_the_original_notation() {
        let color = Rgba {
            a: 0.5,
            ..parse_color("#b853ca").unwrap().color
        };
        assert_eq!(serialize_color(color, ColorFormat::Hex), "#b853ca80");
        assert_eq!(
            serialize_color(color, ColorFormat::Rgb),
            "rgba(184, 83, 202, 0.5)"
        );
        assert!(serialize_color(color, ColorFormat::Oklch).ends_with(" / 0.5)"));
        let opaque = Rgba { a: 0.9996, ..color };
        assert_eq!(serialize_color(opaque, ColorFormat::Hex), "#b853ca");
        assert_eq!(
            serialize_color(opaque, ColorFormat::Rgb),
            "rgb(184, 83, 202)"
        );
        assert!(!serialize_color(opaque, ColorFormat::Oklch).contains('/'));
        // `write_like` follows the notation of the original value; otherwise `#rrggbbaa`.
        assert_eq!(write_like("rgb(1, 2, 3)", color), "rgba(184, 83, 202, 0.5)");
        assert_eq!(write_like("rgba(1 2 3 / 1)", opaque), "rgb(184, 83, 202)");
        assert!(write_like("oklch(60% 0.2 300)", opaque).starts_with("oklch("));
        assert_eq!(write_like("#abc", color), "#b853ca80");
        assert_eq!(write_like("var(--x)", color), "#b853ca80");
        assert_eq!(write_like("", color), "#b853ca80");
    }

    #[test]
    fn hex_alpha_round_trips_for_every_byte() {
        for alpha in 0..=255u32 {
            let text = format!("#336699{alpha:02x}");
            let parsed = parse_color(&text).unwrap();
            let written = serialize_color(parsed.color, ColorFormat::Hex);
            // The last two digits disappear when the alpha is opaque.
            let expected = if alpha == 255 {
                "#336699".to_owned()
            } else {
                text.clone()
            };
            assert_eq!(written, expected, "{text}");
        }
    }

    #[test]
    fn rgba_alpha_rounds_to_three_decimals() {
        let text = serialize_color(parse_color("#00000080").unwrap().color, ColorFormat::Rgb);
        assert_eq!(text, "rgba(0, 0, 0, 0.502)");
        let again = parse_color(&text).unwrap().color;
        assert_eq!(serialize_color(again, ColorFormat::Hex), "#00000080");
        assert_eq!(decimal(100., 2), "100");
        assert_eq!(decimal(0., 2), "0");
        assert_eq!(decimal(-0.001, 2), "0");
        assert_eq!(decimal(0.12345, 4), "0.1235");
        assert_eq!(decimal(310.5, 2), "310.5");
    }

    #[test]
    fn oklch_text_round_trips_without_drift() {
        let parsed = parse_color("oklch(65% 0.2 310 / 0.4)").unwrap();
        let o = parsed.oklch.unwrap();
        assert_eq!(
            serialize_oklch(o, parsed.color.a),
            "oklch(65% 0.2 310 / 0.4)"
        );
        assert_eq!(
            serialize_oklch(Oklch::new(0.5, 0., 0.), 1.),
            "oklch(50% 0 0)"
        );
    }

    #[test]
    fn transparent_is_read_and_written_as_hex() {
        let parsed = parse_color(" Transparent ").unwrap();
        assert_eq!(serialize_color(parsed.color, ColorFormat::Hex), "#00000000");
        assert_eq!(parsed.format, ColorFormat::Hex);
    }

    #[test]
    fn alpha_keys_step_by_percent_and_land_on_whole_percents() {
        assert_eq!(alpha_percent(0.502), 50);
        assert_eq!(alpha_key(0.502, "left", false), Some(0.49));
        assert_eq!(alpha_key(0.5, "right", true), Some(0.6));
        assert_eq!(alpha_key(0.5, "home", false), Some(0.));
        assert_eq!(alpha_key(0.5, "end", false), Some(1.));
        assert_eq!(alpha_key(1., "right", false), None);
        assert_eq!(alpha_key(0., "down", true), None);
        assert_eq!(alpha_key(0.04, "left", true), Some(0.));
        assert_eq!(alpha_key(0.5, "a", false), None);
    }

    #[test]
    fn oklch_plane_and_hue_keys_follow_the_former_settings_steps() {
        let c = Oklch::new(0.5, 0.2, 100.);
        let (x, y) = c.plane_position();
        assert!((x - 0.4).abs() < 1e-6 && (y - 0.5).abs() < 1e-6);
        let moved = c.with_plane_position(1., 0.);
        assert_eq!((moved.l, moved.c), (1., 0.5));
        assert!((c.plane_key("right", false).unwrap().c - 0.21).abs() < 1e-6);
        assert!((c.plane_key("up", true).unwrap().l - 0.55).abs() < 1e-6);
        assert_eq!(Oklch::new(1., 0., 0.).plane_key("up", false), None);
        assert_eq!(c.hue_key("right", true).unwrap().h, 115.);
        assert_eq!(
            Oklch::new(0.5, 0.2, 0.).hue_key("left", false).unwrap().h,
            359.
        );
        assert_eq!(c.hue_key("x", false), None);
    }

    #[test]
    fn hue_is_kept_through_grey_in_both_models() {
        let hsv = Hsv::new(200., 0.6, 0.8);
        assert_eq!(Hsv::from_rgba_keeping_hue(hex(0x808080), hsv).h, 200.);
        let lch = Oklch::new(0.6, 0.15, 250.);
        assert_eq!(Oklch::from_rgba_keeping_hue(hex(0x808080), lch).h, 250.);
        // A saturated color imposes its own hue.
        assert!((Hsv::from_rgba_keeping_hue(hex(0x00ff00), hsv).h - 120.).abs() < 0.01);
    }

    #[test]
    fn checkerboard_alternates_and_clips_the_edge() {
        let cells = checker_cells(20., 10., 8.);
        // 3 columns x 2 rows: dark ones at (1,0), (0,1) and (2,1).
        assert_eq!(
            cells,
            vec![(8., 0., 8., 8.), (0., 8., 8., 2.), (16., 8., 4., 2.)]
        );
        assert!(checker_cells(0., 10., 8.).is_empty());
    }
}
