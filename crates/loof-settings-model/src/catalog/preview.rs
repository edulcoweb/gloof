//! What the square preview of a Theme row draws, and the trait line under its name.
//!
//! The miniature of the Library is not a picture painted by hand: it is projected from the Theme's
//! own tokens, resolved the way the shell resolves them (the Theme's value, else the registry
//! default, following `{…}` aliases). [`ThemePreview::of_values`] reads the few dozen tokens the
//! miniature needs — shell background, Bar, Flyout and Dock — and [`theme_traits`] words what they
//! say ("Glass · Rounded · Full-width Dock"). The same words describe the preview to assistive
//! technology and make the search find "glass" or "square".
//!
//! A layer is drawn on the **active base** with the layer applied; [`LayerReach`] says which parts of
//! the miniature it touches, so the view can dim the rest, and [`layer_changes`] words it
//! ("Changes Dock frame · 1 setting").
//!
//! Everything here is pure and tested without a window. Scale factors from tokens to the 80 px
//! square live in the view (`library/mini.rs`), next to the drawing.

use crate::engine::{Values, effective_value_of};
use crate::registry::Registry;

use loof_style::color_alpha::{AlphaPart, parse_color_alpha};

use super::colors::{FALLBACK as COLORS, parse_hex_alpha};

/// The side of the square preview of a row, the same in the three libraries (Themes, Effects,
/// Modules): decided by the owner on 2026-10-21.
pub const LIBRARY_PREVIEW: f32 = 80.;

/// Token ids the miniature reads.
pub mod ids {
    pub const BG: &str = "palette.plane.bg";
    pub const SURFACE: &str = "palette.plane.surface";
    pub const RAISED: &str = "palette.plane.raised";
    pub const OVERLAY: &str = "palette.plane.overlay";
    pub const BORDER: &str = "palette.border.default";
    pub const TEXT: &str = "palette.text.default";
    pub const MUTED: &str = "palette.text.muted";
    pub const STRONG: &str = "palette.text.strong";
    pub const PRIMARY: &str = "palette.primary.500";
    /// The four status colors, in the order of [`super::Status`].
    pub const STATUS: [&str; 4] = [
        "palette.feedback.ok",
        "palette.feedback.warn",
        "palette.feedback.danger",
        "palette.feedback.info",
    ];
    pub const RADIUS: &str = "shape.radius";
    pub const RADIUS_SM: &str = "shape.radius-sm";
    pub const MATERIAL_OPACITY: &str = "material.opacity";
    pub const SHELL_COLOR: &str = "shell.background.color";
    pub const MATERIAL_BLUR: &str = "material.blur";
    pub const SHADOW: &str = "material.shadow-opacity";
    pub const BAR_COLOR: &str = "bar.background.color";
    pub const BAR_BLUR: &str = "bar.background.blur-radius";
    pub const CHIPS: &str = "modules.common.chip.enabled";
    pub const CHIPS_COLOR: &str = "modules.common.chip.background.color";
    pub const FLYOUT_COLOR: &str = "surfaces.flyout.background.color";
    pub const FLYOUT_BLUR: &str = "surfaces.flyout.background.blur-radius";
    pub const FLYOUT_RADIUS: &str = "surfaces.flyout.frame.radius";
    /// The miniature draws one border width: the top side stands for the four.
    pub const FLYOUT_BORDER: &str = "surfaces.flyout.frame.border.width.top";
    pub const FLYOUT_BORDER_COLOR: &str = "surfaces.flyout.frame.border.color";
    pub const DOCK_COLOR: &str = "dock.background.color";
    pub const DOCK_BLUR: &str = "dock.background.blur-radius";
    /// The miniature draws one radius and one border width: the top left corner and the top side stand
    /// for the four.
    pub const DOCK_RADIUS: &str = "dock.frame.radius.top-left";
    pub const DOCK_BORDER: &str = "dock.frame.border.width.top";
    pub const DOCK_BORDER_COLOR: &str = "dock.frame.border.color";
    pub const DOCK_SHADOW_COLOR: &str = "dock.frame.shadow.color";
    pub const DOCK_EXTENT: &str = "dock.frame.extent";
    pub const DOCK_PAD_TOP: &str = "dock.frame.padding.top";
    pub const DOCK_PAD_LEFT: &str = "dock.frame.padding.left";
    pub const ICON_SIZE: &str = "dock.items.icon-size";
    pub const ICON_GAP: &str = "dock.items.gap";
    pub const SATURATION: &str = "dock.modules.applications.icons.saturation";
    pub const BRIGHTNESS: &str = "dock.modules.applications.icons.brightness";
    pub const FOCUS_WIDTH: &str = "dock.modules.applications.indicators.focus.width";
    pub const FOCUS_HEIGHT: &str = "dock.modules.applications.indicators.focus.height";
    pub const FOCUS_RADIUS: &str = "dock.modules.applications.indicators.focus.radius";
}

