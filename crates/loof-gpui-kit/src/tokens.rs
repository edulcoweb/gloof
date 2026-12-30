//! Single token set of GPUI Settings.
//!
//! The port consolidates `settings.css` and `settings-theme.css` into a single set: the fallback
//! values are those of the `:root` block of `settings-theme.css` (lines 8-55), taken over
//! identically at the head of the validated mockups. The tonal contract of the controls
//! (`--control-*`) is derived from the palette the same way the CSS does it with `color-mix`, so
//! that a different palette (resolved style from the core) rederives everything else.
//!
//! Feeding by the core: build a [`Palette`] (public fields, hex `#rrggbb` via
//! [`Palette::set`]) and a [`Radii`], then [`Tokens::from_palette`]; [`Tokens::install`] sets the
//! result as the application's global set, which widgets read with [`tokens`]. Without an installed
//! set, widgets use [`Tokens::fallback`].
//!
//! ## Tokens the CSS used without defining them
//!
//! - `--text-subtle` (sidebar group labels, Theme rail): never defined, the browser fell
//!   back on the inherited color. Here: [`Colors::text_subtle`], equal to
//!   [`Colors::text_faint`] (this is the mockups' choice).
//! - `--secondary-500` (preview of the Theme and Effect cards): never defined. Here
//!   [`Colors::secondary_500`], derived from `--info` (the palette's only secondary hue).
//! - `--control-bg` (a rule of `settings.css` and one of `settings-theme.css`): never defined.
//!   Here [`Colors::control_bg`], equal to `--control-bg-rest`.

use std::sync::{Arc, OnceLock};

use gpui::{App, BoxShadow, Global, Hsla, Rgba, SharedString, point, px};

/// Opaque 8-bit RGB color, CSS notation `#rrggbb`.
pub const fn hex(rgb: u32) -> Rgba {
    Rgba {
        r: ((rgb >> 16) & 0xff) as f32 / 255.,
        g: ((rgb >> 8) & 0xff) as f32 / 255.,
        b: (rgb & 0xff) as f32 / 255.,
        a: 1.,
    }
}

/// Reads `#rgb`, `#rrggbb` or `#rrggbbaa` (with or without `#`).
pub fn parse_hex(text: &str) -> Option<Rgba> {
    let digits = text.trim().trim_start_matches('#');
    if !digits.is_ascii() {
        return None;
    }
    let pair = |range: std::ops::Range<usize>| u8::from_str_radix(&digits[range], 16).ok();
    let (r, g, b, a) = match digits.len() {
        3 => {
            let nibble = |i: usize| {
                u8::from_str_radix(&digits[i..i + 1], 16)
                    .ok()
                    .map(|n| n * 17)
            };
            (nibble(0)?, nibble(1)?, nibble(2)?, 255)
        }
        6 => (pair(0..2)?, pair(2..4)?, pair(4..6)?, 255),
        8 => (pair(0..2)?, pair(2..4)?, pair(4..6)?, pair(6..8)?),
        _ => return None,
    };
    Some(Rgba {
        r: r as f32 / 255.,
        g: g as f32 / 255.,
        b: b as f32 / 255.,
        a: a as f32 / 255.,
    })
}

/// `#rrggbb` of a color (the alpha is ignored).
pub fn format_hex(color: Rgba) -> String {
    let byte = |channel: f32| (channel.clamp(0., 1.) * 255.).round() as u8;
    format!(
        "#{:02x}{:02x}{:02x}",
        byte(color.r),
        byte(color.g),
        byte(color.b)
    )
}

/// CSS `color-mix(in srgb, a <percent>%, b)`: sRGB interpolation with premultiplied alpha. A
/// transparent `b` therefore gives `a` at `percent`% opacity.
pub fn mix(a: Rgba, percent: f32, b: Rgba) -> Rgba {
    let weight_a = (percent / 100.).clamp(0., 1.);
    let weight_b = 1. - weight_a;
    let alpha = a.a * weight_a + b.a * weight_b;
    if alpha <= 0. {
        return Rgba::default();
    }
    let channel = |ca: f32, cb: f32| (ca * a.a * weight_a + cb * b.a * weight_b) / alpha;
    Rgba {
        r: channel(a.r, b.r),
        g: channel(a.g, b.g),
        b: channel(a.b, b.b),
        a: alpha,
    }
}

/// Same color at the given opacity (`color-mix(in srgb, c N%, transparent)`).
pub fn with_alpha(color: Rgba, alpha: f32) -> Rgba {
    Rgba {
        a: color.a * alpha.clamp(0., 1.),
        ..color
    }
}

/// [`mix`] on [`Hsla`]s (the colors of the derived tokens).
pub fn mix_hsla(a: Hsla, percent: f32, b: Hsla) -> Hsla {
    mix(a.to_rgb(), percent, b.to_rgb()).into()
}

/// [`with_alpha`] on an [`Hsla`].
pub fn alpha_hsla(color: Hsla, alpha: f32) -> Hsla {
    with_alpha(color.to_rgb(), alpha).into()
}

/// Transparent (black, zero alpha) as an [`Hsla`]: neutral target of the mixes.
pub fn transparent() -> Hsla {
    Hsla {
        h: 0.,
        s: 0.,
        l: 0.,
        a: 0.,
    }
}

/// Transparent black: target of the mixes "toward transparent".
pub const TRANSPARENT: Rgba = Rgba {
    r: 0.,
    g: 0.,
    b: 0.,
    a: 0.,
};

// -- Contrast (WCAG 2.x) --------------------------------------------------------------------------
//
// The floor is 4.5:1 for normal text; only 3:1 for large text (>= 24 px, or
// >= 18.66 px bold) and for the non-text elements that carry information: border of a
// control, focus ring, meaningful icon. Disabled controls are exempt. No
// gap tolerated: the audit (`audit.rs`) fails on the slightest look that falls below.

