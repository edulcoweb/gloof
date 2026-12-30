//! Appearance of the GPUI Dock taken from the typed style resolved by the core (L3 registry): the
//! renderer reads no CSS. Each missing token keeps the starting Gloof value.

use loof_style::{Border, Rgba, Shadow, Style, Value, dock};

use crate::args::Edge;
use crate::dock::{CubicBezier, Magnification, Organic};
use crate::tween::{self, Blend, Mix};

/// Open indicator (`.run`).
#[derive(Clone, Debug, PartialEq)]
pub struct Indicator {
    pub color: Rgba,
    pub width: f32,
    pub height: f32,
    pub radius: f32,
    /// Center at `offset` beyond the item's screen edge, shifted by `along` along it.
    pub offset: f32,
    pub along: f32,
    pub glow: Rgba,
    pub glow_blur: f32,
}

/// Window counter (`.badge`, number variant).
#[derive(Clone, Debug, PartialEq)]
pub struct Counter {
    pub background: Rgba,
    pub color: Rgba,
    pub text: f32,
    pub padding: f32,
    pub radius: f32,
    pub offset: f32,
    pub along: f32,
    pub glow: Rgba,
    pub glow_blur: f32,
}

impl Counter {
    /// Height of the counter: `1em` and the padding on both sides.
    pub fn height(&self) -> f32 {
        self.text + 2. * self.padding
    }
}

/// Window counter as dots: one dot per window, in a row centered on the anchor.
#[derive(Clone, Debug, PartialEq)]
pub struct Dots {
    pub color: Rgba,
    /// Along the Dock.
    pub width: f32,
    /// Across the Dock; follows the width unless the Theme sets it.
    pub height: f32,
    pub gap: f32,
    /// Orientation of the row in degrees from the Dock's axis: 0 along the Dock, 90 in a column;
    /// a positive value tilts the end of the row toward the screen edge.
    pub angle: f32,
}

/// Separator between the grouped pinned ones and the open applications.
#[derive(Clone, Debug, PartialEq)]
pub struct Separator {
    pub width: f32,
    pub height: f32,
    pub radius: f32,
    pub color: Rgba,
    pub border_width: f32,
    pub border: Rgba,
    pub glow: Rgba,
    pub glow_blur: f32,
}

impl Default for Separator {
    fn default() -> Self {
        Self {
            width: 1.,
            height: 24.,
            radius: 999.,
            color: PRIMARY,
            border_width: 1.,
            border: rgba(0x23252eff),
            glow: Rgba::TRANSPARENT,
            glow_blur: 6.,
        }
    }
}

impl Separator {
    /// `.separator-module` line of the Bar and the Dock. The registry gives each of them its own ids
    /// (`bar.modules.separator.*`/`dock.modules.separator.*`) — the shared
    /// parent `modules.separator.*` no longer has a direct `consumers`, `object` ("bar" or "dock")
    /// selects which of the two heirs to read.
    pub fn from_style(style: &Style, object: &str) -> Self {
        let base = Self::default();
        let read = crate::style_reader::Reader::new(style);
        let id = |suffix: &str| format!("{object}.modules.separator.{suffix}");
        Self {
            width: read.length(&id("width"), base.width),
            height: read.length(&id("height"), base.height),
            radius: read.length(&id("radius"), base.radius),
            color: read.color(&id("background.color"), base.color),
            border_width: read.length(&id("border.width"), base.border_width),
            border: read.color(&id("border.color"), base.border),
            glow: read.color(&id("shadow.color"), base.glow),
            glow_blur: read.length(&id("shadow.blur"), base.glow_blur),
        }
    }
}

/// What every Module made of a single control shares: the corners and the padding of the
/// shape its hover lights up, and the hover fill. Read from `bar.modules.common.*` or
/// `dock.modules.common.*`, both inheriting `modules.common.*`, like [`Separator`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Common {
    pub radius: f32,
    /// Right, left (below and above on a side Dock).
    pub padding: [f32; 2],
    pub hover: Rgba,
}

impl Default for Common {
    fn default() -> Self {
        Self {
            radius: 8.,
            padding: [8., 8.],
            hover: faded(rgba(0xeceef2ff), 0.08),
        }
    }
}

impl Common {
    pub fn from_style(style: &Style, object: &str) -> Self {
        let base = Self::default();
        let read = crate::style_reader::Reader::new(style);
        let id = |suffix: &str| format!("{object}.modules.common.{suffix}");
        Self {
            radius: read.length(&id("radius"), base.radius),
            padding: [
                read.length(&id("padding.right"), base.padding[0]),
                read.length(&id("padding.left"), base.padding[1]),
            ],
            hover: read.color(&id("hover.color"), base.hover),
        }
    }

    /// Padding at both ends together.
    pub fn padding_sum(&self) -> f32 {
        self.padding[0] + self.padding[1]
    }
}

/// The window previews of the Applications Module (`modules.applications.previews.*`),
/// shared by the Bar and the Dock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Previews {
    /// Height of a thumbnail.
    pub height: f32,
    pub gap: f32,
    /// Room kept to the edges of the screen.
    pub margin: f32,
    /// Padding of the popup around its content.
    pub inset: f32,
    /// The band that lights up around a thumbnail.
    pub band: f32,
    pub radius: f32,
    pub hover: Rgba,
    pub focus: Rgba,
    pub active: Rgba,
}

impl Default for Previews {
    fn default() -> Self {
        Self {
            height: 200.,
            gap: 8.,
            margin: 8.,
            inset: 12.,
            band: 6.,
            radius: 8.,
            // `{modules.common.hover.color}`: the factory text (`palette.text.default`) at 8 %.
            hover: faded(rgba(0xc9cdd8ff), 0.08),
            focus: rgba(0xbe61ceff),
            active: rgba(0x4cc2ffff),
        }
    }
}

impl Previews {
    pub fn from_style(style: &Style) -> Self {
        let base = Self::default();
        let read = crate::style_reader::Reader::new(style);
        let id = |suffix: &str| format!("modules.applications.previews.{suffix}");
        Self {
            height: read.length(&id("height"), base.height),
            gap: read.length(&id("gap"), base.gap),
            margin: read.length(&id("margin"), base.margin),
            inset: read.length(&id("inset"), base.inset),
            band: read.length(&id("band"), base.band),
            radius: read.length(&id("radius"), base.radius),
            hover: read.color(&id("hover-color"), base.hover),
            focus: read.color(&id("focus-color"), base.focus),
            active: read.color(&id("active-color"), base.active),
        }
    }
}

/// The line itself: background, border (`box-sizing: border-box`) and glow. `lateral` lays it
/// across a surface that runs along a side of the screen.
pub fn rule(style: &Separator, lateral: bool) -> gpui::Div {
    use gpui::{BoxShadow, Styled, div, point, px};
    let (width, height) = if lateral {
        (style.height, style.width)
    } else {
        (style.width, style.height)
    };
    let rule = div()
        .flex_none()
        .w(px(width))
        .h(px(height))
        .rounded(px(style.radius))
        .bg(color(style.color))
        .border(px(style.border_width))
        .border_color(color(style.border));
    if style.glow.a <= 0. {
        return rule;
    }
    rule.shadow(vec![BoxShadow {
        color: color(style.glow).into(),
        offset: point(px(0.), px(0.)),
        blur_radius: px(style.glow_blur),
        spread_radius: px(0.),
    }])
}

/// Indicator of the application that has focus (`.focus-ind`) and its slide.
#[derive(Clone, Debug, PartialEq)]
pub struct Focus {
    pub color: Rgba,
    pub width: f32,
    pub height: f32,
    pub offset: f32,
    pub along: f32,
    pub radius: f32,
    pub glow: Rgba,
    pub glow_blur: f32,
    pub slide_ms: f32,
    pub slide_easing: CubicBezier,
    pub stretch_force: f32,
    pub stretch_max: f32,
    pub stretch_inertia: f32,
    pub squash_force: f32,
    pub squash_min: f32,
    /// Share of the slide (0 to 1) at which the open-window indicator of the app that receives
    /// focus is hidden, when the Dock hides it on the focused app (`hide_open_indicator_when_focused`).
    /// 1 hides it only once the slide is over; without a slide it is hidden at once.
    pub open_hide_at: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    // `.ic`
    pub icon: f32,
    /// Opacity of the icon of a pinned application that has no window (1 changes nothing).
    pub icon_idle_opacity: f32,
    pub padding: f32,
    pub margin: f32,
    pub radius: f32,
    pub border: Border,
    /// `--ic-bg` covered by the item background (`--dock-item-background-*`).
    pub fill: Rgba,
    pub shadow: Shadow,
    pub letter: Rgba,
    /// `--theme-fg`: text of the layout modules (date and time).
    pub text: Rgba,
    /// `--primary` (`palette.accent.rest`): glyphs of the gloof designs of the Start and system
    /// menu buttons, like the Bar's accent.
    pub accent: Rgba,
    /// `--primary-hover` (`palette.accent.hover`, primary-400) and `--primary-motion`
    /// (`palette.accent.motion`, primary-300): the shades of the collapsed handle as the pointer
    /// approaches and while the Dock wakes.
    pub accent_hover: Rgba,
    pub accent_motion: Rgba,
    /// The colour each module paints its icon in; the Dock draws the Start and System menu
    /// buttons with it.
    pub icon_inks: crate::bar_theme::IconInks,
    // Capsule
    pub gap: f32,
    pub background: Rgba,
    pub material: loof_style::Material,
    pub blur_radius: f32,
    /// How deep the icons sit in the Glass drawn over them, 0 to 1: 0 floats on its surface, out of
    /// reach of its lens; 1 is fully in it.
    pub content_depth: f32,
    /// How much of the saturation and the light floor of the Glass those icons take, 0 to 1.
    pub content_tone: f32,
    /// Veil of the Acrylic and Thin system materials.
    pub veil: loof_shell_native::material_surface::SystemVeil,
    /// Color of the border of the capsule. Its width is [`Theme::frame_widths`], by side.
    pub frame_color: Rgba,
    /// Width of the border of the capsule: top, right, bottom, left.
    pub frame_widths: [f32; 4],
    /// Radius of the corners of the capsule: top left, top right, bottom right, bottom left.
    pub frame_radius: [f32; 4],
    /// Glass grain of the capsule.
    pub glass: crate::glass::Glass,
    pub frame_shadow: Shadow,
    /// Top, right, bottom, left.
    pub pad: [f32; 4],
    /// Gap between the capsule and the screen edge (`--dock-bottom`).
    pub edge_margin: f32,
    /// Horizontal extent of the frame: to the content, or over the whole width of the screen.
    pub extent: loof_style::DockExtent,
    pub run: Indicator,
    pub counter: Counter,
    pub dots: Dots,
    pub separator: Separator,
    /// Start, System menu and a clock that answers.
    pub common: Common,
    /// The window previews.
    pub previews: Previews,
    pub focus: Focus,
    /// Notification area: side of a cell, icon and gap.
    pub tray: (f32, f32, f32),
    /// Text Modules (the date and time): their size, and how they fit a side edge.
    pub text_fit: crate::fit_text::TextFit,
    /// The icon packs and free icons of the modules a Dock holds, the Bar's keys, and the
    /// icons of the Start and System menu buttons and of the System menu's actions.
    pub icons: crate::bar_theme::IconPacks,
    /// Space between the icon of Date & time and its text.
    pub datetime_icon_gap: f32,
    /// Effect gloof-systray-organic-drag.
    pub drag: Option<crate::systray::DragMotion>,
    pub hide_ms: f32,
    pub hide_easing: CubicBezier,
}

const fn rgba(hex: u32) -> Rgba {
    Rgba::new(
        ((hex >> 24) & 0xff) as f32 / 255.,
        ((hex >> 16) & 0xff) as f32 / 255.,
        ((hex >> 8) & 0xff) as f32 / 255.,
        (hex & 0xff) as f32 / 255.,
    )
}

const PRIMARY: Rgba = rgba(0xb853caff);

impl Default for Theme {
    /// Defaults resolved from the registry defaults alone, before the first
    /// `ToUi::Style`.
    fn default() -> Self {
        Self::from_style(&dock::defaults())
    }
}