/// The registry defaults of gloof (`crates/loof-registry/registry/*.toml`), used when a token is
/// missing from both the Theme and the registry received (a test registry), or when its value is
/// not a plain literal (`color-mix(…)`, `var(…)`).
///
/// The four colours that `colors::FALLBACK` already holds (the miniature's palette of last resort)
/// come from it, so that there is one source for them; the others exist only here.
mod fallback {
    use super::COLORS;

    pub const BG: u32 = COLORS.bg;
    pub const SURFACE: u32 = COLORS.surface;
    pub const RAISED: u32 = 0x14161c;
    pub const OVERLAY: u32 = 0x1a1d24;
    pub const BORDER: u32 = 0x2e313c;
    pub const TEXT: u32 = COLORS.text;
    pub const MUTED: u32 = 0x8a8f9e;
    pub const STRONG: u32 = 0xeceef2;
    pub const PRIMARY: u32 = COLORS.accent;
    /// gloof's own status colors: OK, Warning, Error, Info.
    pub const STATUS: [u32; 4] = [0x47c78a, 0xe8b34b, 0xe5636b, COLORS.info];
}

/// The four status colors of a Theme (OK, Warning, Error, Info): the dots of its card.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Status {
    pub ok: u32,
    pub warn: u32,
    pub danger: u32,
    pub info: u32,
}

impl Status {
    /// In the order the card shows them.
    pub fn colors(&self) -> [u32; 4] {
        [self.ok, self.warn, self.danger, self.info]
    }
}

/// The Bar of the miniature.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BarPreview {
    pub color: u32,
    /// The alpha the tint is drawn at: the alpha of its colour.
    pub opacity: f32,
    pub blur: f32,
    /// Module chips: the modules sit in pills of `chip_color`.
    pub chips: bool,
    pub chip_color: u32,
}

/// The Flyout (a raised surface) of the miniature.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlyoutPreview {
    pub color: u32,
    pub opacity: f32,
    pub blur: f32,
    pub radius: f32,
    pub border_width: f32,
    pub border_color: u32,
    /// The alpha of the border colour (a popup border has no opacity of its own). A popup
    /// draws no shadow: the window follows its frame.
    pub border_opacity: f32,
}

/// The Dock of the miniature.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DockPreview {
    pub color: u32,
    pub opacity: f32,
    pub blur: f32,
    pub radius: f32,
    pub border_width: f32,
    pub border_color: u32,
    /// The alpha of the border colour.
    pub border_opacity: f32,
    /// The alpha of the shadow colour under the frame (black at the shared shadow opacity).
    pub shadow: f32,
    /// `dock.frame.extent = fill`: the Dock spans the whole width.
    pub fill: bool,
    pub icon_size: f32,
    pub gap: f32,
    pub pad_x: f32,
    pub pad_y: f32,
    /// Percentages (100: unchanged).
    pub saturation: f32,
    pub brightness: f32,
    pub focus_width: f32,
    pub focus_height: f32,
    pub focus_radius: f32,
}

/// Everything the square preview of a Theme draws, in the Theme's own units (px, 0–1, %).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThemePreview {
    pub bg: u32,
    pub surface: u32,
    pub raised: u32,
    pub overlay: u32,
    pub border: u32,
    pub text: u32,
    pub muted: u32,
    pub strong: u32,
    pub primary: u32,
    pub status: Status,
    pub radius: f32,
    pub radius_sm: f32,
    /// The alpha the Shell tint is drawn at (`shell.background.color`, whose default follows
    /// `material.opacity`): the glass level of the Theme.
    pub material_opacity: f32,
    pub material_blur: f32,
    pub bar: BarPreview,
    pub flyout: FlyoutPreview,
    pub dock: DockPreview,
}

/// Reads tokens through the registry: the value of the Theme, else the default, aliases followed.
struct Reader<'a> {
    values: &'a Values,
    registry: &'a Registry,
}