/// Minimum contrast of normal text.
pub const TEXT_CONTRAST: f32 = 4.5;
/// Minimum contrast of large text, control borders, the focus ring and icons.
pub const NON_TEXT_CONTRAST: f32 = 3.0;

/// The floor of a text: 3:1 if it is large (24 px, or 18.66 px and more in bold), otherwise 4.5:1.
pub fn text_contrast_floor(size_px: f32, bold: bool) -> f32 {
    if size_px >= 24. || (bold && size_px >= 18.66) {
        NON_TEXT_CONTRAST
    } else {
        TEXT_CONTRAST
    }
}

fn srgb_channel(value: f32) -> f32 {
    if value <= 0.03928 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

/// WCAG relative luminance of an opaque color.
pub fn luminance(color: Rgba) -> f32 {
    0.2126 * srgb_channel(color.r) + 0.7152 * srgb_channel(color.g) + 0.0722 * srgb_channel(color.b)
}

/// Composes `top` (possibly translucent) over `backdrop`, opaque.
pub fn over(top: Rgba, backdrop: Rgba) -> Rgba {
    Rgba {
        r: top.r * top.a + backdrop.r * (1. - top.a),
        g: top.g * top.a + backdrop.g * (1. - top.a),
        b: top.b * top.a + backdrop.b * (1. - top.a),
        a: 1.,
    }
}

/// WCAG contrast ratio of `foreground` (composed over `background` if it is translucent) with
/// `background`, opaque.
pub fn contrast_ratio(foreground: Rgba, background: Rgba) -> f32 {
    let (a, b) = (
        luminance(over(foreground, background)),
        luminance(background),
    );
    let (hi, lo) = if a > b { (a, b) } else { (b, a) };
    (hi + 0.05) / (lo + 0.05)
}

/// The worst contrast of `color` on these backgrounds.
pub fn worst_contrast(color: Rgba, backdrops: &[Rgba]) -> f32 {
    backdrops
        .iter()
        .map(|backdrop| contrast_ratio(color, *backdrop))
        .fold(f32::INFINITY, f32::min)
}

/// Fallback rule: `color` if it already has `min` contrast on each of the `backdrops`; otherwise
/// the closest color, in its hue, that reaches it. We adjust the luminance of **this** color (the
/// text's, the line's), toward white or toward black, never that of the backgrounds (the user's
/// Theme color). If neither direction gets there (backgrounds of medium luminance), the better of
/// the two is returned.
pub fn ensure_contrast(color: Rgba, backdrops: &[Rgba], min: f32) -> Rgba {
    if backdrops.is_empty() || worst_contrast(color, backdrops) >= min {
        return color;
    }
    // A margin: going through `Hsla` and rounding to 8 bits must not push it back under `min`.
    let goal = min + 0.03;
    let toward = |target: Rgba, amount: f32| Rgba {
        a: color.a,
        ..mix(target, amount * 100., Rgba { a: 1., ..color })
    };
    // (mix amount, or infinity if the direction does not get there; best contrast reached; color)
    let mut best: Option<(f32, f32, Rgba)> = None;
    for target in [hex(0xffffff), hex(0x000000)] {
        let full = toward(target, 1.);
        let reached = worst_contrast(full, backdrops);
        let (amount, found) = if reached >= goal {
            let (mut low, mut high) = (0., 1.);
            for _ in 0..24 {
                let middle = (low + high) / 2.;
                if worst_contrast(toward(target, middle), backdrops) >= goal {
                    high = middle;
                } else {
                    low = middle;
                }
            }
            (high, toward(target, high))
        } else {
            (f32::INFINITY, full)
        };
        let better = match best {
            None => true,
            Some((best_amount, best_reached, _)) => {
                if amount.is_finite() || best_amount.is_finite() {
                    amount < best_amount
                } else {
                    reached > best_reached
                }
            }
        };
        if better {
            best = Some((amount, reached, found));
        }
    }
    best.map_or(color, |(_, _, found)| found)
}

/// Tint of a cost mark: its color on the chip it tints at 15%, at 4.5:1 on each
/// background (the chip depends on the tint: a few passes suffice).
fn cost_tint(tint: Rgba, containers: &[Rgba]) -> Rgba {
    let mut tint = tint;
    for _ in 0..8 {
        let pills: Vec<Rgba> = containers
            .iter()
            .map(|container| over(with_alpha(tint, 0.15), *container))
            .collect();
        if worst_pair(tint, &pills) >= TEXT_CONTRAST {
            break;
        }
        tint = ensure_contrast(tint, &pills, TEXT_CONTRAST);
    }
    tint
}

fn worst_pair(color: Rgba, pills: &[Rgba]) -> f32 {
    worst_contrast(color, pills)
}

/// [`ensure_contrast`] on [`Hsla`]s.
pub fn ensure_contrast_hsla(color: Hsla, backdrops: &[Hsla], min: f32) -> Hsla {
    let backdrops: Vec<Rgba> = backdrops.iter().map(|backdrop| backdrop.to_rgb()).collect();
    ensure_contrast(color.to_rgb(), &backdrops, min).into()
}

/// The `preferred` text on `backdrop`, or, if it lacks contrast, its darkened
/// or lightened version (the text of a button filled with a Theme color).
pub fn readable_text(preferred: Hsla, backdrop: Hsla) -> Hsla {
    ensure_contrast_hsla(preferred, &[backdrop], TEXT_CONTRAST)
}

/// Color inputs: Settings' palette, before derivation. What the core's resolved style
/// can override; everything else in [`Colors`] is deduced from it.
#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    pub bg: Rgba,
    pub surface: Rgba,
    pub raised: Rgba,
    pub overlay: Rgba,
    pub border_subtle: Rgba,
    pub border: Rgba,
    pub text_muted: Rgba,
    pub text: Rgba,
    pub text_strong: Rgba,
    /// `--primary-200` to `--primary-700` (orchid).
    pub primary_200: Rgba,
    pub primary_300: Rgba,
    pub primary_400: Rgba,
    pub primary_500: Rgba,
    pub primary_600: Rgba,
    pub primary_700: Rgba,
    pub ok: Rgba,
    pub warn: Rgba,
    pub danger: Rgba,
    pub info: Rgba,
}