impl Theme {
    /// Hard-coded fallback, last resort if a registry default failed to evaluate (never observed
    /// on the `loof-style` side) — the base used *inside* `from_style`, never `Self::default()`
    /// itself: no circularity.
    fn hardcoded_fallback() -> Self {
        Self {
            icon: 32.,
            icon_idle_opacity: 1.,
            padding: 0.,
            margin: 0.,
            radius: 10.,
            border: Border {
                width: 0.,
                color: Rgba::TRANSPARENT,
            },
            fill: Rgba::TRANSPARENT,
            shadow: Shadow {
                x: 0.,
                y: 0.,
                blur: 0.,
                spread: 0.,
                color: Rgba::TRANSPARENT,
            },
            letter: rgba(0xeceef299),
            text: rgba(0xeceef2ff),
            accent: PRIMARY,
            accent_hover: rgba(0xbe61ceff),
            accent_motion: rgba(0xc887d3ff),
            icon_inks: crate::bar_theme::IconInks::default(),
            gap: 12.,
            background: rgba(0x1b1d24e6),
            material: loof_style::Material::Off,
            blur_radius: 1.5,
            content_depth: 0.5,
            content_tone: 1.,
            veil: loof_shell_native::material_surface::SystemVeil::default(),
            frame_color: rgba(0xffffff1f),
            frame_widths: [1.; 4],
            frame_radius: [18.; 4],
            glass: crate::glass::Glass::default(),
            frame_shadow: Shadow {
                x: 0.,
                y: 0.,
                blur: 0.,
                spread: 0.,
                color: Rgba::TRANSPARENT,
            },
            pad: [10., 14., 14., 14.],
            edge_margin: 0.,
            extent: loof_style::DockExtent::Content,
            run: Indicator {
                color: PRIMARY,
                width: 4.,
                height: 4.,
                radius: 999.,
                offset: 2.,
                along: 0.,
                glow: PRIMARY,
                glow_blur: 6.,
            },
            counter: Counter {
                background: rgba(0x9934aaff),
                color: rgba(0xeceef2ff),
                text: 10.,
                padding: 4.,
                radius: 999.,
                offset: 2.,
                along: 0.,
                glow: Rgba::TRANSPARENT,
                glow_blur: 6.,
            },
            dots: Dots {
                color: PRIMARY,
                width: 4.,
                height: 4.,
                gap: 2.,
                angle: 0.,
            },
            separator: Separator::default(),
            common: Common::default(),
            previews: Previews::default(),
            tray: (32., 22., 7.),
            text_fit: crate::fit_text::TextFit::default(),
            icons: crate::bar_theme::IconPacks::default(),
            datetime_icon_gap: 6.,
            drag: None,
            focus: Focus {
                color: PRIMARY,
                width: 16.,
                height: 4.,
                offset: 2.,
                along: 0.,
                radius: 999.,
                glow: PRIMARY,
                glow_blur: 6.,
                slide_ms: 0.,
                slide_easing: CubicBezier(0., 0., 1., 1.),
                stretch_force: 0.,
                stretch_max: 1.,
                stretch_inertia: 0.1,
                squash_force: 0.,
                squash_min: 1.,
                open_hide_at: 1.,
            },
            hide_ms: 150.,
            hide_easing: CubicBezier::EASE,
        }
    }
}

/// A mark drawn over a surface whose text is `text`: `light` at `opacity` where that text
/// is light, as on a dark Theme, and black at the same opacity where it is dark, as on a light
/// Theme. The tray's hairline and insertion bar were written white for the night palette.
pub fn ink(text: Rgba, light: Rgba, opacity: f32) -> Rgba {
    let luminance = 0.2126 * text.r + 0.7152 * text.g + 0.0722 * text.b;
    if luminance >= 0.5 {
        faded(light, opacity)
    } else {
        faded(Rgba::new(0., 0., 0., 1.), opacity)
    }
}

/// `color-mix(in srgb, color calc(opacity × 100%), transparent)`.
pub fn faded(color: Rgba, opacity: f32) -> Rgba {
    Rgba {
        a: color.a * opacity.clamp(0., 1.),
        ..color
    }
}

/// `source` laid on `backdrop` ("over" compositing).
pub(crate) fn over(source: Rgba, backdrop: Rgba) -> Rgba {
    let a = source.a + backdrop.a * (1. - source.a);
    if a <= 0. {
        return Rgba::TRANSPARENT;
    }
    let mix = |s: f32, b: f32| (s * source.a + b * backdrop.a * (1. - source.a)) / a;
    Rgba::new(
        mix(source.r, backdrop.r),
        mix(source.g, backdrop.g),
        mix(source.b, backdrop.b),
        a,
    )
}

/// Arrival of the indicator in its slide (`arrival` of `moveFocusInd`).
pub const FOCUS_ARRIVAL: f32 = 0.86;

/// The focus indicator of a Dock whose Effect Dock app response has Follow set to `none` (once
/// the Effect Dock focus follow, off): the slide, the stretch and the squash are what the Dock has
/// without that motion (`base`, the registry defaults: the indicator jumps), whatever the Effect
/// wrote to the generic `dock.motion.focus-*` hooks. `read` is returned as it is while the Effect
/// is off (the hooks then hold the Theme's own values) or follows.
fn follow_gate(style: &Style, base: &Focus, read: Focus) -> Focus {
    let follows = app_response(style)
        .is_none_or(|effect| effect.follow == loof_style::FollowAnimation::Slide);
    if follows {
        return read;
    }
    Focus {
        slide_ms: base.slide_ms,
        slide_easing: base.slide_easing,
        stretch_force: base.stretch_force,
        stretch_max: base.stretch_max,
        stretch_inertia: base.stretch_inertia,
        squash_force: base.squash_force,
        squash_min: base.squash_min,
        open_hide_at: base.open_hide_at,
        ..read
    }
}

impl Theme {
    pub fn from_style(style: &Style) -> Self {
        let base = Self::hardcoded_fallback();
        let read = crate::style_reader::Reader::new(style);
        let item_fill = read.color(
            loof_registry::ids::DOCK_ITEMS_BACKGROUND_COLOR,
            Rgba::TRANSPARENT,
        );
        Self {
            icon: read.length(loof_registry::ids::DOCK_ITEMS_ICON_SIZE, base.icon),
            icon_idle_opacity: crate::icon_idle::clamp(read.number(
                loof_registry::ids::DOCK_MODULES_APPLICATIONS_ICONS_IDLE_OPACITY,
                base.icon_idle_opacity,
            )),
            padding: read.length(loof_registry::ids::DOCK_ITEMS_PADDING, base.padding),
            margin: read.length(loof_registry::ids::DOCK_ITEMS_MARGIN, base.margin),
            radius: read.length(loof_registry::ids::DOCK_ITEMS_RADIUS, base.radius),
            border: Border {
                width: read.length(loof_registry::ids::DOCK_ITEMS_BORDER_WIDTH, base.border.width),
                color: read.color(loof_registry::ids::DOCK_ITEMS_BORDER_COLOR, base.border.color),
            },
            fill: over(item_fill, read.color(loof_registry::ids::DOCK_ITEMS_COMPOSED_BACKGROUND, base.fill)),
            shadow: Shadow {
                x: 0.,
                y: read.length(loof_registry::ids::DOCK_ITEMS_SHADOW_Y, 2.),
                blur: read.length(loof_registry::ids::DOCK_ITEMS_SHADOW_BLUR, 12.),
                spread: 0.,
                color: read.color(loof_registry::ids::DOCK_ITEMS_SHADOW_COLOR, base.shadow.color),
            },
            letter: read.color(loof_registry::ids::DOCK_COMPOSED_MUTED_TEXT, base.letter),
            text: read.color(loof_registry::ids::PALETTE_SEMANTIC_TEXT, base.text),
            accent: read.color(loof_registry::ids::PALETTE_ACCENT_REST, base.accent),
            accent_hover: read.color(loof_registry::ids::PALETTE_ACCENT_HOVER, base.accent_hover),
            accent_motion: read.color(loof_registry::ids::PALETTE_ACCENT_MOTION, base.accent_motion),
            icon_inks: crate::bar_theme::IconInks::read(&read),
            gap: read.length(loof_registry::ids::DOCK_ITEMS_GAP, base.gap),
            // Always read, whatever the material retained: a declared id of the slice stays read
            // even in the branch that does not apply — see the "declared ⇔ read" test.
            background: {
                let material = read.material(
                    loof_registry::ids::DOCK_BACKGROUND_MATERIAL,
                    loof_style::Material::Off,
                );
                let composed =
                    read.color(loof_registry::ids::DOCK_FRAME_COMPOSED_BACKGROUND, base.background);
                let framed = read.color(loof_registry::ids::DOCK_BACKGROUND_COLOR, base.background);
                match material {
                    loof_style::Material::Off => composed,
                    _ => framed,
                }
            },
            material: read.material(loof_registry::ids::DOCK_BACKGROUND_MATERIAL, base.material),
            blur_radius: read.length(loof_registry::ids::DOCK_BACKGROUND_BLUR_RADIUS, base.blur_radius),
            content_depth: read
                .number(loof_registry::ids::DOCK_BACKGROUND_CONTENT_DEPTH, base.content_depth)
                .clamp(0., 1.),
            content_tone: read
                .number(loof_registry::ids::DOCK_BACKGROUND_CONTENT_TONE, base.content_tone)
                .clamp(0., 1.),
            veil: read.veil(dock::veil(), base.veil),
            frame_color: read.color(loof_registry::ids::DOCK_FRAME_BORDER_COLOR, base.frame_color),
            frame_widths: [
                read.length(loof_registry::ids::DOCK_FRAME_BORDER_WIDTH_TOP, base.frame_widths[0]),
                read.length(loof_registry::ids::DOCK_FRAME_BORDER_WIDTH_RIGHT, base.frame_widths[1]),
                read.length(loof_registry::ids::DOCK_FRAME_BORDER_WIDTH_BOTTOM, base.frame_widths[2]),
                read.length(loof_registry::ids::DOCK_FRAME_BORDER_WIDTH_LEFT, base.frame_widths[3]),
            ],
            frame_radius: [
                read.length(loof_registry::ids::DOCK_FRAME_RADIUS_TOP_LEFT, base.frame_radius[0]),
                read.length(loof_registry::ids::DOCK_FRAME_RADIUS_TOP_RIGHT, base.frame_radius[1]),
                read.length(loof_registry::ids::DOCK_FRAME_RADIUS_BOTTOM_RIGHT, base.frame_radius[2]),
                read.length(loof_registry::ids::DOCK_FRAME_RADIUS_BOTTOM_LEFT, base.frame_radius[3]),
            ],
            glass: crate::glass::Glass::from_style(style, dock::glass()),
            frame_shadow: read.shadow(loof_registry::ids::DOCK_FRAME_COMPOSED_SHADOW, base.frame_shadow),
            pad: [
                read.length(loof_registry::ids::DOCK_FRAME_PADDING_TOP, base.pad[0]),
                read.length(loof_registry::ids::DOCK_FRAME_PADDING_RIGHT, base.pad[1]),
                read.length(loof_registry::ids::DOCK_FRAME_PADDING_BOTTOM, base.pad[2]),
                read.length(loof_registry::ids::DOCK_FRAME_PADDING_LEFT, base.pad[3]),
            ],
            edge_margin: read.length(loof_registry::ids::DOCK_FRAME_EDGE_OFFSET_BOTTOM, base.edge_margin),
            extent: read.dock_extent(loof_registry::ids::DOCK_FRAME_EXTENT, base.extent),
            run: Indicator {
                color: read.color(loof_registry::ids::DOCK_MODULES_APPLICATIONS_INDICATORS_OPEN_WINDOW_COLOR, base.run.color),
                width: read.length(loof_registry::ids::DOCK_MODULES_APPLICATIONS_INDICATORS_OPEN_WINDOW_WIDTH, base.run.width),
                height: read.length(loof_registry::ids::DOCK_MODULES_APPLICATIONS_INDICATORS_OPEN_WINDOW_HEIGHT, base.run.height),
                radius: read.length(loof_registry::ids::DOCK_MODULES_APPLICATIONS_INDICATORS_OPEN_WINDOW_RADIUS, base.run.radius),
                offset: read.length(loof_registry::ids::DOCK_MODULES_APPLICATIONS_INDICATORS_OPEN_WINDOW_EDGE_OFFSET, base.run.offset),
                along: read.length(loof_registry::ids::DOCK_MODULES_APPLICATIONS_INDICATORS_OPEN_WINDOW_ALONG_EDGE_OFFSET, base.run.along),
                glow: read.color(loof_registry::ids::DOCK_MODULES_APPLICATIONS_INDICATORS_OPEN_WINDOW_SHADOW_COLOR, base.run.glow),
                glow_blur: read.length(loof_registry::ids::DOCK_MODULES_APPLICATIONS_INDICATORS_OPEN_WINDOW_SHADOW_BLUR, base.run.glow_blur),
            },
            counter: Counter {
                background: read.color(loof_registry::ids::DOCK_MODULES_APPLICATIONS_INDICATORS_COUNTER_BACKGROUND_COLOR, base.counter.background),
                color: read.color(loof_registry::ids::DOCK_MODULES_APPLICATIONS_INDICATORS_COUNTER_TEXT_COLOR, base.counter.color),
                text: read.length(loof_registry::ids::DOCK_MODULES_APPLICATIONS_INDICATORS_COUNTER_NUMBER_SIZE, base.counter.text),
                padding: read.length(loof_registry::ids::DOCK_MODULES_APPLICATIONS_INDICATORS_COUNTER_PADDING, base.counter.padding),
                radius: read.length(loof_registry::ids::DOCK_MODULES_APPLICATIONS_INDICATORS_COUNTER_RADIUS, base.counter.radius),
                offset: read.length(loof_registry::ids::DOCK_MODULES_APPLICATIONS_INDICATORS_COUNTER_EDGE_OFFSET, base.counter.offset),
                along: read.length(loof_registry::ids::DOCK_MODULES_APPLICATIONS_INDICATORS_COUNTER_ALONG_EDGE_OFFSET, base.counter.along),
                glow: read.color(loof_registry::ids::DOCK_MODULES_APPLICATIONS_INDICATORS_COUNTER_SHADOW_COLOR, base.counter.glow),
                glow_blur: read.length(loof_registry::ids::DOCK_MODULES_APPLICATIONS_INDICATORS_COUNTER_SHADOW_BLUR, base.counter.glow_blur),
            },
            dots: Dots {
                color: read.color(loof_registry::ids::DOCK_MODULES_APPLICATIONS_INDICATORS_COUNTER_DOT_COLOR, base.dots.color),
                width: read.length(loof_registry::ids::DOCK_MODULES_APPLICATIONS_INDICATORS_COUNTER_DOT_SIZE, base.dots.width),
                height: read.length(loof_registry::ids::DOCK_MODULES_APPLICATIONS_INDICATORS_COUNTER_DOT_HEIGHT, base.dots.height),
                gap: read.length(loof_registry::ids::DOCK_MODULES_APPLICATIONS_INDICATORS_COUNTER_DOT_GAP, base.dots.gap),
                angle: read.number(loof_registry::ids::DOCK_MODULES_APPLICATIONS_INDICATORS_COUNTER_DOT_ANGLE, base.dots.angle),
            },
            separator: Separator::from_style(style, "dock"),
            common: Common::from_style(style, "dock"),
            previews: Previews::from_style(style),
            tray: (
                read.length(loof_registry::ids::DOCK_MODULES_TRAY_SIZE, base.tray.0),
                read.length(loof_registry::ids::DOCK_MODULES_TRAY_ICON_SIZE, base.tray.1),
                read.length(loof_registry::ids::DOCK_MODULES_TRAY_GAP, base.tray.2),
            ),
            icons: crate::bar_theme::IconPacks::read_dock(&read, base.icons),
            datetime_icon_gap: read.length(
                loof_registry::ids::DOCK_MODULES_DATETIME_ICON_GAP,
                base.datetime_icon_gap,
            ),
            text_fit: crate::fit_text::TextFit {
                size: read.length(loof_registry::ids::DOCK_MODULES_TEXT_SIZE, base.text_fit.size),
                min_size: read
                    .length(loof_registry::ids::DOCK_MODULES_TEXT_MIN_SIZE, base.text_fit.min_size),
                max_lines: read
                    .number(loof_registry::ids::DOCK_MODULES_TEXT_MAX_LINES, base.text_fit.max_lines as f32)
                    .round()
                    .max(1.) as usize,
            },
            drag: crate::systray::DragMotion::from_style(style).or_else(|| organic_tray_drag(style)),
            focus: follow_gate(style, &base.focus, Focus {
                color: read.color(loof_registry::ids::DOCK_MODULES_APPLICATIONS_INDICATORS_FOCUS_COLOR, base.focus.color),
                width: read.length(loof_registry::ids::DOCK_MODULES_APPLICATIONS_INDICATORS_FOCUS_WIDTH, base.focus.width),
                height: read.length(loof_registry::ids::DOCK_MODULES_APPLICATIONS_INDICATORS_FOCUS_HEIGHT, base.focus.height),
                offset: read.length(loof_registry::ids::DOCK_MODULES_APPLICATIONS_INDICATORS_FOCUS_EDGE_OFFSET, base.focus.offset),
                along: read.length(loof_registry::ids::DOCK_MODULES_APPLICATIONS_INDICATORS_FOCUS_ALONG_EDGE_OFFSET, base.focus.along),
                radius: read.length(loof_registry::ids::DOCK_MODULES_APPLICATIONS_INDICATORS_FOCUS_RADIUS, base.focus.radius),
                glow: read.color(loof_registry::ids::DOCK_MODULES_APPLICATIONS_INDICATORS_FOCUS_SHADOW_COLOR, base.focus.glow),
                glow_blur: read.length(loof_registry::ids::DOCK_MODULES_APPLICATIONS_INDICATORS_FOCUS_SHADOW_BLUR, base.focus.glow_blur),
                slide_ms: read.duration(loof_registry::ids::DOCK_MOTION_FOCUS_SLIDE_DURATION, base.focus.slide_ms),
                slide_easing: read.easing(loof_registry::ids::DOCK_MOTION_FOCUS_SLIDE_EASING, base.focus.slide_easing),
                stretch_force: read
                    .number(loof_registry::ids::DOCK_MOTION_FOCUS_STRETCH_FORCE, base.focus.stretch_force)
                    .max(0.),
                stretch_max: read
                    .number(loof_registry::ids::DOCK_MOTION_FOCUS_STRETCH_MAX, base.focus.stretch_max)
                    .max(1.),
                stretch_inertia: read
                    .number(loof_registry::ids::DOCK_MOTION_FOCUS_STRETCH_INERTIA, base.focus.stretch_inertia)
                    .clamp(0.1, FOCUS_ARRIVAL - 0.08),
                squash_force: read
                    .number(loof_registry::ids::DOCK_MOTION_FOCUS_SQUASH_FORCE, base.focus.squash_force)
                    .max(0.),
                squash_min: read
                    .number(loof_registry::ids::DOCK_MOTION_FOCUS_SQUASH_MIN, base.focus.squash_min)
                    .clamp(0.1, 1.),
                open_hide_at: read
                    .number(
                        loof_registry::ids::DOCK_MOTION_FOCUS_SLIDE_HIDE_OPEN_INDICATOR_AT_PERCENT,
                        base.focus.open_hide_at * 100.,
                    )
                    .clamp(0., 100.)
                    / 100.,
            }),
            hide_ms: read.duration(loof_registry::ids::DOCK_MOTION_AUTO_HIDE_DURATION, base.hide_ms),
            hide_easing: read.easing(loof_registry::ids::DOCK_MOTION_AUTO_HIDE_EASING, base.hide_easing),
        }
    }