impl Reader<'_> {
    fn raw(&self, id: &str) -> Option<String> {
        effective_value_of(self.registry, self.values, id)
            .ok()
            .or_else(|| self.values.get(id).cloned())
    }

    fn color(&self, id: &str, fallback: u32) -> u32 {
        self.rgba_of(id).map_or(fallback, |(rgb, _)| rgb)
    }

    /// The colour `id` and the alpha it carries, as the shell reads it: a hex colour with
    /// its alpha byte, `rgb()`/`rgba()`, a reference, or the "token · alpha" form
    /// (`color-mix(in srgb, {palette.primary.500} calc({material.border.opacity} * 100%),
    /// transparent)`) whose base is read the same way and whose alpha is a percentage or an opacity
    /// of the Theme. `None` for anything else (a keyword, an expression).
    fn rgba_of(&self, id: &str) -> Option<(u32, f32)> {
        self.raw(id).and_then(|value| self.rgba_text(&value, 0))
    }

    fn rgba_text(&self, text: &str, depth: usize) -> Option<(u32, f32)> {
        let text = text.trim();
        if let Some(found) = parse_hex_alpha(text).or_else(|| parse_rgb_function(text)) {
            return Some(found);
        }
        if depth >= 6 {
            return None;
        }
        if let Some(reference) = text
            .strip_prefix('{')
            .and_then(|rest| rest.strip_suffix('}'))
        {
            return self.rgba_of(reference);
        }
        let (base, alpha) = parse_color_alpha(text)?;
        let (rgb, own) = self.rgba_text(&base, depth + 1)?;
        let factor = match alpha {
            AlphaPart::Fixed(fixed) => fixed,
            AlphaPart::Linked(id) => self.number(&id, 1.).clamp(0., 1.),
        };
        Some((rgb, (own * factor).clamp(0., 1.)))
    }

    /// The alpha of the colour `id` (`fallback` when it cannot be read).
    fn alpha_or(&self, id: &str, fallback: f32) -> f32 {
        self.rgba_of(id).map_or(fallback, |(_, alpha)| alpha)
    }

    fn number(&self, id: &str, fallback: f32) -> f32 {
        self.raw(id)
            .and_then(|value| parse_number(&value))
            .unwrap_or(fallback)
    }

    fn flag(&self, id: &str) -> bool {
        self.raw(id)
            .is_some_and(|value| matches!(value.trim(), "1" | "true" | "on" | "yes"))
    }
}

/// `rgb(r, g, b)`, `rgba(r, g, b, a)` and the space syntax `rgb(r g b / a)` with numeric channels
/// (`0..=255`) and an alpha as a number or a percentage.
fn parse_rgb_function(text: &str) -> Option<(u32, f32)> {
    let lower = text.trim().to_ascii_lowercase();
    let inner = lower
        .strip_prefix("rgba(")
        .or_else(|| lower.strip_prefix("rgb("))?
        .strip_suffix(')')?;
    let parts: Vec<&str> = inner
        .split(|c: char| c == ',' || c == '/' || c.is_whitespace())
        .filter(|part| !part.is_empty())
        .collect();
    let channel = |part: &str| -> Option<u32> {
        let value: f32 = part.parse().ok()?;
        Some(value.round().clamp(0., 255.) as u32)
    };
    let (rgb, alpha) = match parts.as_slice() {
        [r, g, b] => ((channel(r)?, channel(g)?, channel(b)?), 1.),
        [r, g, b, a] => {
            let alpha = match a.strip_suffix('%') {
                Some(percent) => percent.parse::<f32>().ok()? / 100.,
                None => a.parse::<f32>().ok()?,
            };
            ((channel(r)?, channel(g)?, channel(b)?), alpha.clamp(0., 1.))
        }
        _ => return None,
    };
    Some(((rgb.0 << 16) | (rgb.1 << 8) | rgb.2, alpha))
}

/// `12px`, `.72`, `100`, `0.5%`: the number, unit dropped. Anything else (`unset`, `calc(…)`) is
/// refused.
pub fn parse_number(text: &str) -> Option<f32> {
    let text = text.trim();
    let digits = text
        .strip_suffix("px")
        .or_else(|| text.strip_suffix('%'))
        .unwrap_or(text)
        .trim();
    digits.parse::<f32>().ok().filter(|value| value.is_finite())
}