impl Palette {
    /// Fallback values: `settings-theme.css`, `:root`, and the mockups' head block.
    pub fn fallback() -> Self {
        Self {
            bg: hex(0x08090a),
            surface: hex(0x0e0f13),
            raised: hex(0x14161c),
            overlay: hex(0x1a1d24),
            border_subtle: hex(0x23252e),
            border: hex(0x2e313c),
            text_muted: hex(0x8a8f9e),
            text: hex(0xc9cdd8),
            text_strong: hex(0xeceef2),
            primary_200: hex(0xdab9df),
            primary_300: hex(0xc887d3),
            primary_400: hex(0xbe61ce),
            primary_500: hex(0xb853ca),
            primary_600: hex(0x9934aa),
            primary_700: hex(0x752883),
            ok: hex(0x47c78a),
            warn: hex(0xe8b34b),
            danger: hex(0xe5636b),
            info: hex(0x4cc2ff),
        }
    }

    /// Overrides an input by its CSS name (`bg`, `text-muted`, `primary-500`…). Returns `false` if
    /// the name is unknown or the value unreadable; the palette then stays unchanged.
    pub fn set(&mut self, name: &str, value: &str) -> bool {
        let Some(color) = parse_hex(value) else {
            return false;
        };
        let slot = match name.trim_start_matches("--") {
            "bg" => &mut self.bg,
            "surface" => &mut self.surface,
            "raised" => &mut self.raised,
            "overlay" => &mut self.overlay,
            "border-subtle" => &mut self.border_subtle,
            "border" => &mut self.border,
            "text-muted" => &mut self.text_muted,
            "text" => &mut self.text,
            "text-strong" => &mut self.text_strong,
            "primary-200" => &mut self.primary_200,
            "primary-300" => &mut self.primary_300,
            "primary-400" => &mut self.primary_400,
            "primary-500" => &mut self.primary_500,
            "primary-600" => &mut self.primary_600,
            "primary-700" => &mut self.primary_700,
            "ok" => &mut self.ok,
            "warn" => &mut self.warn,
            "danger" => &mut self.danger,
            "info" => &mut self.info,
            _ => return false,
        };
        *slot = color;
        true
    }
}

/// Radii (px). Fallback values: `--radius 8px`, `--radius-sm 5px`, `--radius-lg 26px`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Radii {
    pub sm: f32,
    pub md: f32,
    pub lg: f32,
    /// Dense controls ("sm" buttons, selectors): 7 px in the mockups.
    pub control: f32,
    pub pill: f32,
}

impl Radii {
    pub const FALLBACK: Radii = Radii {
        sm: 5.,
        md: 8.,
        lg: 26.,
        control: 7.,
        pill: 999.,
    };
}

/// Opacity, in percent, of the veil of `text-strong` that is the hovered ground of a control, a row or a
/// menu entry ([`Colors::control_bg_hover`]), on a light Theme: it is Daylight's own
/// `palette.semantic.elevated-hover` (black at 8%), about 6 ΔE on its backgrounds where `raised` gave 2
/// on a `surface` panel.
pub const HOVER_VEIL_ON_LIGHT: f32 = 8.;
/// The same on a dark Theme, where a light veil reads more and, on the `overlay` of a menu, would take
/// the secondary text under 4.5:1 sooner: it shows as much as `raised` did on the page background
/// (1.107:1 against 1.102:1), and more on every other ground.
pub const HOVER_VEIL_ON_DARK: f32 = 6.;

/// Derived colors, all as [`Hsla`] (GPUI's paint type).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colors {
    pub bg: Hsla,
    pub surface: Hsla,
    pub raised: Hsla,
    pub overlay: Hsla,
    pub border_subtle: Hsla,
    pub border: Hsla,
    pub text: Hsla,
    pub text_strong: Hsla,
    pub text_muted: Hsla,
    /// Tertiary text (hints, canonical ids): 72% mix of `text-muted` into `bg`, raised
    /// to 4.5:1 on all backgrounds.
    pub text_faint: Hsla,
    /// `--text-subtle`, undefined in the CSS: see the module doc.
    pub text_subtle: Hsla,
    pub primary_200: Hsla,
    pub primary_300: Hsla,
    pub primary_400: Hsla,
    pub primary_500: Hsla,
    pub primary_600: Hsla,
    pub primary_700: Hsla,
    /// Orchid text and glyphs at rest: links, the undo glyph, a chosen item's mark, an accented
    /// label. `primary-300` where it reads on every ground (4.5:1), as on a dark Theme; otherwise
    /// the first deeper step that reads (a light Theme), and failing that `primary-300`
    /// darkened or lightened until it does.
    pub accent_text: Hsla,
    /// Orchid text that stands out from [`Colors::accent_text`]: a hovered link, the current item,
    /// an orchid heading. `primary-200` where it reads (4.5:1); otherwise the step after
    /// `accent_text`, one step further in the direction of more contrast.
    pub accent_text_strong: Hsla,
    /// What sits on an orchid fill (`primary-600`, `primary-700`): the thumb of a switch that is
    /// on, a label on an orchid tile. `text-strong` where it reads on both (4.5:1), as on a dark
    /// Theme; otherwise the nearest colour that does.
    pub on_accent: Hsla,
    /// `--secondary-500`, undefined in the CSS: see the module doc.
    pub secondary_500: Hsla,
    pub ok: Hsla,
    pub warn: Hsla,
    pub danger: Hsla,
    pub info: Hsla,
    /// Single tonal contract of the controls (`--control-*`).
    pub control_bg_rest: Hsla,
    /// `--control-bg`, undefined in the CSS: equal to `control_bg_rest`.
    pub control_bg: Hsla,
    /// The hovered ground: a translucent veil of `text-strong` ([`HOVER_VEIL_ON_LIGHT`],
    /// [`HOVER_VEIL_ON_DARK`]), composed
    /// over whatever the control, row or entry sits on. Distinct from `control_bg_selected`.
    pub control_bg_hover: Hsla,
    pub control_bg_selected: Hsla,
    pub control_bg_pressed: Hsla,
    pub control_border_rest: Hsla,
    pub control_border_hover: Hsla,
    pub control_border_selected: Hsla,
    /// Focus ring (`--control-focus-ring`: primary-500 at 16%).
    pub focus_ring: Hsla,
    /// Field background (`.input`, `.select`: `--bg`).
    pub field_bg: Hsla,
    /// Sidebar background (`--bg` 64% in `--surface`).
    pub sidebar_bg: Hsla,
    /// Card background (`--surface` at 94%, composed over `--bg`).
    pub card_bg: Hsla,
    /// Veil behind a modal dialog.
    pub scrim: Hsla,
}