    /// Side of the `.ic`: icon, padding and border (`box-sizing: content-box`).
    pub fn size(&self) -> f32 {
        self.icon + 2. * (self.padding + self.border.width)
    }

    /// How far a ring may go from an icon without leaving the capsule or reaching a neighbour: the
    /// half of the free space between two icons, or from an icon to the edge of the capsule if
    /// that is less. Nothing, if the Dock is flush.
    pub fn ring_room(&self) -> f32 {
        let between = self.margin + self.gap / 2.;
        let capsule = self.margin + self.pad.iter().copied().fold(f32::MAX, f32::min);
        between.min(capsule).max(0.)
    }

    /// The thickest side of the border: the one scalar of a place that is not tied to a side (the
    /// band Pick outlines).
    pub fn widest_frame_width(&self) -> f32 {
        self.frame_widths.into_iter().fold(0., f32::max)
    }

    /// The largest corner: the one radius of an effect that takes a single one (Pick and Carve
    /// outline a Dock with it, as they do a Bar).
    pub fn widest_frame_radius(&self) -> f32 {
        self.frame_radius.into_iter().fold(0., f32::max)
    }

    /// What the border takes of the capsule across the edge: its two faces (top and bottom).
    pub fn frame_across(&self) -> f32 {
        self.frame_widths[0] + self.frame_widths[2]
    }

    /// Step between two item centers at rest.
    pub fn stride(&self) -> f32 {
        self.size() + 2. * self.margin + self.gap
    }

    /// Height of the capsule at rest (padding, item, border).
    pub fn capsule_height(&self) -> f32 {
        self.pad[0] + self.pad[2] + self.size() + 2. * self.margin + self.frame_across()
    }

    /// Distance between the screen edge and the items' screen edge.
    pub fn edge_inset(&self, top: bool) -> f32 {
        self.edge_margin
            + if top {
                self.frame_widths[0] + self.pad[0]
            } else {
                self.frame_widths[2] + self.pad[2]
            }
            + self.margin
    }
}

/// The halo a Glow draws around an icon whose application asks for attention (the Effect
/// gloof-dock-attention until it was merged into Dock app response): its colour and its blur radius, in
/// logical pixels. The Dock builds the blurred silhouette of every icon for it, once, and only while
/// the halo is what tells attention ([`AppResponse::glow`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glow {
    pub color: Rgba,
    pub blur: f32,
}

/// The Unpin and Ungroup situations of the Effect gloof-dock-app-response (once
/// the Effect gloof-dock-unpin): how an icon unpinned vanishes, how a group comes apart when it is
/// ungrouped, and the colour, duration in milliseconds, number of particles and how far they
/// travel. A situation set to `None` only fades, as without the Effect. See
/// [`AppResponse::unpin_effect`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Unpin {
    pub unpin: loof_style::UnpinAnimation,
    pub ungroup: loof_style::UngroupAnimation,
    pub color: Rgba,
    pub duration_ms: f32,
    pub particles: u32,
    pub spread: f32,
}

/// The animations of the active Effect, or `None`: without the Effect, an icon dragged off the Dock
/// only fades.
pub fn unpin(style: &Style) -> Option<Unpin> {
    app_response(style).map(|effect| effect.unpin_effect())
}

/// Effect gloof-dock-app-response: how a Dock icon answers a launch until the
/// application's window appears, a click on an application that is already open, a window of its
/// application disappearing, an icon or a group that leaves the Dock (unpinned, ungrouped), and an
/// application that asks for attention. Every situation chooses its own animation, and any of them
/// may be none. Three parameters are common to all of them but Attention: the intensity, which scales every travel and size (the hop of a Bounce, the swell
/// of a Pulse, the rise of a Rise, the spread of a Ripple, the arc of an Orbit, the sinking of a Press,
/// the shrinking of a Deflate, and how far the particles of an Unpin travel), the duration in
/// milliseconds of one launch hop or pulse, from which the cycles of the other launches and the
/// durations of the focus, close, unpin and ungroup follow (`loof_style::motion::tempo`), and the
/// colour of the Pulse halo, of the ring of a Ripple or an Orbit and of the smoke and sparks of an
/// Unpin. Besides: how long, in seconds, a launch waits for the window, and the number and spread of
/// the particles of an Unpin or an Ungroup. Attention has its own colour (primary-200, the call), its
/// period in milliseconds (one beat per period) and the blur radius of its Glow; the intensity scales
/// what it moves, not the halo or the dot. The curves are `loof_style::motion`'s, shared with
/// Settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AppResponse {
    pub launch: loof_style::LaunchAnimation,
    pub focus: loof_style::FocusAnimation,
    pub close: loof_style::CloseAnimation,
    pub unpin: loof_style::UnpinAnimation,
    pub ungroup: loof_style::UngroupAnimation,
    pub attention: loof_style::AttentionAnimation,
    /// Whether the focus indicator glides (Follow). Its tuning is not here: the Effect writes
    /// it to the generic `dock.motion.focus-*` hooks, which [`Theme::from_style`] reads.
    pub follow: loof_style::FollowAnimation,
    pub intensity: f32,
    pub color: Rgba,
    pub duration_ms: f32,
    pub timeout_s: f32,
    pub particles: u32,
    /// The spread of the Effect, before the intensity multiplies it.
    pub spread: f32,
    /// The colour of the halo, the ring and the dot that tell attention.
    pub attention_color: Rgba,
    /// The period of the attention animation, in milliseconds.
    pub attention_period_ms: f32,
    /// The blur radius of the halo of a Glow, in logical pixels.
    pub attention_glow: f32,
}

impl Default for AppResponse {
    /// The Effect at its manifest defaults.
    fn default() -> Self {
        Self {
            launch: loof_style::LaunchAnimation::Bounce,
            focus: loof_style::FocusAnimation::Press,
            close: loof_style::CloseAnimation::Deflate,
            unpin: loof_style::UnpinAnimation::Poof,
            ungroup: loof_style::UngroupAnimation::Dislock,
            attention: loof_style::AttentionAnimation::Glow,
            follow: loof_style::FollowAnimation::Slide,
            intensity: 1.,
            color: Rgba::new(200. / 255., 135. / 255., 211. / 255., 1.),
            duration_ms: 600.,
            timeout_s: 10.,
            particles: 7,
            spread: 30.,
            attention_color: Rgba::new(218. / 255., 185. / 255., 223. / 255., 1.),
            attention_period_ms: loof_style::motion::ATTENTION_PERIOD_MS,
            attention_glow: 13.,
        }
    }
}

/// How far a launch moves the icon at intensity 1, in logical pixels: the height of a hop, or how
/// much the icon swells.
pub const LAUNCH_HEIGHT: f32 = loof_style::motion::LAUNCH_UNIT;

impl AppResponse {
    /// How far a launch moves the icon: [`LAUNCH_HEIGHT`] scaled by the intensity.
    pub fn launch_height(&self) -> f32 {
        LAUNCH_HEIGHT * self.intensity
    }

    /// How fast every answer runs against its reference time (see `dock_response::tempo`).
    pub fn tempo(&self) -> f32 {
        crate::dock_response::tempo(self.duration_ms)
    }

    /// The pure motion of this Effect (`loof_style::motion`), for a ring that may go `room` logical
    /// pixels away from the icon.
    pub fn motion(&self, room: f32) -> loof_style::motion::Response {
        loof_style::motion::Response::new(self.intensity, self.duration_ms).within(room)
    }

    /// The attention animation the Dock really draws, for a ring that may go `room` logical pixels
    /// from the icon and `reduced` motion (Windows animations off): a steady mark, never nothing
    /// (`loof_style::AttentionAnimation::drawn`).
    pub fn attention_drawn(&self, room: f32, reduced: bool) -> loof_style::AttentionAnimation {
        self.attention.drawn(room, reduced)
    }