impl ThemePreview {
    /// The preview of a document whose values are `values` (a base Theme, or the active base with a
    /// layer applied).
    pub fn of_values(values: &Values, registry: &Registry) -> Self {
        let read = Reader { values, registry };
        let bg = read.color(ids::BG, fallback::BG);
        let surface = read.color(ids::SURFACE, fallback::SURFACE);
        let raised = read.color(ids::RAISED, fallback::RAISED);
        let overlay = read.color(ids::OVERLAY, fallback::OVERLAY);
        let border = read.color(ids::BORDER, fallback::BORDER);
        let primary = read.color(ids::PRIMARY, fallback::PRIMARY);
        let radius = read.number(ids::RADIUS, 8.);
        let radius_sm = read.number(ids::RADIUS_SM, 5.);
        let radius_lg = read.number("shape.radius-lg", 20.);
        // The glass level: the alpha the Shell tint is drawn at. Its colour defaults to the plane
        // surface at `material.opacity`; a tint that cannot be read falls back on it.
        let material_opacity = read.alpha_or(
            ids::SHELL_COLOR,
            read.number(ids::MATERIAL_OPACITY, 0.72).clamp(0., 1.),
        );
        let material_blur = read.number(ids::MATERIAL_BLUR, 14.).max(0.);
        let shadow = read.number(ids::SHADOW, 0.48).clamp(0., 1.);
        let material_border = read.number("material.border.width", 1.).max(0.);
        let material_border_opacity = read.number("material.border.opacity", 0.18).clamp(0., 1.);
        Self {
            bg,
            surface,
            raised,
            overlay,
            border,
            text: read.color(ids::TEXT, fallback::TEXT),
            muted: read.color(ids::MUTED, fallback::MUTED),
            strong: read.color(ids::STRONG, fallback::STRONG),
            primary,
            status: {
                let status = |at: usize| read.color(ids::STATUS[at], fallback::STATUS[at]);
                Status {
                    ok: status(0),
                    warn: status(1),
                    danger: status(2),
                    info: status(3),
                }
            },
            radius,
            radius_sm,
            material_opacity,
            material_blur,
            bar: BarPreview {
                color: read.color(ids::BAR_COLOR, surface),
                opacity: read.alpha_or(ids::BAR_COLOR, material_opacity),
                blur: read.number(ids::BAR_BLUR, 1.5).max(0.),
                chips: read.flag(ids::CHIPS),
                chip_color: read.color(ids::CHIPS_COLOR, raised),
            },
            flyout: FlyoutPreview {
                color: read.color(ids::FLYOUT_COLOR, raised),
                opacity: read.alpha_or(ids::FLYOUT_COLOR, material_opacity),
                blur: read.number(ids::FLYOUT_BLUR, material_blur).max(0.),
                radius: read.number(ids::FLYOUT_RADIUS, radius_lg).max(0.),
                border_width: read.number(ids::FLYOUT_BORDER, material_border).max(0.),
                border_color: read.color(ids::FLYOUT_BORDER_COLOR, primary),
                border_opacity: read.alpha_or(ids::FLYOUT_BORDER_COLOR, material_border_opacity),
            },
            dock: DockPreview {
                color: read.color(ids::DOCK_COLOR, surface),
                opacity: read.alpha_or(ids::DOCK_COLOR, material_opacity),
                blur: read.number(ids::DOCK_BLUR, 1.5).max(0.),
                radius: read.number(ids::DOCK_RADIUS, radius_lg).max(0.),
                border_width: read.number(ids::DOCK_BORDER, material_border).max(0.),
                border_color: read.color(ids::DOCK_BORDER_COLOR, primary),
                border_opacity: read.alpha_or(ids::DOCK_BORDER_COLOR, material_border_opacity),
                shadow: read.alpha_or(ids::DOCK_SHADOW_COLOR, shadow),
                fill: read
                    .raw(ids::DOCK_EXTENT)
                    .is_some_and(|extent| extent.trim() == "fill"),
                icon_size: read.number(ids::ICON_SIZE, 32.).max(8.),
                gap: read.number(ids::ICON_GAP, 16.).max(0.),
                pad_x: read.number(ids::DOCK_PAD_LEFT, 12.).max(0.),
                pad_y: read.number(ids::DOCK_PAD_TOP, 4.).max(0.),
                saturation: read.number(ids::SATURATION, 100.).max(0.),
                brightness: read.number(ids::BRIGHTNESS, 100.).max(0.),
                focus_width: read.number(ids::FOCUS_WIDTH, 16.).max(0.),
                focus_height: read.number(ids::FOCUS_HEIGHT, 4.).max(0.),
                focus_radius: read.number(ids::FOCUS_RADIUS, 999.).max(0.),
            },
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Traits
// ---------------------------------------------------------------------------------------------

/// Light or dark, from the luminance of the shell's plane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Dark,
    Light,
}

impl Tone {
    pub fn label(self) -> &'static str {
        match self {
            Self::Dark => "Dark",
            Self::Light => "Light",
        }
    }
}

/// What the tokens of a Theme say about it, in words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeTraits {
    /// The visible trait line, in reading order: material, shape, Dock, then what stands out
    /// ("Glass · Rounded · Floating Dock · Bar chips").
    pub line: Vec<&'static str>,
    pub tone: Tone,
    /// The hue of the accent ("Purple"), or "Gray" for a desaturated one.
    pub accent: &'static str,
}

impl ThemeTraits {
    /// The description of the preview, for assistive technology: the trait line, then the tone and
    /// the accent ("Opaque, Rounded, Floating Dock; dark, purple accent").
    pub fn description(&self) -> String {
        format!(
            "{}; {}, {} accent",
            self.line.join(", "),
            self.tone.label().to_lowercase(),
            self.accent.to_lowercase()
        )
    }

    /// Every word the search looks at.
    pub fn search_terms(&self) -> Vec<&'static str> {
        let mut terms = self.line.clone();
        terms.push(self.tone.label());
        terms.push(self.accent);
        terms
    }
}