impl Colors {
    /// The opaque backgrounds a widget sits on: what its border separates and on which its
    /// text (if it has no background of its own) must stay readable.
    pub fn containers(&self) -> [Rgba; 6] {
        [
            self.bg.to_rgb(),
            self.surface.to_rgb(),
            self.raised.to_rgb(),
            self.overlay.to_rgb(),
            self.sidebar_bg.to_rgb(),
            self.card_bg.to_rgb(),
        ]
    }
}

/// Colors of the cost marks: `--cost-restart`, `--cost-live`, `--cost-instant`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CostColors {
    /// ↻ amber: requires a restart.
    pub restart: Hsla,
    /// ◐ blue: live preview.
    pub live: Hsla,
    /// ⚡ green: immediate effect.
    pub instant: Hsla,
}

/// Spacing (px) and page templates. Mockup scale: 2, 4, 6, 8, 10, 12, 14, 16, 18…
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spacing {
    pub xxs: f32,
    pub xs: f32,
    pub sm: f32,
    pub md: f32,
    pub lg: f32,
    pub xl: f32,
    pub xxl: f32,
    pub sidebar_width: f32,
    /// The folded sidebar: a column of icons.
    pub sidebar_width_compact: f32,
    pub header_height: f32,
    pub page_padding: f32,
    /// Height of a button and a field (34, 36 for fields); compact version 28.
    pub control_height: f32,
    pub control_height_sm: f32,
    pub field_height: f32,
}

impl Spacing {
    /// The overall height of controls set side by side in a toolbar: that of a
    /// segment (its `control_height_sm` segments, plus the two lines of its frame). A
    /// `ButtonSize::Toolbar` button and a `Segmented` thus align without local styling.
    pub fn toolbar_control_height(&self) -> f32 {
        self.control_height_sm + 2.
    }
}

/// Typography: families and size scale (px) of the mockup.
#[derive(Clone, Debug, PartialEq)]
pub struct Typography {
    pub font: SharedString,
    pub mono: SharedString,
    /// Footer of the group labels (9 px, caps).
    pub micro: f32,
    /// Details, counters (10 px).
    pub caption: f32,
    /// Buttons, tabs, menu rows (11 px).
    pub small: f32,
    /// Body of controls and banners (12 px).
    pub body: f32,
    /// Card labels, breadcrumb (13 px).
    pub label: f32,
    /// Page text (14 px).
    pub base: f32,
    /// Page title (20 px).
    pub title: f32,
}

/// Shadows: focus ring, floating surfaces, window.
#[derive(Clone, Debug, PartialEq)]
pub struct Shadows {
    /// `--control-focus-ring`: 0 0 0 3px primary-500 at 16%.
    pub focus_ring: BoxShadow,
    /// Ring of the armed button (danger 22%).
    pub danger_ring: BoxShadow,
    /// `.overlay`: 0 18px 45px rgb(0 0 0 / 60%).
    pub overlay: BoxShadow,
    /// Window: 0 24px 70px rgb(0 0 0 / 55%).
    pub window: BoxShadow,
    /// A card that stands on the page (the gallery of the `Theme` page): 0 2px 8px rgb(0 0 0 /
    /// 28%).
    pub card: BoxShadow,
}

/// The complete set.
#[derive(Clone, Debug, PartialEq)]
pub struct Tokens {
    pub palette: Palette,
    pub colors: Colors,
    pub cost: CostColors,
    pub radii: Radii,
    pub spacing: Spacing,
    pub typography: Typography,
    pub shadows: Shadows,
}

fn hsla(color: Rgba) -> Hsla {
    color.into()
}

impl Tokens {
    /// Fallback set: palette, radii and scale of the mockups.
    pub fn fallback() -> Self {
        Self::from_palette(&Palette::fallback(), Radii::FALLBACK)
    }