    /// The halo the Dock builds the images of its icons for: the attention animation drawn is a Glow
    /// (chosen, or standing for another one that cannot move or has no room: a steady halo).
    pub fn glow(&self, room: f32, reduced: bool) -> Option<Glow> {
        (self.attention_drawn(room, reduced) == loof_style::AttentionAnimation::Glow).then_some(
            Glow {
                color: self.attention_color,
                blur: self.attention_glow,
            },
        )
    }

    /// The Unpin and Ungroup situations: their animations, in the common colour, for the share of
    /// the common duration that an Unpin takes (520 ms at 600), the particles, and the spread that
    /// the intensity multiplies.
    pub fn unpin_effect(&self) -> Unpin {
        let motion = self.motion(loof_style::motion::RING_REACH);
        Unpin {
            unpin: self.unpin,
            ungroup: self.ungroup,
            color: self.color,
            duration_ms: motion.unpin_ms(),
            particles: self.particles,
            spread: motion
                .vanishing((0., 0.), 0., self.particles, self.spread)
                .spread,
        }
    }
}

/// The feedback of the active Effect, or `None`: without the Effect, an icon stays still on a
/// launch, a click and a closed window, and only fades when it leaves the Dock.
pub fn app_response(style: &Style) -> Option<AppResponse> {
    use loof_registry::ids::{
        EFFECTS_DOCK_APP_RESPONSE_ATTENTION, EFFECTS_DOCK_APP_RESPONSE_ATTENTION_COLOR,
        EFFECTS_DOCK_APP_RESPONSE_ATTENTION_GLOW, EFFECTS_DOCK_APP_RESPONSE_ATTENTION_PERIOD,
        EFFECTS_DOCK_APP_RESPONSE_CLOSE, EFFECTS_DOCK_APP_RESPONSE_COLOR,
        EFFECTS_DOCK_APP_RESPONSE_DURATION, EFFECTS_DOCK_APP_RESPONSE_FOCUS,
        EFFECTS_DOCK_APP_RESPONSE_FOLLOW, EFFECTS_DOCK_APP_RESPONSE_INTENSITY,
        EFFECTS_DOCK_APP_RESPONSE_LAUNCH, EFFECTS_DOCK_APP_RESPONSE_PARTICLES,
        EFFECTS_DOCK_APP_RESPONSE_SPREAD, EFFECTS_DOCK_APP_RESPONSE_TIMEOUT,
        EFFECTS_DOCK_APP_RESPONSE_UNGROUP, EFFECTS_DOCK_APP_RESPONSE_UNPIN,
    };
    let launch = match style.get(EFFECTS_DOCK_APP_RESPONSE_LAUNCH)? {
        Value::LaunchAnimation(launch) => launch,
        _ => return None,
    };
    let focus = match style.get(EFFECTS_DOCK_APP_RESPONSE_FOCUS)? {
        Value::FocusAnimation(focus) => focus,
        _ => return None,
    };
    let close = match style.get(EFFECTS_DOCK_APP_RESPONSE_CLOSE)? {
        Value::CloseAnimation(close) => close,
        _ => return None,
    };
    let unpin = match style.get(EFFECTS_DOCK_APP_RESPONSE_UNPIN)? {
        Value::UnpinAnimation(unpin) => unpin,
        _ => return None,
    };
    let ungroup = match style.get(EFFECTS_DOCK_APP_RESPONSE_UNGROUP)? {
        Value::UngroupAnimation(ungroup) => ungroup,
        _ => return None,
    };
    let attention = match style.get(EFFECTS_DOCK_APP_RESPONSE_ATTENTION)? {
        Value::AttentionAnimation(attention) => attention,
        _ => return None,
    };
    let follow = match style.get(EFFECTS_DOCK_APP_RESPONSE_FOLLOW)? {
        Value::FollowAnimation(follow) => follow,
        _ => return None,
    };
    let attention_color = match style.get(EFFECTS_DOCK_APP_RESPONSE_ATTENTION_COLOR)? {
        Value::Color(color) => color,
        _ => return None,
    };
    let attention_period_ms = match style.get(EFFECTS_DOCK_APP_RESPONSE_ATTENTION_PERIOD)? {
        Value::Number(ms) => ms.clamp(200., 5_000.),
        _ => return None,
    };
    let attention_glow = match style.get(EFFECTS_DOCK_APP_RESPONSE_ATTENTION_GLOW)? {
        Value::Length(glow) => glow.clamp(2., 32.),
        _ => return None,
    };
    let intensity = match style.get(EFFECTS_DOCK_APP_RESPONSE_INTENSITY)? {
        Value::Number(intensity) => intensity.clamp(0.5, 2.),
        _ => return None,
    };
    let color = match style.get(EFFECTS_DOCK_APP_RESPONSE_COLOR)? {
        Value::Color(color) => color,
        _ => return None,
    };
    let duration_ms = match style.get(EFFECTS_DOCK_APP_RESPONSE_DURATION)? {
        Value::Number(ms) => ms.clamp(300., 1_500.),
        _ => return None,
    };
    let timeout_s = match style.get(EFFECTS_DOCK_APP_RESPONSE_TIMEOUT)? {
        Value::Number(seconds) => seconds.clamp(2., 30.),
        _ => return None,
    };
    let particles = match style.get(EFFECTS_DOCK_APP_RESPONSE_PARTICLES)? {
        Value::Number(particles) => particles.round().clamp(3., 14.) as u32,
        _ => return None,
    };
    let spread = match style.get(EFFECTS_DOCK_APP_RESPONSE_SPREAD)? {
        Value::Length(spread) => spread.clamp(8., 96.),
        _ => return None,
    };
    Some(AppResponse {
        launch,
        focus,
        close,
        unpin,
        ungroup,
        attention,
        follow,
        intensity,
        color,
        duration_ms,
        timeout_s,
        particles,
        spread,
        attention_color,
        attention_period_ms,
        attention_glow,
    })
}

/// What the Effect Dock organic motion chose for the magnification wave and for the drag of the
/// icons (once the Effects Dock magnification and Dock organic drag), `None` for either one
/// while the Effect is inactive: the generic `dock.motion.wave.*` and `dock.motion.drag.*` hooks then
/// hold what the Theme gives them, and are read as they are.
fn organic_motion_choices(
    style: &Style,
) -> (
    Option<loof_style::MagnificationAnimation>,
    Option<loof_style::DragAnimation>,
) {
    use loof_registry::ids::{
        EFFECTS_DOCK_ORGANIC_MOTION_DRAG, EFFECTS_DOCK_ORGANIC_MOTION_MAGNIFICATION,
    };
    (
        match style.get(EFFECTS_DOCK_ORGANIC_MOTION_MAGNIFICATION) {
            Some(Value::MagnificationAnimation(choice)) => Some(choice),
            _ => None,
        },
        match style.get(EFFECTS_DOCK_ORGANIC_MOTION_DRAG) {
            Some(Value::DragAnimation(choice)) => Some(choice),
            _ => None,
        },
    )
}

/// The drag of the icons. With Drag set to `none` by the Effect Dock organic motion (once the
/// Effect Dock organic drag, off), the Dock moves as it has without that motion: the icon follows the
/// pointer directly, whatever the Effect wrote to the generic `dock.motion.drag.*` hooks (they are
/// read as the registry defaults).
pub fn organic(style: &Style) -> Organic {
    let read = organic_from(style);
    match organic_motion_choices(style).1 {
        Some(loof_style::DragAnimation::None) => organic_from(&loof_style::dock::defaults()),
        _ => read,
    }
}

fn organic_from(style: &Style) -> Organic {
    let base = Organic::default();
    let read = crate::style_reader::Reader::new(style);
    let enabled = read.number(loof_registry::ids::DOCK_MOTION_DRAG_ORGANIC_ENABLED, 1.) >= 0.5;
    // Always read, even with the switch off: a declared id of the slice stays read when the setting
    // does not apply — see the "declared ⇔ read" test.
    let pickup_scale = read.number(loof_registry::ids::DOCK_MOTION_DRAG_LIFT, base.pickup_scale);
    let rise = read.length(loof_registry::ids::DOCK_MOTION_DRAG_RISE, base.rise);
    let tilt = read.number(loof_registry::ids::DOCK_MOTION_DRAG_TILT, base.tilt);
    let tilt_limit = read.number(
        loof_registry::ids::DOCK_MOTION_DRAG_TILT_MAX,
        base.tilt_limit,
    );
    Organic {
        enabled,
        pickup_scale: if enabled { pickup_scale } else { 1. },
        rise: if enabled { rise } else { 0. },
        spring: read.number(loof_registry::ids::DOCK_MOTION_DRAG_SPRING, base.spring),
        momentum: read.number(loof_registry::ids::DOCK_MOTION_DRAG_DAMP, base.momentum),
        tilt: if enabled { tilt } else { 0. },
        tilt_limit: if enabled { tilt_limit } else { 0. },
        pop_ms: read.duration(
            loof_registry::ids::DOCK_MOTION_DRAG_POP_DURATION,
            base.pop_ms,
        ),
        pop_easing: read.easing(
            loof_registry::ids::DOCK_MOTION_DRAG_POP_EASING,
            base.pop_easing,
        ),
        relax_ms: read.duration(
            loof_registry::ids::DOCK_MOTION_DRAG_RELAX_DURATION,
            base.relax_ms,
        ),
        relax_easing: read.easing(
            loof_registry::ids::DOCK_MOTION_DRAG_RELAX_EASING,
            base.relax_easing,
        ),
        // The grouping gesture works without the Effect: only its animation comes from it.
        group_dwell_ms: read
            .duration(
                loof_registry::ids::DOCK_MOTION_DRAG_GROUP_DWELL,
                base.group_dwell_ms,
            )
            .max(0.),
        group_scale: read
            .number(
                loof_registry::ids::DOCK_MOTION_DRAG_GROUP_SCALE,
                base.group_scale,
            )
            .max(1.),
        group_ms: read
            .duration(
                loof_registry::ids::DOCK_MOTION_DRAG_GROUP_DURATION,
                base.group_ms,
            )
            .max(0.),
        group_easing: read.easing(
            loof_registry::ids::DOCK_MOTION_DRAG_GROUP_EASING,
            base.group_easing,
        ),
    }
}

/// The drag of a Dock's systray: Dock organic motion moves its icons as it moves the Dock's,
/// with what it chose for them brought to the size of a tray cell (the Dock's lift of 2 is the
/// tray's 1.22, its rise of 12 px an arc of 6 px). `None` while the Effect is off on the Dock or its
/// Drag is `none`: the icon then follows the pointer directly. The Effect Bar systray drag motion,
/// when a Dock's style declares it, comes first.
fn organic_tray_drag(style: &Style) -> Option<crate::systray::DragMotion> {
    if organic_motion_choices(style).1 != Some(loof_style::DragAnimation::Organic) {
        return None;
    }
    let organic = organic(style);
    if !organic.enabled {
        return None;
    }
    let read = crate::style_reader::Reader::new(style);
    let tint = read.color(loof_registry::ids::PALETTE_ACCENT_MOTION, rgba(0xc887d3ff));
    let lift = (organic.pickup_scale - 1.).max(0.);
    let settle = organic.relax_ms.max(0.);
    Some(crate::systray::DragMotion {
        pickup_scale: 1. + lift * 0.22,
        ghost_background: Rgba::new(1., 1., 1., 0.055),
        ghost_radius: 6.,
        lift_ms: organic.pop_ms.max(0.) * 0.4,
        drop_ms: settle,
        drop_arc: organic.rise.max(0.) / 2.,
        neighbor_ms: settle,
        landing_ms: settle * 1.4,
        bounce_scale: 1. + lift * 0.16,
        glow_color: tint,
        glow: 10.,
        indicator_color: tint,
        indicator_glow: 6.,
        insertion_ms: settle * 0.75,
    })
}

/// The magnification wave. With Magnification set to `none` by the Effect Dock organic motion (once
/// the Effect Dock magnification, off), the icons keep their size under the pointer: the scale
/// and the range are the registry defaults (a scale of 1), whatever the Effect wrote to
/// `dock.motion.wave.*`. The duration and the easing of the wave are not the Effect's: they are read
/// as they are.
pub fn magnification(style: &Style) -> Magnification {
    let read = magnification_from(style);
    match organic_motion_choices(style).0 {
        Some(loof_style::MagnificationAnimation::None) => {
            let off = magnification_from(&loof_style::dock::defaults());
            Magnification {
                scale: off.scale,
                range: off.range,
                // The background that follows the magnified icons is the wave's too.
                follow: off.follow,
                margin: off.margin,
                smoothness: off.smoothness,
                ..read
            }
        }
        _ => read,
    }
}

fn magnification_from(style: &Style) -> Magnification {
    let base = Magnification::default();
    let read = crate::style_reader::Reader::new(style);
    Magnification {
        scale: read
            .number(loof_registry::ids::DOCK_MOTION_WAVE_SCALE, base.scale)
            .max(1.),
        range: read
            .length(loof_registry::ids::DOCK_MOTION_WAVE_RANGE, base.range)
            .max(1.),
        duration_ms: read.duration(
            loof_registry::ids::DOCK_MOTION_WAVE_DURATION,
            base.duration_ms,
        ),
        easing: read.easing(loof_registry::ids::DOCK_MOTION_WAVE_EASING, base.easing),
        follow: read.number(
            loof_registry::ids::DOCK_MOTION_WAVE_FOLLOW,
            f32::from(u8::from(base.follow)),
        ) >= 0.5,
        margin: read
            .length(loof_registry::ids::DOCK_MOTION_WAVE_MARGIN, base.margin)
            .clamp(0., 24.),
        smoothness: read
            .number(
                loof_registry::ids::DOCK_MOTION_WAVE_SMOOTHNESS,
                base.smoothness,
            )
            .clamp(0.3, 2.),
    }
}