/// The trait line of a Theme, derived from the same tokens as its miniature.
///
/// - material: the alpha of the Shell tint (`ThemePreview::material_opacity`: `shell.background.color`,
///   by default the plane surface at `material.opacity`) ≥ 0.95 is
///   **Opaque**, ≥ 0.6 **Translucent**, below **Glass**;
/// - shape: `shape.radius` 0 is **Square**, ≤ 4 px **Sharp**, ≤ 10 px **Rounded**, above **Soft**;
/// - Dock: **Full-width Dock** (`dock.frame.extent = fill`) or **Floating Dock**;
/// - then, when true: **Large icons** (≥ 34 px), **Bar chips**, **Clear Bar** (the Bar tint drawn at
///   an alpha of 0 by its colour).
pub fn theme_traits(preview: &ThemePreview) -> ThemeTraits {
    let material = if preview.material_opacity >= 0.95 {
        "Opaque"
    } else if preview.material_opacity >= 0.6 {
        "Translucent"
    } else {
        "Glass"
    };
    let shape = if preview.radius <= 0. {
        "Square"
    } else if preview.radius <= 4. {
        "Sharp"
    } else if preview.radius <= 10. {
        "Rounded"
    } else {
        "Soft"
    };
    let mut line = vec![
        material,
        shape,
        if preview.dock.fill {
            "Full-width Dock"
        } else {
            "Floating Dock"
        },
    ];
    if preview.dock.icon_size >= 34. {
        line.push("Large icons");
    }
    if preview.bar.chips {
        line.push("Bar chips");
    }
    if preview.bar.opacity <= 0. {
        line.push("Clear Bar");
    }
    ThemeTraits {
        line,
        tone: if relative_luminance(preview.bg) < 0.35 {
            Tone::Dark
        } else {
            Tone::Light
        },
        accent: hue_name(preview.primary),
    }
}

fn channel(value: u32, shift: u32) -> f32 {
    ((value >> shift) & 0xff) as f32 / 255.
}

/// WCAG relative luminance of `0xRRGGBB`.
pub fn relative_luminance(rgb: u32) -> f32 {
    let linear = |c: f32| {
        if c <= 0.039_28 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(channel(rgb, 16))
        + 0.7152 * linear(channel(rgb, 8))
        + 0.0722 * linear(channel(rgb, 0))
}

/// The name of the hue of `0xRRGGBB`: twelve words a person would use, "Gray" when the color has
/// little saturation.
pub fn hue_name(rgb: u32) -> &'static str {
    let (r, g, b) = (channel(rgb, 16), channel(rgb, 8), channel(rgb, 0));
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let lightness = (max + min) / 2.;
    let saturation = if delta == 0. {
        0.
    } else {
        delta / (1. - (2. * lightness - 1.).abs())
    };
    if saturation < 0.18 || delta < 0.08 {
        return "Gray";
    }
    let hue = if max == r {
        60. * (((g - b) / delta).rem_euclid(6.))
    } else if max == g {
        60. * ((b - r) / delta + 2.)
    } else {
        60. * ((r - g) / delta + 4.)
    };
    match hue {
        h if h < 15. => "Red",
        h if h < 45. => "Orange",
        h if h < 70. => "Yellow",
        h if h < 160. => "Green",
        h if h < 195. => "Teal",
        h if h < 255. => "Blue",
        h if h < 295. => "Purple",
        h if h < 345. => "Pink",
        _ => "Red",
    }
}

// ---------------------------------------------------------------------------------------------
// Layers
// ---------------------------------------------------------------------------------------------

/// The parts of the miniature a layer touches. A layer that changes the palette, the shape or the
/// material touches everything.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LayerReach {
    pub background: bool,
    pub bar: bool,
    pub panels: bool,
    pub dock: bool,
    /// The layer changes motion: the miniature shows a motion mark.
    pub motion: bool,
}

impl LayerReach {
    pub fn of(values: &Values) -> Self {
        let mut reach = Self::default();
        for id in values.keys() {
            match id.split('.').next().unwrap_or("") {
                "dock" => reach.dock = true,
                "bar" => reach.bar = true,
                "shell" => reach.background = true,
                "surfaces" | "surface" | "popup" | "popups" => reach.panels = true,
                "palette" | "shape" | "material" => {
                    reach.background = true;
                    reach.bar = true;
                    reach.panels = true;
                    reach.dock = true;
                }
                "modules" => {
                    reach.bar = true;
                    reach.dock = true;
                }
                _ => {}
            }
            if id.split('.').any(|segment| segment.contains("motion")) {
                reach.motion = true;
            }
        }
        reach
    }
}