    /// Derives the whole set from a palette and radii (what the core's resolved style provides).
    pub fn from_palette(palette: &Palette, radii: Radii) -> Self {
        let p = palette;
        let control_bg_rest = mix(p.bg, 70., p.surface);
        // The hover is a veil, not a fixed ground: the Theme's strong text at a few percent, which
        // lightens a dark ground and darkens a light one, whatever the panel, row or menu it sits on
        // (`raised` was white on a light Theme: 1.04:1 on `surface`). A strong text that does
        // not stand out from the background (Daylight's white, for the wallpaper) would make a white
        // veil on a light ground: under 3:1, the veil is the pole opposite to the background (black
        // on a light one, white on a dark one), the only ink whose few percent always show.
        let ink = if contrast_ratio(p.text_strong, p.bg) < NON_TEXT_CONTRAST {
            let pole = if luminance(p.bg) > 0.18 { 0. } else { 1. };
            Rgba {
                r: pole,
                g: pole,
                b: pole,
                a: 1.,
            }
        } else {
            p.text_strong
        };
        let dark = luminance(ink) > luminance(p.bg);
        let veil = if dark {
            HOVER_VEIL_ON_DARK
        } else {
            HOVER_VEIL_ON_LIGHT
        };
        let control_bg_hover = mix(ink, veil, TRANSPARENT);
        let control_bg_selected = mix(p.primary_500, 13., p.raised);
        let control_bg_pressed = mix(p.primary_700, 9., p.surface);
        let control_border_selected = mix(p.primary_500, 46., p.border);
        let card_bg = mix(p.surface, 94., p.bg);
        let sidebar_bg = mix(p.bg, 64., p.surface);
        // The backgrounds text sits on, and those that a control's border separates.
        let text_grounds = [
            p.bg,
            p.surface,
            p.raised,
            p.overlay,
            sidebar_bg,
            card_bg,
            control_bg_rest,
            control_bg_selected,
            control_bg_pressed,
            // The hovered ground of each background (the veil composed over it).
            over(control_bg_hover, p.bg),
            over(control_bg_hover, p.surface),
            over(control_bg_hover, p.raised),
            over(control_bg_hover, p.overlay),
            over(control_bg_hover, sidebar_bg),
            over(control_bg_hover, card_bg),
            // The tints of a modified row, of a chosen card's hover and of error.
            mix(p.primary_500, 18., p.raised),
            mix(p.primary_500, 25., p.bg),
            mix(p.danger, 14., p.raised),
        ];
        let containers = [p.bg, p.surface, p.raised, p.overlay, sidebar_bg, card_bg];
        // Fallback rule: a Theme that would make the text unreadable is not touched up, it is the
        // text's luminance that adjusts (4.5:1 on each background).
        let readable = |color: Rgba| ensure_contrast(color, &text_grounds, TEXT_CONTRAST);
        let text = readable(p.text);
        let text_strong = readable(p.text_strong);
        let text_muted = readable(p.text_muted);
        // Tertiary text stays more discreet than `text-muted`, but readable (4.5:1): it is
        // text (hints, canonical ids, counters), not an ornament.
        let text_faint = readable(mix(text_muted, 72., p.bg));
        // Control borders: 3:1 on the background they delimit. Decorative separators
        // (`border_subtle`, `border`) keep their tint.
        let control_border_rest = ensure_contrast(p.border, &containers, NON_TEXT_CONTRAST);
        let control_border_hover = ensure_contrast(p.border, &containers, 4.2);
        let control_border_selected =
            ensure_contrast(control_border_selected, &containers, NON_TEXT_CONTRAST);
        // Focus ring: primary-500, more and more opaque up to 3:1 on each background.
        let focus_ring = {
            let mut alpha = 0.16;
            while alpha < 1.
                && worst_contrast(with_alpha(p.primary_500, alpha), &containers) < NON_TEXT_CONTRAST
            {
                alpha += 0.02;
            }
            mix(p.primary_500, alpha.min(1.) * 100., TRANSPARENT)
        };
        // Orchid as text: the step of the scale the night palette reads in, kept as it is
        // wherever it reads. Otherwise the first deeper step that reads (a light Theme: 600 or
        // 700, still the Theme's own orchid), and only then the same hue at a readable luminance.
        let reads = |color: Rgba| worst_contrast(color, &text_grounds) >= TEXT_CONTRAST;
        let deeper = [
            p.primary_300,
            p.primary_400,
            p.primary_500,
            p.primary_600,
            p.primary_700,
        ];
        let step = deeper.iter().position(|color| reads(*color));
        let accent_text = step.map_or_else(|| readable(p.primary_300), |at| deeper[at]);
        // One step past the accent in the direction of more contrast: 200 on a dark Theme, the
        // next deeper step on a light one.
        let accent_text_strong = if reads(p.primary_200) {
            p.primary_200
        } else {
            match step.and_then(|at| deeper.get(at + 1)) {
                Some(next) => *next,
                None => ensure_contrast(p.primary_200, &text_grounds, 7.),
            }
        };
        let on_accent = ensure_contrast(
            p.text_strong,
            &[p.primary_600, p.primary_700],
            TEXT_CONTRAST,
        );
        let colors = Colors {
            bg: hsla(p.bg),
            surface: hsla(p.surface),
            raised: hsla(p.raised),
            overlay: hsla(p.overlay),
            border_subtle: hsla(p.border_subtle),
            border: hsla(p.border),
            text: hsla(text),
            text_strong: hsla(text_strong),
            text_muted: hsla(text_muted),
            text_faint: hsla(text_faint),
            text_subtle: hsla(text_faint),
            primary_200: hsla(p.primary_200),
            primary_300: hsla(p.primary_300),
            primary_400: hsla(p.primary_400),
            primary_500: hsla(p.primary_500),
            primary_600: hsla(p.primary_600),
            primary_700: hsla(p.primary_700),
            accent_text: hsla(accent_text),
            accent_text_strong: hsla(accent_text_strong),
            on_accent: hsla(on_accent),
            secondary_500: hsla(p.info),
            ok: hsla(p.ok),
            warn: hsla(p.warn),
            danger: hsla(p.danger),
            info: hsla(p.info),
            control_bg_rest: hsla(control_bg_rest),
            control_bg: hsla(control_bg_rest),
            control_bg_hover: hsla(control_bg_hover),
            control_bg_selected: hsla(control_bg_selected),
            control_bg_pressed: hsla(control_bg_pressed),
            control_border_rest: hsla(control_border_rest),
            control_border_hover: hsla(control_border_hover),
            control_border_selected: hsla(control_border_selected),
            focus_ring: hsla(focus_ring),
            field_bg: hsla(p.bg),
            sidebar_bg: hsla(sidebar_bg),
            card_bg: hsla(card_bg),
            scrim: hsla(Rgba {
                r: 0.,
                g: 0.,
                b: 0.,
                a: 0.55,
            }),
        };
        let shadow = |color: Rgba, y: f32, blur: f32, spread: f32| BoxShadow {
            color: hsla(color),
            offset: point(px(0.), px(y)),
            blur_radius: px(blur),
            spread_radius: px(spread),
        };
        let black = |alpha: f32| Rgba {
            r: 0.,
            g: 0.,
            b: 0.,
            a: alpha,
        };
        Tokens {
            palette: palette.clone(),
            cost: CostColors {
                restart: hsla(cost_tint(p.warn, &containers)),
                live: hsla(cost_tint(p.info, &containers)),
                instant: hsla(cost_tint(p.ok, &containers)),
            },
            colors,
            radii,
            spacing: Spacing {
                xxs: 2.,
                xs: 4.,
                sm: 6.,
                md: 8.,
                lg: 12.,
                xl: 16.,
                xxl: 24.,
                sidebar_width: 184.,
                sidebar_width_compact: 64.,
                header_height: 62.,
                page_padding: 28.,
                control_height: 34.,
                control_height_sm: 28.,
                field_height: 36.,
            },
            typography: Typography {
                font: "Segoe UI Variable Text".into(),
                mono: "Cascadia Mono".into(),
                micro: 9.,
                caption: 10.,
                small: 11.,
                body: 12.,
                label: 13.,
                base: 14.,
                title: 20.,
            },
            shadows: Shadows {
                focus_ring: shadow(focus_ring, 0., 0., 3.),
                danger_ring: shadow(mix(p.danger, 22., TRANSPARENT), 0., 0., 3.),
                overlay: shadow(black(0.60), 18., 45., 0.),
                window: shadow(black(0.55), 24., 70., 0.),
                card: shadow(black(0.28), 2., 8., 0.),
            },
        }
    }