/// What the Effect Liquid sets of the liquid the icons float on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LiquidSettings {
    /// The character: its share of the water's motion that the icons take.
    pub character: loof_style::DockLiquid,
    /// How much the icons take of that motion (0 to 4).
    pub amount: f32,
    /// The physics of the surface, held within what keeps it stable.
    pub physics: loof_style::fluid::SurfaceParams,
    /// The share of the glint of the glass that shows, 0 to 1: the light the slopes of the waves
    /// catch on the body of the Dock.
    pub highlights: f32,
    /// The pointer's wake on a Bar, multipliers of its strength and of its width: 1 on a
    /// Dock, which has none.
    pub wake_strength: f32,
    pub wake_width: f32,
}

/// The liquid of the active Effect, or `None`: without the Effect the icons only move as the other
/// animations tell them to.
pub fn liquid(style: &Style) -> Option<LiquidSettings> {
    use loof_registry::ids::{
        DOCK_MOTION_LIQUID_AMOUNT, DOCK_MOTION_LIQUID_CHARACTER, DOCK_MOTION_LIQUID_DAMPING,
        DOCK_MOTION_LIQUID_ENABLED, DOCK_MOTION_LIQUID_HIGHLIGHTS, DOCK_MOTION_LIQUID_STIFFNESS,
        DOCK_MOTION_LIQUID_VISCOSITY, DOCK_MOTION_LIQUID_WAVE_SPEED,
    };
    liquid_of(
        style,
        &LiquidIds {
            enabled: DOCK_MOTION_LIQUID_ENABLED,
            character: DOCK_MOTION_LIQUID_CHARACTER,
            amount: DOCK_MOTION_LIQUID_AMOUNT,
            stiffness: DOCK_MOTION_LIQUID_STIFFNESS,
            wave_speed: DOCK_MOTION_LIQUID_WAVE_SPEED,
            damping: DOCK_MOTION_LIQUID_DAMPING,
            viscosity: DOCK_MOTION_LIQUID_VISCOSITY,
            highlights: DOCK_MOTION_LIQUID_HIGHLIGHTS,
            wake: None,
        },
    )
}

/// The registry ids a surface reads its liquid from: the Dock's `dock.motion.liquid.*`, the Bar's
/// `bar.motion.liquid.*`. The Effect Liquid writes both from the same parameters.
pub struct LiquidIds {
    pub enabled: &'static str,
    pub character: &'static str,
    pub amount: &'static str,
    pub stiffness: &'static str,
    pub wave_speed: &'static str,
    pub damping: &'static str,
    pub viscosity: &'static str,
    pub highlights: &'static str,
    /// The Wake strength and width: a Bar's only, a Dock has no wake.
    pub wake: Option<(&'static str, &'static str)>,
}

/// The liquid `style` holds under `ids`, or `None` while the Effect is not applied there.
pub fn liquid_of(style: &Style, ids: &LiquidIds) -> Option<LiquidSettings> {
    use loof_style::fluid::SurfaceParams;
    let read = crate::style_reader::Reader::new(style);
    let water = SurfaceParams::WATER;
    // Everything is read even with the Effect off: a declared id of the slice stays read when the
    // setting does not apply (see the "declared ⇔ read" test).
    let enabled = read.number(ids.enabled, 0.) >= 0.5;
    let character = read.dock_liquid(ids.character, loof_style::DockLiquid::Water);
    let amount = read
        .number(ids.amount, 1.)
        .clamp(0., loof_style::liquid::AMOUNT_MAX);
    let physics = SurfaceParams::from_controls(
        read.number(ids.stiffness, water.stiffness),
        read.number(ids.wave_speed, water.wave_speed()),
        read.number(ids.damping, water.damping),
        read.number(ids.viscosity, water.smoothing),
    );
    let highlights = loof_style::liquid::held_highlights(
        read.number(ids.highlights, loof_style::liquid::HIGHLIGHTS_DEFAULT),
    );
    let (wake_strength, wake_width) = ids.wake.map_or((1., 1.), |(strength, width)| {
        (
            loof_style::liquid::held_wake_strength(
                read.number(strength, loof_style::liquid::WAKE_DEFAULT),
            ),
            loof_style::liquid::held_wake_width(
                read.number(width, loof_style::liquid::WAKE_DEFAULT),
            ),
        )
    });
    enabled.then_some(LiquidSettings {
        character,
        amount,
        physics,
        highlights,
        wake_strength,
        wake_width,
    })
}

/// Registry color for GPUI.
pub fn color(value: Rgba) -> gpui::Rgba {
    gpui::Rgba {
        r: value.r,
        g: value.g,
        b: value.b,
        a: value.a,
    }
}

// ---- Blend --------------------------------------------------------------------------------
//
// Every impl destructures the whole struct, without `..`: a field added later does not compile until
// its channel is chosen. Painted lengths follow the size channel (>= 0; the signed ones are plain),
// what places the surface against the screen edge is bounded, colours and opacities follow the
// colour channel, and what is not painted (kinds, motion parameters) is picked once at half.

impl Blend for Border {
    fn blend(&self, to: &Self, mix: Mix) -> Self {
        let Self { width, color } = self;
        Self {
            width: tween::length(*width, to.width, mix),
            color: tween::color(*color, to.color, mix),
        }
    }
}

impl Blend for Shadow {
    fn blend(&self, to: &Self, mix: Mix) -> Self {
        let Self {
            x,
            y,
            blur,
            spread,
            color,
        } = self;
        Self {
            // Offsets and spread may be negative: no clamp.
            x: tween::signed(*x, to.x, mix),
            y: tween::signed(*y, to.y, mix),
            blur: tween::length(*blur, to.blur, mix),
            spread: tween::signed(*spread, to.spread, mix),
            color: tween::color(*color, to.color, mix),
        }
    }
}

impl Blend for loof_shell_native::material_surface::SystemVeil {
    fn blend(&self, to: &Self, mix: Mix) -> Self {
        let Self {
            color,
            strength,
            depth,
        } = self;
        Self {
            color: tween::pick(color, &to.color, mix),
            strength: tween::unit(*strength, to.strength, mix),
            depth: tween::unit(*depth, to.depth, mix),
        }
    }
}

impl Blend for crate::glass::Glass {
    fn blend(&self, to: &Self, mix: Mix) -> Self {
        let Self {
            grain_opacity,
            grain_size,
            grain_grey,
        } = self;
        // The image of the grain is rendered for each distinct value (and its noise tile for each
        // distinct size): a blend takes a bounded number of opacities and picks the size.
        let stepped = tween::stepped(mix);
        Self {
            grain_opacity: tween::unit(*grain_opacity, to.grain_opacity, stepped),
            grain_size: tween::pick(grain_size, &to.grain_size, mix),
            grain_grey: tween::pick(grain_grey, &to.grain_grey, mix),
        }
    }
}

impl Blend for crate::fit_text::TextFit {
    fn blend(&self, to: &Self, mix: Mix) -> Self {
        let Self {
            size,
            min_size,
            max_lines,
        } = self;
        Self {
            size: tween::length(*size, to.size, mix),
            min_size: tween::length(*min_size, to.min_size, mix),
            max_lines: tween::pick(max_lines, &to.max_lines, mix),
        }
    }
}

impl Blend for Indicator {
    fn blend(&self, to: &Self, mix: Mix) -> Self {
        let Self {
            color,
            width,
            height,
            radius,
            offset,
            along,
            glow,
            glow_blur,
        } = self;
        Self {
            color: tween::color(*color, to.color, mix),
            width: tween::length(*width, to.width, mix),
            height: tween::length(*height, to.height, mix),
            radius: tween::length(*radius, to.radius, mix),
            offset: tween::signed(*offset, to.offset, mix),
            along: tween::signed(*along, to.along, mix),
            glow: tween::color(*glow, to.glow, mix),
            glow_blur: tween::length(*glow_blur, to.glow_blur, mix),
        }
    }
}

impl Blend for Counter {
    fn blend(&self, to: &Self, mix: Mix) -> Self {
        let Self {
            background,
            color,
            text,
            padding,
            radius,
            offset,
            along,
            glow,
            glow_blur,
        } = self;
        Self {
            background: tween::color(*background, to.background, mix),
            color: tween::color(*color, to.color, mix),
            text: tween::length(*text, to.text, mix),
            padding: tween::length(*padding, to.padding, mix),
            radius: tween::length(*radius, to.radius, mix),
            offset: tween::signed(*offset, to.offset, mix),
            along: tween::signed(*along, to.along, mix),
            glow: tween::color(*glow, to.glow, mix),
            glow_blur: tween::length(*glow_blur, to.glow_blur, mix),
        }
    }
}

impl Blend for Dots {
    fn blend(&self, to: &Self, mix: Mix) -> Self {
        let Self {
            color,
            width,
            height,
            gap,
            angle,
        } = self;
        Self {
            color: tween::color(*color, to.color, mix),
            width: tween::length(*width, to.width, mix),
            height: tween::length(*height, to.height, mix),
            gap: tween::length(*gap, to.gap, mix),
            // A signed tilt in degrees.
            angle: tween::signed(*angle, to.angle, mix),
        }
    }
}

impl Blend for Separator {
    fn blend(&self, to: &Self, mix: Mix) -> Self {
        let Self {
            width,
            height,
            radius,
            color,
            border_width,
            border,
            glow,
            glow_blur,
        } = self;
        Self {
            width: tween::length(*width, to.width, mix),
            height: tween::length(*height, to.height, mix),
            radius: tween::length(*radius, to.radius, mix),
            color: tween::color(*color, to.color, mix),
            border_width: tween::length(*border_width, to.border_width, mix),
            border: tween::color(*border, to.border, mix),
            glow: tween::color(*glow, to.glow, mix),
            glow_blur: tween::length(*glow_blur, to.glow_blur, mix),
        }
    }
}

impl Blend for Common {
    fn blend(&self, to: &Self, mix: Mix) -> Self {
        let Self {
            radius,
            padding,
            hover,
        } = self;
        Self {
            radius: tween::length(*radius, to.radius, mix),
            padding: tween::lengths(padding, &to.padding, mix),
            hover: tween::color(*hover, to.hover, mix),
        }
    }
}

impl Blend for Previews {
    fn blend(&self, to: &Self, mix: Mix) -> Self {
        let Self {
            height,
            gap,
            margin,
            inset,
            band,
            radius,
            hover,
            focus,
            active,
        } = self;
        Self {
            height: tween::length(*height, to.height, mix),
            gap: tween::length(*gap, to.gap, mix),
            // Room kept to the edges of the screen: it must not overshoot.
            margin: tween::bounded(*margin, to.margin, mix),
            inset: tween::length(*inset, to.inset, mix),
            band: tween::length(*band, to.band, mix),
            radius: tween::length(*radius, to.radius, mix),
            hover: tween::color(*hover, to.hover, mix),
            focus: tween::color(*focus, to.focus, mix),
            active: tween::color(*active, to.active, mix),
        }
    }
}

impl Blend for Focus {
    fn blend(&self, to: &Self, mix: Mix) -> Self {
        let Self {
            color,
            width,
            height,
            offset,
            along,
            radius,
            glow,
            glow_blur,
            slide_ms,
            slide_easing,
            stretch_force,
            stretch_max,
            stretch_inertia,
            squash_force,
            squash_min,
            open_hide_at,
        } = self;
        Self {
            color: tween::color(*color, to.color, mix),
            width: tween::length(*width, to.width, mix),
            height: tween::length(*height, to.height, mix),
            offset: tween::signed(*offset, to.offset, mix),
            along: tween::signed(*along, to.along, mix),
            radius: tween::length(*radius, to.radius, mix),
            glow: tween::color(*glow, to.glow, mix),
            glow_blur: tween::length(*glow_blur, to.glow_blur, mix),
            // The slide's motion is not painted: picked, never blended.
            slide_ms: tween::pick(slide_ms, &to.slide_ms, mix),
            slide_easing: tween::pick(slide_easing, &to.slide_easing, mix),
            stretch_force: tween::pick(stretch_force, &to.stretch_force, mix),
            stretch_max: tween::pick(stretch_max, &to.stretch_max, mix),
            stretch_inertia: tween::pick(stretch_inertia, &to.stretch_inertia, mix),
            squash_force: tween::pick(squash_force, &to.squash_force, mix),
            squash_min: tween::pick(squash_min, &to.squash_min, mix),
            open_hide_at: tween::pick(open_hide_at, &to.open_hide_at, mix),
        }
    }
}