/// What a layer changes, in words: "Dock frame", "Bar background", "Palette"… in the order of its
/// settings, without repeats. The surface families (`dock`, `bar`, `shell`) are named with their
/// second level, as are `surfaces` and `modules`; the others by their first. Labels come from the registry's nodes, else from the
/// id itself.
pub fn layer_changes(values: &Values, registry: &Registry) -> Vec<String> {
    let label = |id: &str| -> String {
        registry
            .node(id)
            .map(|node| node.label.clone())
            .unwrap_or_else(|| {
                let last = id.rsplit('.').next().unwrap_or(id).replace('-', " ");
                let mut chars = last.chars();
                match chars.next() {
                    Some(first) => first.to_uppercase().chain(chars).collect(),
                    None => String::new(),
                }
            })
    };
    let mut changes: Vec<String> = Vec::new();
    for id in values.keys() {
        let mut segments = id.split('.');
        let first = segments.next().unwrap_or("");
        let second = segments.next();
        let words = match (first, second) {
            ("dock" | "bar" | "shell", Some(second)) => format!(
                "{} {}",
                label(first),
                label(&format!("{first}.{second}")).to_lowercase()
            ),
            ("surfaces" | "modules", Some(second)) => label(&format!("{first}.{second}")),
            ("", _) => continue,
            _ => label(first),
        };
        if !changes.contains(&words) {
            changes.push(words);
        }
    }
    changes
}