    /// Sets this set as the application's global set. Open windows redraw when
    /// `cx.refresh_windows()` is called (to be done after a palette change).
    pub fn install(self, cx: &mut App) {
        cx.set_global(ActiveTokens(Arc::new(self)));
    }
}

#[derive(Clone)]
struct ActiveTokens(Arc<Tokens>);

impl Global for ActiveTokens {}

/// The application's active token set, or the fallback if none has been installed.
pub fn tokens(cx: &App) -> Arc<Tokens> {
    static FALLBACK: OnceLock<Arc<Tokens>> = OnceLock::new();
    match cx.try_global::<ActiveTokens>() {
        Some(active) => active.0.clone(),
        None => FALLBACK
            .get_or_init(|| Arc::new(Tokens::fallback()))
            .clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Rgba, b: Rgba) -> bool {
        (a.r - b.r).abs() < 0.005
            && (a.g - b.g).abs() < 0.005
            && (a.b - b.b).abs() < 0.005
            && (a.a - b.a).abs() < 0.005
    }

    #[test]
    fn hex_round_trips() {
        assert_eq!(format_hex(hex(0xb853ca)), "#b853ca");
        assert_eq!(format_hex(parse_hex("#B853CA").unwrap()), "#b853ca");
        assert_eq!(format_hex(parse_hex("fa0").unwrap()), "#ffaa00");
        assert!(parse_hex("#12345").is_none());
        assert!(parse_hex("#gg0000").is_none());
        assert!(parse_hex("é12345").is_none());
        let with_alpha = parse_hex("#00000080").unwrap();
        assert!((with_alpha.a - 128. / 255.).abs() < 1e-6);
    }

    #[test]
    fn mix_follows_css_color_mix() {
        // color-mix(in srgb, #ffffff 50%, #000000) = #808080.
        let grey = mix(hex(0xffffff), 50., hex(0x000000));
        assert_eq!(format_hex(grey), "#808080");
        // Toward transparent: same hue, proportional alpha.
        let ring = mix(hex(0xb853ca), 16., TRANSPARENT);
        assert!(close(
            ring,
            Rgba {
                a: 0.16,
                ..hex(0xb853ca)
            }
        ));
        // 100% keeps the source, 0% the target.
        assert!(close(
            mix(hex(0x123456), 100., hex(0xffffff)),
            hex(0x123456)
        ));
        assert!(close(mix(hex(0x123456), 0., hex(0xffffff)), hex(0xffffff)));
    }

    /// Tolerated gap: one 8-bit level (the Hsla conversion rounds).
    fn assert_hex(color: Hsla, expected: &str, name: &str) {
        let got = color.to_rgb();
        let want = parse_hex(expected).unwrap();
        let near = |a: f32, b: f32| (a - b).abs() <= 1.01 / 255.;
        assert!(
            near(got.r, want.r) && near(got.g, want.g) && near(got.b, want.b),
            "{name}: {} != {expected}",
            format_hex(got)
        );
    }

    #[test]
    fn fallback_matches_the_validated_mockup_block() {
        let t = Tokens::fallback();
        // Lines of the mockups' :root block, recomputed by hand (sRGB color-mix).
        assert_hex(t.colors.control_bg_rest, "#0a0b0d", "control-bg-rest");
        // The mockup's #8b8e96, two levels lighter (#8d9098): the tertiary text keeps 4.5:1 on a
        // menu entry under the pointer, whose hovered ground (`overlay` and the veil) is lighter.
        assert_hex(t.colors.text_faint, "#8d9098", "text-faint");
        assert_hex(
            t.colors.control_bg_selected,
            "#291e33",
            "control-bg-selected",
        );
        assert_hex(t.colors.primary_600, "#9934aa", "primary-600");
        assert_eq!(t.radii, Radii::FALLBACK);
        assert_eq!(t.spacing.sidebar_width, 184.);
        assert_eq!(t.spacing.header_height, 62.);
        assert_eq!(t.spacing.page_padding, 28.);
    }

    #[test]
    fn undefined_css_tokens_have_a_definition() {
        let t = Tokens::fallback();
        assert_eq!(t.colors.text_subtle, t.colors.text_faint);
        assert_eq!(t.colors.control_bg, t.colors.control_bg_rest);
        assert_ne!(t.colors.secondary_500, t.colors.bg);
    }

    #[test]
    fn cost_marks_name_existing_hues() {
        let t = Tokens::fallback();
        assert_eq!(t.cost.restart, t.colors.warn);
        assert_eq!(t.cost.live, t.colors.info);
        assert_eq!(t.cost.instant, t.colors.ok);
    }

    #[test]
    fn palette_override_rederives_the_control_contract() {
        let mut palette = Palette::fallback();
        assert!(palette.set("--primary-500", "#3366ff"));
        assert!(palette.set("bg", "#101010"));
        assert!(!palette.set("nope", "#ffffff"));
        assert!(!palette.set("bg", "not a color"));
        let custom = Tokens::from_palette(&palette, Radii::FALLBACK);
        let base = Tokens::fallback();
        assert_ne!(
            custom.colors.control_bg_selected,
            base.colors.control_bg_selected
        );
        assert_ne!(custom.colors.control_bg_rest, base.colors.control_bg_rest);
        assert_eq!(custom.colors.text, base.colors.text);
    }

    /// The night palette's orchid reads as it is: the accent text tokens are its own steps, so a
    /// dark Theme draws exactly what it drew before Daylight.
    #[test]
    fn the_accent_text_of_the_night_palette_is_its_own_scale() {
        let t = Tokens::fallback();
        assert_eq!(t.colors.accent_text, t.colors.primary_300);
        assert_eq!(t.colors.accent_text_strong, t.colors.primary_200);
        assert_eq!(t.colors.on_accent, t.colors.text_strong);
    }

    /// Daylight: its orchid 300 and 200 are pale on a light ground; as text it takes its own
    /// deeper steps, 600 and then 700, and what sits on an orchid fill turns light.
    #[test]
    fn a_light_theme_gets_readable_accent_text() {
        let mut palette = Palette::fallback();
        for (name, value) in [
            ("bg", "#f4f1ec"),
            ("surface", "#fbfaf7"),
            ("raised", "#ffffff"),
            ("overlay", "#ece8e1"),
            ("border-subtle", "#e4dfd7"),
            ("border", "#cfc8bd"),
            ("text-muted", "#6b665e"),
            ("text", "#2f2b26"),
            ("text-strong", "#1a1815"),
            ("primary-200", "#ecd3f0"),
            ("primary-300", "#d39ade"),
            ("primary-400", "#b964c9"),
            ("primary-500", "#a347b5"),
            ("primary-600", "#87309a"),
            ("primary-700", "#6c2580"),
        ] {
            assert!(palette.set(name, value), "{name}");
        }
        let t = Tokens::from_palette(&palette, Radii::FALLBACK);
        let grounds = t.colors.containers();
        let accent = worst_contrast(t.colors.accent_text.to_rgb(), &grounds);
        let strong = worst_contrast(t.colors.accent_text_strong.to_rgb(), &grounds);
        assert!(accent >= TEXT_CONTRAST, "accent text {accent:.2}");
        assert!(strong > accent, "strong accent text {strong:.2}");
        assert_eq!(t.colors.accent_text, t.colors.primary_600);
        assert_eq!(t.colors.accent_text_strong, t.colors.primary_700);
        let on = t.colors.on_accent.to_rgb();
        for fill in [palette.primary_600, palette.primary_700] {
            assert!(contrast_ratio(on, fill) >= TEXT_CONTRAST);
        }
    }

    /// Daylight's palette, as the light Theme the product ships: translucent planes, white
    /// text since its v2 (2026-10-28) and a pale coral since 2026-11-04.
    fn daylight() -> Palette {
        let mut palette = Palette::fallback();
        for (name, value) in [
            ("bg", "#f4f1ec"),
            ("surface", "#fbfaf729"),
            ("raised", "#ffffff26"),
            ("overlay", "#ece8e1e8"),
            ("border-subtle", "#e4dfd7"),
            ("border", "#cfc8bd"),
            ("text-muted", "#ffffffc4"),
            ("text", "#fffffff0"),
            ("text-strong", "#ffffff"),
            ("primary-200", "#f8ceca"),
            ("primary-300", "#f4b3ad"),
            ("primary-400", "#ef9c96"),
            ("primary-500", "#e78b84"),
            ("primary-600", "#c3716b"),
            ("primary-700", "#9a5853"),
        ] {
            assert!(palette.set(name, value), "{name}");
        }
        palette
    }

    /// The two Themes of the product: the night palette and Daylight.
    fn both_themes() -> [(&'static str, Tokens); 2] {
        [
            ("night", Tokens::fallback()),
            (
                "daylight",
                Tokens::from_palette(&daylight(), Radii::FALLBACK),
            ),
        ]
    }

    /// The backgrounds a hovered row, entry or control can sit on.
    fn grounds_of(t: &Tokens) -> [(&'static str, Rgba); 6] {
        let c = &t.colors;
        [
            ("bg", c.bg.to_rgb()),
            ("surface", c.surface.to_rgb()),
            ("raised", c.raised.to_rgb()),
            ("overlay", c.overlay.to_rgb()),
            ("sidebar", c.sidebar_bg.to_rgb()),
            ("card", c.card_bg.to_rgb()),
        ]
    }

    /// CIE76 colour difference of two opaque colours (a perceptual gap: the contrast ratio is blind to
    /// the hue, which is what tells a hovered row from a pinned, orchid one).
    fn delta_e(a: Rgba, b: Rgba) -> f32 {
        fn lab(c: Rgba) -> [f32; 3] {
            let (r, g, bl) = (srgb_channel(c.r), srgb_channel(c.g), srgb_channel(c.b));
            let x = (0.4124 * r + 0.3576 * g + 0.1805 * bl) / 0.95047;
            let y = 0.2126 * r + 0.7152 * g + 0.0722 * bl;
            let z = (0.0193 * r + 0.1192 * g + 0.9505 * bl) / 1.08883;
            let f = |t: f32| {
                if t > 0.008856 {
                    t.cbrt()
                } else {
                    7.787 * t + 16. / 116.
                }
            };
            let (fx, fy, fz) = (f(x), f(y), f(z));
            [116. * fy - 16., 500. * (fx - fy), 200. * (fy - fz)]
        }
        let (a, b) = (lab(a), lab(b));
        ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
    }

    /// A light Theme's hover was `raised`, white, 1.04:1 on a `surface` panel. The hover is a
    /// veil now, and it shows (1.10:1 and 5 ΔE at least) on every background of both Themes.
    #[test]
    fn the_hover_is_visible_on_every_ground_of_both_themes() {
        for (theme, t) in both_themes() {
            let hover = t.colors.control_bg_hover.to_rgb();
            for (ground, rgb) in grounds_of(&t) {
                let ratio = contrast_ratio(hover, rgb);
                assert!(ratio >= 1.10, "{theme}: hover on {ground}: {ratio:.3}");
                assert!(
                    delta_e(over(hover, rgb), rgb) >= 5.,
                    "{theme}: hover on {ground}"
                );
            }
        }
    }

    /// The night Theme does not lose anything: the veil shows at least as much as `raised` did on
    /// each of its backgrounds.
    #[test]
    fn the_night_hover_shows_at_least_as_much_as_raised_did() {
        let t = Tokens::fallback();
        let hover = t.colors.control_bg_hover.to_rgb();
        for (ground, rgb) in grounds_of(&t) {
            let before = contrast_ratio(t.colors.raised.to_rgb(), rgb);
            let after = contrast_ratio(hover, rgb);
            assert!(
                after >= before,
                "hover on {ground}: {after:.3} < {before:.3}"
            );
        }
    }

    /// The hover is a translucent veil of the Theme's strong text, nothing in the code: a Theme that
    /// changes `text-strong` changes it, as one that changed `raised` changed it before.
    #[test]
    fn the_hover_is_a_veil_of_the_themes_strong_text() {
        let t = Tokens::fallback();
        let hover = t.colors.control_bg_hover.to_rgb();
        assert!((hover.a - HOVER_VEIL_ON_DARK / 100.).abs() < 0.005);
        let light = Tokens::from_palette(&daylight(), Radii::FALLBACK);
        assert!(
            (light.colors.control_bg_hover.to_rgb().a - HOVER_VEIL_ON_LIGHT / 100.).abs() < 0.005
        );
        assert!(close(
            Rgba { a: 1., ..hover },
            Palette::fallback().text_strong
        ));
        let mut palette = Palette::fallback();
        assert!(palette.set("--text-strong", "#336699"));
        let custom = Tokens::from_palette(&palette, Radii::FALLBACK);
        assert!(close(
            Rgba {
                a: 1.,
                ..custom.colors.control_bg_hover.to_rgb()
            },
            hex(0x336699)
        ));
    }

    /// The hovered row and the pinned (selected) one stay apart on every ground, in both
    /// Themes. Their lightness can be close; the orchid of the pinned one is what tells them apart.
    #[test]
    fn the_hover_stays_apart_from_the_selected_ground() {
        for (theme, t) in both_themes() {
            let hover = t.colors.control_bg_hover.to_rgb();
            let selected = t.colors.control_bg_selected.to_rgb();
            for (ground, rgb) in grounds_of(&t) {
                let gap = delta_e(over(hover, rgb), selected);
                assert!(
                    gap >= 8.,
                    "{theme}: hover vs selected on {ground}: {gap:.1}"
                );
            }
        }
    }

    /// Text keeps its 4.5:1 on the hovered ground of every background (the tokens adjust the text, not
    /// the Theme's grounds, when the veil would take it under).
    #[test]
    fn text_reads_on_the_hovered_ground() {
        for (theme, t) in both_themes() {
            let c = &t.colors;
            let hover = c.control_bg_hover.to_rgb();
            for (ground, rgb) in grounds_of(&t) {
                let hovered = over(hover, rgb);
                for (name, text) in [
                    ("text", c.text),
                    ("text-strong", c.text_strong),
                    ("text-muted", c.text_muted),
                    ("text-faint", c.text_faint),
                ] {
                    let ratio = contrast_ratio(text.to_rgb(), hovered);
                    assert!(
                        ratio >= TEXT_CONTRAST,
                        "{theme}: {name} on hovered {ground}: {ratio:.2}"
                    );
                }
            }
        }
    }
}