impl Blend for Theme {
    fn blend(&self, to: &Self, mix: Mix) -> Self {
        let Self {
            icon,
            icon_idle_opacity,
            padding,
            margin,
            radius,
            border,
            fill,
            shadow,
            letter,
            text,
            accent,
            accent_hover,
            accent_motion,
            icon_inks,
            gap,
            background,
            material,
            blur_radius,
            content_depth,
            content_tone,
            veil,
            frame_color,
            frame_widths,
            frame_radius,
            glass,
            frame_shadow,
            pad,
            edge_margin,
            extent,
            run,
            counter,
            dots,
            separator,
            common,
            previews,
            focus,
            tray,
            text_fit,
            icons,
            datetime_icon_gap,
            drag,
            hide_ms,
            hide_easing,
        } = self;
        Self {
            icon: tween::length(*icon, to.icon, mix),
            icon_idle_opacity: tween::unit(*icon_idle_opacity, to.icon_idle_opacity, mix),
            padding: tween::length(*padding, to.padding, mix),
            // Space around an item inside the capsule, not against the screen edge.
            margin: tween::length(*margin, to.margin, mix),
            radius: tween::length(*radius, to.radius, mix),
            border: border.blend(&to.border, mix),
            fill: tween::color(*fill, to.fill, mix),
            shadow: shadow.blend(&to.shadow, mix),
            letter: tween::color(*letter, to.letter, mix),
            text: tween::color(*text, to.text, mix),
            accent: tween::color(*accent, to.accent, mix),
            accent_hover: tween::color(*accent_hover, to.accent_hover, mix),
            accent_motion: tween::color(*accent_motion, to.accent_motion, mix),
            icon_inks: icon_inks.blend(&to.icon_inks, mix),
            gap: tween::length(*gap, to.gap, mix),
            background: tween::color(*background, to.background, mix),
            material: tween::pick(material, &to.material, mix),
            blur_radius: tween::length(*blur_radius, to.blur_radius, mix),
            content_depth: tween::unit(*content_depth, to.content_depth, mix),
            content_tone: tween::unit(*content_tone, to.content_tone, mix),
            veil: veil.blend(&to.veil, mix),
            frame_color: tween::color(*frame_color, to.frame_color, mix),
            frame_widths: tween::lengths(frame_widths, &to.frame_widths, mix),
            frame_radius: tween::lengths(frame_radius, &to.frame_radius, mix),
            glass: glass.blend(&to.glass, mix),
            frame_shadow: frame_shadow.blend(&to.frame_shadow, mix),
            pad: tween::lengths(pad, &to.pad, mix),
            // Against the screen edge: no overshoot.
            edge_margin: tween::bounded(*edge_margin, to.edge_margin, mix),
            extent: tween::pick(extent, &to.extent, mix),
            run: run.blend(&to.run, mix),
            counter: counter.blend(&to.counter, mix),
            dots: dots.blend(&to.dots, mix),
            separator: separator.blend(&to.separator, mix),
            common: common.blend(&to.common, mix),
            previews: previews.blend(&to.previews, mix),
            focus: focus.blend(&to.focus, mix),
            tray: (
                tween::length(tray.0, to.tray.0, mix),
                tween::length(tray.1, to.tray.1, mix),
                tween::length(tray.2, to.tray.2, mix),
            ),
            text_fit: text_fit.blend(&to.text_fit, mix),
            icons: tween::pick(icons, &to.icons, mix),
            datetime_icon_gap: tween::length(*datetime_icon_gap, to.datetime_icon_gap, mix),
            // An Effect's parameters: not painted, picked.
            drag: tween::pick(drag, &to.drag, mix),
            hide_ms: tween::pick(hide_ms, &to.hide_ms, mix),
            hide_easing: tween::pick(hide_easing, &to.hide_easing, mix),
        }
    }
}

/// The four sides of a frame (top, right, bottom, left, as the Theme writes them) as the Dock reads
/// them on `edge`: a Theme reads turned a quarter along a side, so the side that faced the screen
/// edge (the bottom one) still faces it. The padding takes the same permutation.
///
/// | edge | top | right | bottom | left |
/// | --- | --- | --- | --- | --- |
/// | Top, Bottom | top | right | bottom | left |
/// | Left | left | top | right | bottom |
/// | Right | left | bottom | right | top |
pub fn rotated_sides(edge: Edge, sides: [f32; 4]) -> [f32; 4] {
    match edge {
        Edge::Top | Edge::Bottom => sides,
        Edge::Left => [sides[3], sides[0], sides[1], sides[2]],
        Edge::Right => [sides[3], sides[2], sides[1], sides[0]],
    }
}