/// "Changes Dock frame, Dock items" and "6 settings": the two parts of a layer's trait line. At most
/// three families are named, then "+N".
pub fn layer_trait_line(values: &Values, registry: &Registry) -> Vec<String> {
    let changes = layer_changes(values, registry);
    let mut line = Vec::new();
    if !changes.is_empty() {
        let shown: Vec<&str> = changes.iter().take(3).map(String::as_str).collect();
        let more = changes.len() - shown.len();
        let mut text = format!("Changes {}", shown.join(", "));
        if more > 0 {
            text.push_str(&format!(" +{more}"));
        }
        line.push(text);
    }
    let count = values.len();
    line.push(format!(
        "{count} setting{}",
        if count == 1 { "" } else { "s" }
    ));
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(pairs: &[(&str, &str)]) -> Values {
        pairs
            .iter()
            .map(|(id, value)| ((*id).to_owned(), (*value).to_owned()))
            .collect()
    }

    /// The real registry of gloof, as the core sends it.
    fn registry() -> Registry {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/registry.json");
        Registry::from_json_str(&std::fs::read_to_string(path).expect("fixture")).expect("registry")
    }

    #[test]
    fn the_card_reads_the_four_status_colors_of_the_theme() {
        let registry = registry();
        let shipped = ThemePreview::of_values(&Values::new(), &registry);
        let nord = values(&[
            ("palette.feedback.ok", "#a3be8c"),
            ("palette.feedback.warn", "#ebcb8b"),
            ("palette.feedback.danger", "#bf616a"),
            ("palette.feedback.info", "#81a1c1"),
        ]);
        let preview = ThemePreview::of_values(&nord, &registry);
        assert_eq!(
            preview.status.colors(),
            [0xa3be8c, 0xebcb8b, 0xbf616a, 0x81a1c1]
        );
        // A Theme that writes none takes the registry's, four distinct colors.
        let mut colors = shipped.status.colors().to_vec();
        colors.dedup();
        assert_eq!(colors.len(), 4);
    }

    #[test]
    fn numbers_drop_their_unit_and_refuse_expressions() {
        assert_eq!(parse_number("12px"), Some(12.));
        assert_eq!(parse_number(" .72 "), Some(0.72));
        assert_eq!(parse_number("100%"), Some(100.));
        assert_eq!(parse_number("unset"), None);
        assert_eq!(parse_number("calc({a} + 2px)"), None);
        assert_eq!(parse_number("NaN"), None);
    }

    #[test]
    fn the_preview_follows_aliases_to_the_registry_defaults() {
        let registry = registry();
        let preview = ThemePreview::of_values(&Values::new(), &registry);
        // Registry defaults: Bar and Dock take the shell's color, the plane surface.
        assert_eq!(preview.bg, 0x08090a);
        assert_eq!(preview.bar.color, preview.surface);
        assert_eq!(preview.dock.color, preview.surface);
        assert!(!preview.dock.fill && !preview.bar.chips);
        assert_eq!(preview.dock.icon_size, 32.);

        // A Nord-like document: aliases inside the document are followed too.
        let nord = values(&[
            ("palette.plane.bg", "#2e3440"),
            ("palette.plane.overlay", "#434c5e"),
            ("palette.border.default", "#616e88"),
            ("palette.primary.500", "#5e81ac"),
            ("bar.background.color", "{palette.plane.bg}"),
            ("modules.common.chip.enabled", "1"),
            (
                "modules.common.chip.background.color",
                "{palette.border.default}",
            ),
            ("dock.background.color", "{palette.plane.overlay}"),
            ("dock.frame.radius.top-left", "{shape.radius}"),
            ("material.opacity", "1"),
        ]);
        let preview = ThemePreview::of_values(&nord, &registry);
        assert_eq!(preview.bar.color, 0x2e3440);
        assert!(preview.bar.chips);
        assert_eq!(preview.bar.chip_color, 0x616e88);
        assert_eq!(preview.dock.color, 0x434c5e);
        assert_eq!(preview.dock.radius, preview.radius);
        assert_eq!(preview.bar.opacity, 1.);
        assert_eq!(preview.dock.opacity, 1.);
    }

    /// A tint and a border are drawn at the alpha of their
    /// colour, whatever way the alpha is written: an alpha byte, `rgba()`, a percentage or a link to
    /// an opacity of the Theme. So does the miniature.
    #[test]
    fn the_preview_draws_a_tint_at_the_alpha_of_its_colour() {
        let registry = registry();
        let near = |a: f32, b: f32| (a - b).abs() < 0.002;
        let translucent = values(&[
            ("dock.background.color", "#10203080"),
            ("dock.frame.border.color", "#ffffff80"),
            ("bar.background.color", "#00000040"),
            ("surfaces.flyout.background.color", "#fff8"),
            (
                "surfaces.flyout.frame.border.color",
                "rgba(10, 20, 30, 0.4)",
            ),
        ]);
        let preview = ThemePreview::of_values(&translucent, &registry);
        assert_eq!(preview.dock.color, 0x102030);
        assert!(
            near(preview.dock.opacity, 128. / 255.),
            "{}",
            preview.dock.opacity
        );
        assert!(near(preview.dock.border_opacity, 128. / 255.));
        assert!(near(preview.bar.opacity, 64. / 255.));
        assert!(near(preview.flyout.opacity, 8. / 15.));
        assert_eq!(preview.flyout.border_color, 0x0a141e);
        assert!(near(preview.flyout.border_opacity, 0.4));

        // The token · alpha form: a percentage, and a link to the opacity of the Theme.
        let tokens = values(&[
            ("palette.plane.surface", "#202020"),
            ("palette.primary.500", "#60cdff"),
            ("material.border.opacity", "0.3"),
            (
                "surfaces.flyout.background.color",
                "color-mix(in srgb, {palette.plane.surface} 47%, transparent)",
            ),
            (
                "dock.frame.border.color",
                "color-mix(in srgb, {palette.primary.500} calc({material.border.opacity} * 100%), transparent)",
            ),
        ]);
        let preview = ThemePreview::of_values(&tokens, &registry);
        assert_eq!(preview.flyout.color, 0x202020);
        assert!(
            near(preview.flyout.opacity, 0.47),
            "{}",
            preview.flyout.opacity
        );
        assert_eq!(preview.dock.border_color, 0x60cdff);
        assert!(near(preview.dock.border_opacity, 0.3));

        // The registry defaults say the same: the Shell tint follows `material.opacity`, the borders
        // `material.border.opacity`, the Dock shadow `material.shadow-opacity`.
        let defaults = ThemePreview::of_values(
            &values(&[
                ("material.opacity", "0.5"),
                ("material.border.opacity", "0.25"),
                ("material.shadow-opacity", "0.6"),
            ]),
            &registry,
        );
        assert!(near(defaults.material_opacity, 0.5));
        assert!(near(defaults.bar.opacity, 0.5));
        assert!(near(defaults.dock.opacity, 0.5));
        assert!(near(defaults.flyout.opacity, 0.5));
        assert!(near(defaults.dock.border_opacity, 0.25));
        assert!(near(defaults.flyout.border_opacity, 0.25));
        assert!(near(defaults.dock.shadow, 0.6));

        // A tint drawn on its own does not change the glass level of the Theme; the Shell tint does,
        // and every surface that inherits it follows.
        let opaque = values(&[("dock.background.color", "#10203080")]);
        let preview = ThemePreview::of_values(&opaque, &registry);
        assert!(near(preview.dock.opacity, 128. / 255.));
        assert!(near(preview.material_opacity, 0.72));
        let faded = ThemePreview::of_values(
            &values(&[("shell.background.color", "#20202080")]),
            &registry,
        );
        assert!(
            near(faded.material_opacity, 128. / 255.),
            "{}",
            faded.material_opacity
        );
    }

    #[test]
    fn a_missing_registry_falls_back_to_the_values_then_to_gloof() {
        let empty = Registry::default();
        let preview = ThemePreview::of_values(
            &values(&[
                ("palette.primary.500", "#102030"),
                ("dock.frame.extent", "fill"),
            ]),
            &empty,
        );
        assert_eq!(preview.primary, 0x102030);
        assert!(preview.dock.fill);
        assert_eq!(preview.surface, fallback::SURFACE);
        assert_eq!(preview.material_opacity, 0.72);
    }

    #[test]
    fn traits_word_the_material_the_shape_and_the_dock() {
        let registry = registry();
        let traits = |pairs: &[(&str, &str)]| {
            theme_traits(&ThemePreview::of_values(&values(pairs), &registry))
        };
        let gloof = traits(&[("material.opacity", "0.98"), ("shape.radius-lg", "26px")]);
        assert_eq!(gloof.line, ["Opaque", "Rounded", "Floating Dock"]);
        assert_eq!((gloof.tone, gloof.accent), (Tone::Dark, "Purple"));
        assert_eq!(
            gloof.description(),
            "Opaque, Rounded, Floating Dock; dark, purple accent"
        );

        let glass = traits(&[
            ("material.opacity", "0.35"),
            ("shape.radius", "0px"),
            ("dock.frame.extent", "fill"),
            ("dock.items.icon-size", "36px"),
            ("modules.common.chip.enabled", "1"),
            ("bar.background.color", "#00000000"),
            ("palette.primary.500", "#60cdff"),
        ]);
        assert_eq!(
            glass.line,
            [
                "Glass",
                "Square",
                "Full-width Dock",
                "Large icons",
                "Bar chips",
                "Clear Bar"
            ]
        );
        assert_eq!(glass.accent, "Blue");
        assert!(glass.search_terms().contains(&"Blue"));

        let middle = traits(&[("material.opacity", "0.72"), ("shape.radius", "4px")]);
        assert_eq!(&middle.line[..2], ["Translucent", "Sharp"]);
        let soft = traits(&[("shape.radius", "12px"), ("palette.plane.bg", "#f4f4f6")]);
        assert_eq!((soft.line[1], soft.tone), ("Soft", Tone::Light));
    }

    #[test]
    fn accent_hues_have_plain_names() {
        assert_eq!(hue_name(0xb853ca), "Purple");
        assert_eq!(hue_name(0x5e81ac), "Blue");
        assert_eq!(hue_name(0xa7c080), "Green");
        assert_eq!(hue_name(0xe5636b), "Red");
        assert_eq!(hue_name(0xe8b34b), "Orange");
        assert_eq!(hue_name(0x4cc2c2), "Teal");
        assert_eq!(hue_name(0xd96bb0), "Pink");
        assert_eq!(hue_name(0x585b70), "Gray", "Catppuccin's muted anchor");
        assert_eq!(hue_name(0x808080), "Gray");
    }

    #[test]
    fn a_layer_reaches_what_its_keys_name_and_says_what_it_changes() {
        let registry = registry();
        let wide = values(&[("dock.frame.extent", "fill")]);
        assert_eq!(
            LayerReach::of(&wide),
            LayerReach {
                dock: true,
                ..LayerReach::default()
            }
        );
        assert_eq!(
            layer_trait_line(&wide, &registry),
            ["Changes Dock frame", "1 setting"]
        );

        let compact = values(&[
            ("dock.items.icon-size", "28px"),
            ("dock.items.gap", "8px"),
            ("dock.frame.padding.top", "2px"),
        ]);
        assert_eq!(
            layer_changes(&compact, &registry),
            ["Dock frame", "Dock items"]
        );

        let calm = values(&[
            ("dock.motion.spring", "0.3"),
            ("bar.background.color", "#0b3d3acc"),
            ("shell.background.color", "#0b3d3a"),
        ]);
        let reach = LayerReach::of(&calm);
        assert!(reach.motion && reach.bar && reach.background && reach.dock && !reach.panels);
        assert_eq!(
            layer_trait_line(&calm, &registry),
            [
                "Changes Bar background, Dock motion, Shell background",
                "3 settings"
            ]
        );

        let palette = values(&[("palette.primary.500", "#d4a24c")]);
        let reach = LayerReach::of(&palette);
        assert!(reach.dock && reach.bar && reach.panels && reach.background);
        assert_eq!(layer_changes(&palette, &registry), ["Palette"]);

        // Five families: three named, then the count of the others.
        let many = values(&[
            ("modules.common.chip.enabled", "1"),
            ("dock.items.gap", "4px"),
            ("palette.primary.500", "#fff"),
            ("shape.radius", "2px"),
            ("surfaces.flyout.frame.radius", "4px"),
        ]);
        assert_eq!(
            layer_trait_line(&many, &registry)[0],
            "Changes Dock items, All modules, Palette +2"
        );
        // Without a registry the ids name themselves.
        assert_eq!(
            layer_changes(
                &values(&[("custom.glow-ring.size", "2")]),
                &Registry::default()
            ),
            ["Custom"]
        );
    }
}