/// The four corners of a frame (top left, top right, bottom right, bottom left) as the Dock reads
/// them on `edge`: the corner between two sides goes where those two sides go in [`rotated_sides`].
///
/// | edge | top left | top right | bottom right | bottom left |
/// | --- | --- | --- | --- | --- |
/// | Top, Bottom | top left | top right | bottom right | bottom left |
/// | Left | bottom left | top left | top right | bottom right |
/// | Right | top left | bottom left | bottom right | top right |
pub fn rotated_corners(edge: Edge, corners: [f32; 4]) -> [f32; 4] {
    match edge {
        Edge::Top | Edge::Bottom => corners,
        Edge::Left => [corners[3], corners[0], corners[1], corners[2]],
        Edge::Right => [corners[0], corners[3], corners[2], corners[1]],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use loof_style::{Origin, Resolved};

    /// A ring never leaves the capsule nor reaches a neighbour: the half of the free space between
    /// two icons, or the room to the edge of the capsule if that is less.
    #[test]
    fn a_ring_has_the_half_of_the_gap_or_the_padding_of_the_capsule_at_most() {
        let theme = Theme {
            margin: 0.,
            gap: 12.,
            pad: [10., 14., 14., 14.],
            ..Theme::default()
        };
        assert_eq!(theme.ring_room(), 6., "half of the gap");
        let roomy = Theme {
            margin: 3.,
            gap: 40.,
            pad: [6., 16., 10., 16.],
            ..Theme::default()
        };
        assert_eq!(roomy.ring_room(), 9., "the margin and the thinnest padding");
        let flush = Theme {
            margin: 0.,
            gap: 0.,
            ..Theme::default()
        };
        assert_eq!(flush.ring_room(), 0., "nothing between two icons");
        // The ring of the motion module never goes past it.
        let motion = AppResponse {
            launch: loof_style::LaunchAnimation::Ripple,
            intensity: 2.,
            ..AppResponse::default()
        }
        .motion(theme.ring_room());
        assert!(motion.room <= 6.);
    }

    /// Builds a `Style` straight from `(css_name, Value)` pairs, without going through `resolve()`
    /// — `Style` is indexed by canonical id, so each legacy CSS name is first
    /// translated via `Registry::by_alias`, exactly what `css::extract` + `resolve()` would do.
    fn style(values: &[(&str, Value)]) -> Style {
        let registry = loof_registry::Registry;
        Style {
            values: values
                .iter()
                .map(|(name, value)| {
                    let id = registry
                        .by_alias(name)
                        .unwrap_or_else(|| panic!("unknown alias: {name}"))
                        .id;
                    (
                        id.to_owned(),
                        Resolved {
                            value: *value,
                            origin: Origin::Theme,
                        },
                    )
                })
                .collect(),
            issues: Vec::new(),
        }
    }

    /// The Dock reads its veil from its own keys; absent, it is the historical veil.
    #[test]
    fn the_dock_reads_its_veil_and_defaults_to_the_historical_one() {
        use loof_shell_native::material_surface::SystemVeil;
        assert_eq!(
            Theme::from_style(&Style::default()).veil,
            SystemVeil::default()
        );
        let theme = Theme::from_style(&style(&[
            (
                "--dock-background-veil-color",
                Value::Color(Rgba::new(16. / 255., 32. / 255., 48. / 255., 1.)),
            ),
            ("--dock-background-veil-strength", Value::Number(0.8)),
            ("--dock-background-veil-depth", Value::Number(2.)),
        ]));
        assert_eq!(theme.veil.color, (16, 32, 48));
        assert_eq!(theme.veil.strength, 0.8);
        assert_eq!(theme.veil.depth, 1., "clamped to 1");
    }

    /// The corner between two sides goes where those two sides go, on every edge; the padding is
    /// permuted the same way. Bottom and Top: nothing moves. Left: top-left reads as top-right,
    /// bottom-left as top-left. Right: top-right reads as bottom-left, bottom-left as top-right.
    #[test]
    fn corners_turn_with_the_sides_on_each_edge() {
        use Edge::*;
        let sides = [10., 11., 12., 13.];
        let corners = [20., 21., 22., 23.];
        assert_eq!(rotated_sides(Bottom, sides), sides);
        assert_eq!(rotated_sides(Top, sides), sides);
        assert_eq!(rotated_corners(Bottom, corners), corners);
        assert_eq!(rotated_corners(Top, corners), corners);
        assert_eq!(rotated_sides(Left, sides), [13., 10., 11., 12.]);
        assert_eq!(rotated_corners(Left, corners), [23., 20., 21., 22.]);
        assert_eq!(rotated_sides(Right, sides), [13., 12., 11., 10.]);
        assert_eq!(rotated_corners(Right, corners), [20., 23., 22., 21.]);
        // Equal values stay equal wherever the Dock stands.
        for edge in [Top, Bottom, Left, Right] {
            assert_eq!(rotated_sides(edge, [3.; 4]), [3.; 4]);
            assert_eq!(rotated_corners(edge, [7.; 4]), [7.; 4]);
        }
    }

    /// The side that faces the screen edge (the bottom one, the top one on a Top Dock) is the same
    /// before and after the turn; so is the corner pair it forms with its neighbours.
    #[test]
    fn the_bottom_side_and_its_corners_face_the_screen_edge_on_every_edge() {
        use Edge::*;
        // Mark the bottom side (index 2) and its two corners (bottom right 2, bottom left 3).
        let sides = [0., 0., 1., 0.];
        let corners = [0., 0., 1., 1.];
        // The edge-facing side reads at the screen edge: bottom, left, right.
        assert_eq!(rotated_sides(Bottom, sides)[2], 1.);
        assert_eq!(rotated_sides(Left, sides)[3], 1.);
        assert_eq!(rotated_sides(Right, sides)[1], 1.);
        // Its corners are the two that touch that edge.
        assert_eq!(rotated_corners(Bottom, corners), [0., 0., 1., 1.]);
        assert_eq!(rotated_corners(Left, corners), [1., 0., 0., 1.]);
        assert_eq!(rotated_corners(Right, corners), [0., 1., 1., 0.]);
    }

    #[test]
    fn the_scalar_helpers_read_the_widest_and_the_across_pair() {
        let mut theme = Theme::from_style(&Style::default());
        theme.frame_widths = [0., 2., 1., 4.];
        theme.frame_radius = [1., 9., 3., 5.];
        assert_eq!(theme.widest_frame_width(), 4.);
        assert_eq!(theme.widest_frame_radius(), 9.);
        assert_eq!(theme.frame_across(), 1.);
    }

    #[test]
    fn missing_tokens_keep_the_gloof_defaults() {
        assert_eq!(Theme::from_style(&Style::default()).icon, 32.);
        let theme = Theme::from_style(&style(&[
            ("--icon-size", Value::Length(40.)),
            ("--dock-item-padding", Value::Length(2.)),
            ("--dock-item-border-width", Value::Length(1.)),
            ("--dock-gap", Value::Length(20.)),
        ]));
        assert_eq!(theme.size(), 46.);
        assert_eq!(theme.stride(), 66.);
        assert_eq!(theme.frame_radius, [18.; 4]);
    }

    /// The style the core resolves for the Effect Dock app response at its manifest defaults, except for
    /// the `extra` values (alias, value).
    fn response_style(extra: &[(&str, Value)]) -> Style {
        let mut values = vec![
            (
                "--gloof-effect-dock-app-response-launch",
                Value::LaunchAnimation(loof_style::LaunchAnimation::Bounce),
            ),
            (
                "--gloof-effect-dock-app-response-focus",
                Value::FocusAnimation(loof_style::FocusAnimation::Press),
            ),
            (
                "--gloof-effect-dock-app-response-close",
                Value::CloseAnimation(loof_style::CloseAnimation::Deflate),
            ),
            (
                "--gloof-effect-dock-app-response-unpin",
                Value::UnpinAnimation(loof_style::UnpinAnimation::Poof),
            ),
            (
                "--gloof-effect-dock-app-response-ungroup",
                Value::UngroupAnimation(loof_style::UngroupAnimation::Dislock),
            ),
            (
                "--gloof-effect-dock-app-response-intensity",
                Value::Number(1.),
            ),
            (
                "--gloof-effect-dock-app-response-color",
                Value::Color(loof_style::Rgba::new(0.78, 0.53, 0.83, 1.)),
            ),
            (
                "--gloof-effect-dock-app-response-duration",
                Value::Number(600.),
            ),
            (
                "--gloof-effect-dock-app-response-timeout",
                Value::Number(10.),
            ),
            (
                "--gloof-effect-dock-app-response-particles",
                Value::Number(7.),
            ),
            (
                "--gloof-effect-dock-app-response-spread",
                Value::Length(30.),
            ),
            (
                "--gloof-effect-dock-app-response-attention",
                Value::AttentionAnimation(loof_style::AttentionAnimation::Glow),
            ),
            (
                "--gloof-effect-dock-app-response-follow",
                Value::FollowAnimation(loof_style::FollowAnimation::Slide),
            ),
            (
                "--gloof-effect-dock-app-response-attention-color",
                Value::Color(loof_style::Rgba::new(
                    218. / 255.,
                    185. / 255.,
                    223. / 255.,
                    1.,
                )),
            ),
            (
                "--gloof-effect-dock-app-response-attention-period",
                Value::Number(1_100.),
            ),
            (
                "--gloof-effect-dock-app-response-attention-glow",
                Value::Length(13.),
            ),
        ];
        for (alias, value) in extra {
            values.retain(|(name, _)| name != alias);
            values.push((alias, *value));
        }
        style(&values)
    }

    /// One Effect, six situations: Dock app response reads Launch, Focus, Close, Unpin, Ungroup and
    /// Attention, and Unpin and Ungroup (the former Effect Dock unpin) take the common colour,
    /// intensity and duration. Without the Effect nothing is read.
    #[test]
    fn app_response_reads_its_six_situations_and_derives_unpin_and_ungroup() {
        let effect = app_response(&response_style(&[])).expect("the Effect is on");
        assert_eq!(effect, {
            AppResponse {
                color: loof_style::Rgba::new(0.78, 0.53, 0.83, 1.),
                ..AppResponse::default()
            }
        });
        let unpinned = unpin(&response_style(&[])).expect("the Effect is on");
        // 520 ms at the default duration: the length Dock unpin always played.
        assert_eq!(unpinned.duration_ms, 520.);
        assert_eq!((unpinned.particles, unpinned.spread), (7, 30.));
        assert_eq!(unpinned.color, effect.color);
        assert_eq!(
            (unpinned.unpin, unpinned.ungroup),
            (
                loof_style::UnpinAnimation::Poof,
                loof_style::UngroupAnimation::Dislock
            )
        );

        // Duration and intensity are common: they set the length and the spread of an Unpin.
        let tuned = response_style(&[
            (
                "--gloof-effect-dock-app-response-duration",
                Value::Number(1_200.),
            ),
            (
                "--gloof-effect-dock-app-response-intensity",
                Value::Number(1.5),
            ),
            (
                "--gloof-effect-dock-app-response-spread",
                Value::Length(40.),
            ),
            (
                "--gloof-effect-dock-app-response-particles",
                Value::Number(10.),
            ),
            (
                "--gloof-effect-dock-app-response-unpin",
                Value::UnpinAnimation(loof_style::UnpinAnimation::None),
            ),
            (
                "--gloof-effect-dock-app-response-focus",
                Value::FocusAnimation(loof_style::FocusAnimation::LightUp),
            ),
            (
                "--gloof-effect-dock-app-response-close",
                Value::CloseAnimation(loof_style::CloseAnimation::ShrinkToDot),
            ),
        ]);
        let effect = app_response(&tuned).unwrap();
        assert_eq!(
            (effect.focus, effect.close, effect.unpin),
            (
                loof_style::FocusAnimation::LightUp,
                loof_style::CloseAnimation::ShrinkToDot,
                loof_style::UnpinAnimation::None
            )
        );
        let unpinned = unpin(&tuned).unwrap();
        assert_eq!(unpinned.duration_ms, 1_040., "520/600 of 1200");
        assert_eq!(unpinned.spread, 60., "40 px times the intensity of 1.5");
        assert_eq!(unpinned.particles, 10);
        assert_eq!(unpinned.unpin, loof_style::UnpinAnimation::None);

        // Off, or half-resolved: nothing.
        assert_eq!(app_response(&Style::default()), None);
        assert_eq!(unpin(&Style::default()), None);
    }

    /// Follow was the Effect Dock focus follow: the Effect writes the slide, stretch and squash of
    /// the focus indicator to the generic `dock.motion.focus-*` hooks, and Follow set to `none` makes
    /// the Dock ignore them: the indicator jumps and does not stretch, as without that Effect.
    #[test]
    fn follow_none_leaves_the_focus_indicator_as_it_is_without_the_motion() {
        let written = [
            ("--focus-slide-duration", Value::Duration(350.)),
            ("--focus-stretch-force", Value::Number(0.025)),
            ("--focus-stretch-max", Value::Number(5.5)),
            ("--focus-stretch-inertia", Value::Number(0.62)),
            ("--focus-squash-force", Value::Number(0.0035)),
            ("--focus-squash-min", Value::Number(0.4)),
            ("--focus-open-indicator-hide-at-percent", Value::Number(86.)),
        ];
        let effect = app_response(&response_style(&[])).expect("the Effect is on");
        assert_eq!(effect.follow, loof_style::FollowAnimation::Slide);

        let sliding = Theme::from_style(&response_style(&written)).focus;
        assert_eq!(sliding.slide_ms, 350.);
        assert_eq!(sliding.stretch_max, 5.5);
        assert_eq!(sliding.open_hide_at, 0.86);

        let mut none = written.to_vec();
        none.push((
            "--gloof-effect-dock-app-response-follow",
            Value::FollowAnimation(loof_style::FollowAnimation::None),
        ));
        let still = Theme::from_style(&response_style(&none)).focus;
        assert_eq!(
            app_response(&response_style(&none)).map(|effect| effect.follow),
            Some(loof_style::FollowAnimation::None)
        );
        let off = Theme::from_style(&style(&[])).focus;
        assert_eq!(still, off, "the same indicator as with the Effect off");
        assert_eq!(
            (still.slide_ms, still.stretch_force, still.squash_min),
            (0., 0., 1.)
        );

        // The Effect off, the hooks hold what the Theme gives them: they are read as they are.
        assert_eq!(Theme::from_style(&style(&written)).focus.slide_ms, 350.);
    }

    /// Attention was the Effect Dock attention glow: its halo, colour (primary-200), pulse and
    /// radius are what they were, and are read apart from the common colour.
    #[test]
    fn attention_reads_its_own_colour_period_and_radius_and_defaults_to_the_former_glow() {
        let effect = app_response(&response_style(&[])).expect("the Effect is on");
        assert_eq!(effect.attention, loof_style::AttentionAnimation::Glow);
        assert_eq!(effect.attention_period_ms, 1_100.);
        assert_eq!(effect.attention_glow, 13.);
        assert_eq!(
            effect.attention_color,
            Rgba::new(218. / 255., 185. / 255., 223. / 255., 1.),
            "primary-200 of the Gloof palette, #dab9df"
        );
        assert_ne!(
            effect.attention_color, effect.color,
            "not the common colour"
        );
        let tuned = app_response(&response_style(&[
            (
                "--gloof-effect-dock-app-response-attention",
                Value::AttentionAnimation(loof_style::AttentionAnimation::Wiggle),
            ),
            (
                "--gloof-effect-dock-app-response-attention-color",
                Value::Color(Rgba::new(0.1, 0.2, 0.3, 1.)),
            ),
            (
                "--gloof-effect-dock-app-response-attention-period",
                Value::Number(9_000.),
            ),
            (
                "--gloof-effect-dock-app-response-attention-glow",
                Value::Length(99.),
            ),
        ]))
        .unwrap();
        assert_eq!(tuned.attention, loof_style::AttentionAnimation::Wiggle);
        assert_eq!(tuned.attention_color, Rgba::new(0.1, 0.2, 0.3, 1.));
        assert_eq!(tuned.attention_period_ms, 5_000., "held in its bounds");
        assert_eq!(tuned.attention_glow, 32., "held in its bounds");
        // Only the animation that is drawn as a halo needs the silhouettes of the icons blurred.
        assert_eq!(tuned.glow(6., false), None);
        let glow = effect.glow(6., false).expect("a Glow draws a halo");
        assert_eq!((glow.color, glow.blur), (effect.attention_color, 13.));
        // A Ring with no room around the icon is a halo; with animations off so is everything but
        // the Dot.
        let ring = AppResponse {
            attention: loof_style::AttentionAnimation::Ring,
            ..AppResponse::default()
        };
        assert_eq!(ring.glow(6., false), None);
        assert!(ring.glow(0., false).is_some());
        assert!(tuned.glow(6., true).is_some());
        assert_eq!(
            ring.attention_drawn(6., true),
            loof_style::AttentionAnimation::Glow
        );
    }

    #[test]
    fn the_frame_extent_defaults_to_the_content_and_reads_fill() {
        assert_eq!(
            Theme::from_style(&Style::default()).extent,
            loof_style::DockExtent::Content
        );
        let theme = Theme::from_style(&style(&[(
            "--dock-frame-extent",
            Value::DockExtent(loof_style::DockExtent::Fill),
        )]));
        assert_eq!(theme.extent, loof_style::DockExtent::Fill);
    }

    /// The alpha of a colour is the colour's own (no opacity token fades the border or the fill
    /// of an item), and the fill lies over the item background.
    #[test]
    fn the_alpha_of_a_colour_is_its_own_and_fill_lies_over_the_item_background() {
        let theme = Theme::from_style(&style(&[
            (
                "--dock-item-border-color",
                Value::Color(Rgba::new(1., 0., 0., 0.25)),
            ),
            ("--ic-bg", Value::Color(Rgba::new(0., 0., 1., 1.))),
            (
                "--dock-item-background-color",
                Value::Color(Rgba::new(1., 1., 1., 0.5)),
            ),
        ]));
        assert_eq!(theme.border.color, Rgba::new(1., 0., 0., 0.25));
        assert_eq!(theme.fill, Rgba::new(0.5, 0.5, 1., 1.));
    }

    /// The shadow under the Dock frame is the colour `dock.frame.shadow.color`, black at the
    /// shared shadow opacity by default; the renderer used to hard-code the black and read only an opacity.
    #[test]
    fn the_frame_shadow_is_the_colour_of_the_theme() {
        let resolved = |declarations: &[(&str, &str)]| {
            let tokens = loof_style::dock::tokens();
            loof_style::resolve(
                tokens,
                &[
                    loof_style::derive::registry_layer(tokens),
                    loof_style::Layer {
                        origin: loof_style::Origin::Theme,
                        declarations: declarations
                            .iter()
                            .map(|(name, raw)| loof_style::Declaration {
                                name: (*name).to_owned(),
                                raw: (*raw).to_owned(),
                            })
                            .collect(),
                    },
                ],
            )
        };
        let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
        let default = Theme::from_style(&resolved(&[]));
        assert_eq!(
            (
                default.frame_shadow.x,
                default.frame_shadow.y,
                default.frame_shadow.blur
            ),
            (0., 10., 34.)
        );
        assert_eq!(default.frame_shadow.color.r, 0.);
        assert!(near(default.frame_shadow.color.a, 0.48));
        // The shared shadow opacity moves it, the colour sets it.
        let shared = Theme::from_style(&resolved(&[("--material-shadow-opacity", ".3")]));
        assert!(near(shared.frame_shadow.color.a, 0.3));
        let coloured = Theme::from_style(&resolved(&[
            ("--material-shadow-opacity", ".3"),
            ("--dock-frame-shadow-color", "rgba(10, 20, 30, .5)"),
        ]));
        assert!(near(coloured.frame_shadow.color.a, 0.5));
        assert!(near(coloured.frame_shadow.color.g, 20. / 255.));
        let linked = Theme::from_style(&resolved(&[
            ("--material-shadow-opacity", ".3"),
            (
                "--dock-frame-shadow-color",
                "color-mix(in srgb, var(--primary-500) calc(var(--material-shadow-opacity) * 100%), transparent)",
            ),
        ]));
        assert!(near(linked.frame_shadow.color.a, 0.3));
        assert!(linked.frame_shadow.color.r > 0.5, "the primary, not black");
    }

    /// The borders of the Dock frame and of the items are the primary colour at the shared
    /// border opacity by default, with no opacity token of their own.
    #[test]
    fn the_borders_follow_the_shared_border_opacity_through_their_colour() {
        let tokens = loof_style::dock::tokens();
        let style = loof_style::resolve(
            tokens,
            &[
                loof_style::derive::registry_layer(tokens),
                loof_style::Layer {
                    origin: loof_style::Origin::Theme,
                    declarations: vec![loof_style::Declaration {
                        name: "--material-border-opacity".to_owned(),
                        raw: ".4".to_owned(),
                    }],
                },
            ],
        );
        let theme = Theme::from_style(&style);
        assert!(
            (theme.frame_color.a - 0.4).abs() < 1e-3,
            "{:?}",
            theme.frame_color
        );
        assert!(
            (theme.border.color.a - 0.4).abs() < 1e-3,
            "{:?}",
            theme.border
        );
    }

    /// The tint sits in the Dock's Background node (`dock.background.color`, its alpha is the
    /// transparency) with the
    /// material; the Dock paints it over every material but "No material" (which paints the composed
    /// fill, itself built from the same ids).
    #[test]
    fn the_factory_theme_gives_the_previews_their_defaults() {
        let read = Previews::from_style(&dock::defaults());
        let base = Previews::default();
        assert_eq!(
            (
                read.height,
                read.gap,
                read.margin,
                read.inset,
                read.band,
                read.radius
            ),
            (
                base.height,
                base.gap,
                base.margin,
                base.inset,
                base.band,
                base.radius
            )
        );
        // The Modules' hover, primary-400 and info, within a rounding step.
        for (read, base) in [
            (read.hover, base.hover),
            (read.focus, base.focus),
            (read.active, base.active),
        ] {
            for (a, b) in [
                (read.r, base.r),
                (read.g, base.g),
                (read.b, base.b),
                (read.a, base.a),
            ] {
                assert!((a - b).abs() < 0.01, "{read:?} vs {base:?}");
            }
        }
    }

    #[test]
    fn each_object_reads_its_own_common_module_shape() {
        let mut style = style(&[]);
        for (id, value) in [
            ("dock.modules.common.radius", Value::Length(4.)),
            ("dock.modules.common.padding.left", Value::Length(6.)),
            (
                "dock.modules.common.hover.color",
                Value::Color(Rgba::new(1., 0., 0., 0.5)),
            ),
            ("bar.modules.common.radius", Value::Length(12.)),
        ] {
            style.values.insert(
                id.to_owned(),
                Resolved {
                    value,
                    origin: Origin::Theme,
                },
            );
        }
        let dock = Common::from_style(&style, "dock");
        assert_eq!(dock.radius, 4.);
        assert_eq!(dock.padding, [8., 6.]);
        assert_eq!(dock.hover, Rgba::new(1., 0., 0., 0.5));
        assert_eq!(dock.padding_sum(), 14.);
        let bar = Common::from_style(&style, "bar");
        assert_eq!(bar.radius, 12.);
        assert_eq!(bar.hover, Common::default().hover);
        // The factory Theme keeps the former shape: corners and sides of 8, text at 8 %.
        let factory = Common::from_style(&dock::defaults(), "dock");
        assert_eq!((factory.radius, factory.padding), (8., [8., 8.]));
        assert!(
            (factory.hover.a - 0.08).abs() < 0.005,
            "{:?}",
            factory.hover
        );
    }

    #[test]
    fn the_background_tint_is_read_from_the_merged_background_node() {
        let tinted = |material| {
            let mut style = style(&[(
                "--dock-frame-background-color",
                Value::Color(Rgba::new(0.1, 0.2, 0.3, 0.25)),
            )]);
            style.values.insert(
                loof_registry::ids::DOCK_BACKGROUND_MATERIAL.to_owned(),
                loof_style::Resolved {
                    value: Value::Material(material),
                    origin: loof_style::Origin::Theme,
                },
            );
            Theme::from_style(&style).background
        };
        for material in [
            loof_style::Material::Wallpaper,
            loof_style::Material::Blur,
            loof_style::Material::CustomGlass,
        ] {
            assert_eq!(
                tinted(material),
                Rgba::new(0.1, 0.2, 0.3, 0.25),
                "{material:?}"
            );
        }
        // The former id no longer names a parameter; the new ids are what the style carries.
        assert!(
            loof_registry::Registry
                .param("dock.frame.background.color")
                .is_none()
        );
        assert_eq!(
            loof_registry::ids::DOCK_BACKGROUND_COLOR,
            "dock.background.color"
        );
    }

    #[test]
    fn the_grouping_gesture_keeps_its_dwell_without_the_effect_and_only_loses_its_animation() {
        // The neutral hooks (Effect off): the dwell and the container size stay, nothing animates.
        let neutral = organic(&loof_style::dock::defaults());
        assert!(!neutral.enabled);
        assert_eq!(neutral.group_dwell_ms, 350.);
        assert_eq!(neutral.group_scale, 1.15);
        assert_eq!(neutral.group_ms, 0.);
        // What the Effect supplies (`dock.motion.drag.group.*`).
        let tuned = organic(&style(&[
            ("--drag-organic-enabled", Value::Number(1.)),
            ("--drag-group-dwell", Value::Duration(500.)),
            ("--drag-group-scale", Value::Number(1.3)),
            ("--drag-group-duration", Value::Duration(300.)),
            (
                "--drag-group-easing",
                Value::Easing(loof_style::Easing(0., 0., 1., 1.)),
            ),
        ]));
        assert_eq!(
            (tuned.group_dwell_ms, tuned.group_scale, tuned.group_ms),
            (500., 1.3, 300.)
        );
        assert_eq!(tuned.group_easing, CubicBezier(0., 0., 1., 1.));
        // A container never shrinks and a dwell is never negative, whatever a Theme says.
        let odd = organic(&style(&[
            ("--drag-group-dwell", Value::Duration(-5.)),
            ("--drag-group-scale", Value::Number(0.4)),
        ]));
        assert_eq!((odd.group_dwell_ms, odd.group_scale), (0., 1.));
    }

    #[test]
    fn a_disabled_organic_drag_neither_lifts_nor_tilts() {
        let off = organic(&style(&[
            ("--drag-organic-enabled", Value::Number(0.)),
            ("--drag-lift", Value::Number(2.)),
            ("--drag-tilt", Value::Number(0.7)),
        ]));
        assert_eq!(
            (
                off.enabled,
                off.pickup_scale,
                off.rise,
                off.tilt,
                off.tilt_limit
            ),
            (false, 1., 0., 0., 0.)
        );
        let on = organic(&style(&[
            ("--drag-organic-enabled", Value::Number(1.)),
            ("--drag-lift", Value::Number(2.5)),
        ]));
        assert!(on.enabled);
        assert_eq!(on.pickup_scale, 2.5);
        // Without a style, the wave keeps its Effect defaults; a scale < 1 is bounded to 1.
        assert_eq!(magnification(&Style::default()), Magnification::default());
        assert_eq!(
            magnification(&style(&[("--wave-scale", Value::Number(0.5))])).scale,
            1.
        );
    }

    /// Magnification was the Effect Dock magnification: the Effect writes the scale and the range
    /// of the wave to the generic `dock.motion.wave.*` hooks, and Magnification set to `none` makes the
    /// Dock ignore them: the icons keep their size under the pointer. The duration and the easing are
    /// read as they are.
    #[test]
    fn magnification_none_keeps_the_icons_at_their_size_whatever_the_wave_hooks_say() {
        let written = [
            ("--wave-scale", Value::Number(2.4)),
            ("--wave-range", Value::Length(180.)),
            ("--wave-duration", Value::Duration(200.)),
        ];
        let wave = magnification(&style(&written));
        assert_eq!(
            (wave.scale, wave.range, wave.duration_ms),
            (2.4, 180., 200.)
        );

        let mut chosen = written.to_vec();
        chosen.push((
            "--gloof-effect-dock-organic-motion-magnification",
            Value::MagnificationAnimation(loof_style::MagnificationAnimation::Wave),
        ));
        assert_eq!(
            magnification(&style(&chosen)),
            wave,
            "`wave` reads the hooks"
        );

        let mut none = written.to_vec();
        none.push((
            "--gloof-effect-dock-organic-motion-magnification",
            Value::MagnificationAnimation(loof_style::MagnificationAnimation::None),
        ));
        let still = magnification(&style(&none));
        let off = magnification(&loof_style::dock::defaults());
        assert_eq!((still.scale, still.range), (off.scale, off.range));
        assert_eq!(still.scale, 1., "a scale of 1 does not magnify");
        assert_eq!(still.duration_ms, 200., "the duration is not the Effect's");
    }

    /// Drag was the Effect Dock organic drag: Drag set to `none` makes the Dock ignore the
    /// generic `dock.motion.drag.*` hooks, so the icon follows the pointer directly, without lift or
    /// tilt; Magnification's choice does not touch the drag, nor the reverse.
    #[test]
    fn drag_none_makes_the_icon_follow_the_pointer_directly() {
        let written = [
            ("--drag-organic-enabled", Value::Number(1.)),
            ("--drag-lift", Value::Number(2.5)),
            ("--drag-tilt", Value::Number(0.7)),
            ("--drag-group-dwell", Value::Duration(500.)),
        ];
        let organic_drag = organic(&style(&written));
        assert!(organic_drag.enabled);
        assert_eq!(organic_drag.pickup_scale, 2.5);

        let mut none = written.to_vec();
        none.push((
            "--gloof-effect-dock-organic-motion-drag",
            Value::DragAnimation(loof_style::DragAnimation::None),
        ));
        let plain = organic(&style(&none));
        assert_eq!(plain, organic(&loof_style::dock::defaults()));
        assert!(!plain.enabled);
        assert_eq!((plain.pickup_scale, plain.rise, plain.tilt), (1., 0., 0.));
        assert_eq!(
            plain.group_dwell_ms, 350.,
            "the grouping gesture keeps its base dwell"
        );

        // The two choices are independent.
        let mut drag_only = written.to_vec();
        drag_only.push((
            "--gloof-effect-dock-organic-motion-magnification",
            Value::MagnificationAnimation(loof_style::MagnificationAnimation::None),
        ));
        assert_eq!(organic(&style(&drag_only)), organic_drag);
        let mut wave_only = vec![("--wave-scale", Value::Number(2.4))];
        wave_only.push((
            "--gloof-effect-dock-organic-motion-drag",
            Value::DragAnimation(loof_style::DragAnimation::None),
        ));
        assert_eq!(magnification(&style(&wave_only)).scale, 2.4);
    }

    /// Dock organic motion moves the icons of a Dock's systray, as it moves the Dock's, and
    /// only while its Drag is organic.
    #[test]
    fn dock_organic_motion_drags_the_systray_of_the_dock() {
        let organic = [
            ("--drag-organic-enabled", Value::Number(1.)),
            ("--drag-lift", Value::Number(2.)),
            ("--drag-rise", Value::Length(12.)),
            (
                "--gloof-effect-dock-organic-motion-drag",
                Value::DragAnimation(loof_style::DragAnimation::Organic),
            ),
        ];
        let tray = organic_tray_drag(&style(&organic)).expect("the Effect moves the tray");
        assert!((tray.pickup_scale - 1.22).abs() < 1e-4);
        assert!((tray.bounce_scale - 1.16).abs() < 1e-4);
        assert_eq!(tray.drop_arc, 6.);

        let mut none = organic.to_vec();
        none.pop();
        none.push((
            "--gloof-effect-dock-organic-motion-drag",
            Value::DragAnimation(loof_style::DragAnimation::None),
        ));
        assert_eq!(organic_tray_drag(&style(&none)), None);
        // The Effect off on the Dock: no choice in the style, no motion.
        assert_eq!(organic_tray_drag(&style(&organic[..3])), None);
    }

    /// The tray's marks keep their white over a light text (a dark Theme, unchanged) and
    /// turn black over a dark text (a light Theme).
    #[test]
    fn marks_follow_the_ink_of_the_surface() {
        let white = Rgba::new(1., 1., 1., 1.);
        let night = ink(Rgba::new(0.79, 0.8, 0.85, 1.), white, 0.14);
        assert_eq!(night, Rgba::new(1., 1., 1., 0.14));
        let day = ink(Rgba::new(0.18, 0.17, 0.15, 1.), white, 0.14);
        assert_eq!(day, Rgba::new(0., 0., 0., 0.14));
    }

    /// A Theme that differs from the default in every kind of field the blend treats.
    fn another_theme() -> Theme {
        let base = Theme::default();
        Theme {
            icon: base.icon + 12.,
            icon_idle_opacity: 0.4,
            margin: base.margin + 3.,
            edge_margin: base.edge_margin + 9.,
            fill: Rgba::new(0.9, 0.2, 0.1, 1.),
            background: Rgba::new(0.1, 0.4, 0.8, 0.5),
            border: Border {
                width: base.border.width + 2.,
                color: Rgba::new(0.2, 0.9, 0.3, 1.),
            },
            shadow: Shadow {
                x: -4.,
                y: 6.,
                blur: base.shadow.blur + 8.,
                spread: -2.,
                color: Rgba::new(0., 0., 0., 0.6),
            },
            material: loof_style::Material::Acrylic,
            pad: [3., 5., 7., 9.],
            run: Indicator {
                width: base.run.width + 4.,
                offset: -3.,
                ..base.run.clone()
            },
            focus: Focus {
                slide_ms: base.focus.slide_ms + 100.,
                stretch_force: base.focus.stretch_force + 1.,
                ..base.focus.clone()
            },
            tray: (base.tray.0 + 2., base.tray.1 + 3., base.tray.2 + 4.),
            hide_ms: base.hide_ms + 50.,
            ..base
        }
    }

    fn mixes() -> [Mix; 6] {
        [
            Mix::START,
            Mix::END,
            Mix::at(60.),
            Mix::at(150.),
            Mix {
                size: -0.1,
                bounded: 0.,
                color: 0.3,
            },
            Mix {
                size: 1.1,
                bounded: 1.,
                color: 0.9,
            },
        ]
    }

    #[test]
    fn the_dock_theme_blend_is_exact_at_both_ends() {
        let (a, b) = (Theme::default(), another_theme());
        assert_ne!(a, b);
        assert_eq!(a.blend(&b, Mix::START), a);
        assert_eq!(a.blend(&b, Mix::END), b);
    }

    #[test]
    fn the_dock_theme_blend_of_a_value_with_itself_is_that_value() {
        for theme in [Theme::default(), another_theme()] {
            for mix in mixes() {
                assert_eq!(theme.blend(&theme, mix), theme, "{mix:?}");
            }
        }
    }

    #[test]
    fn the_dock_theme_blend_overshoots_sizes_but_not_the_screen_edge_gap() {
        let (a, b) = (Theme::default(), another_theme());
        let past = Mix {
            size: 1.1,
            bounded: 1.,
            color: 1.,
        };
        let blended = a.blend(&b, past);
        assert!(blended.icon > b.icon, "the icon overshoots its target");
        assert!(
            blended.edge_margin <= b.edge_margin,
            "the edge gap does not"
        );
        let before = Mix {
            size: -0.1,
            bounded: 0.,
            color: 0.,
        };
        assert!(a.blend(&b, before).edge_margin >= a.edge_margin);
    }
}
