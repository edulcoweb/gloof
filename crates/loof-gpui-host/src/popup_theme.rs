//! Appearance of the GPUI popups taken from the typed style resolved by the core (Popup slice of
//! the L3 registry), like `bar_theme` and `dock_theme`: each surface (Flyout, Panel, Overlay) has
//! its background and its frame; a missing token keeps the Gloof value of `popup.css`. How they
//! enter and leave is not the Theme's: it is the Effect Popup motion's, read here from
//! its own tokens, one [`Score`] per surface.

use std::cell::RefCell;

use loof_style::popup_body::PopupLiquid;
use loof_style::popup_motion::PresentationKind;
use loof_style::popup_score::Score;
use loof_style::{Rgba, Style, popup};

use crate::dock_theme::faded;

pub mod launcher;

/// Surface of a popup, chosen by the `popup_surface` option of the module that opens it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    /// Against its button, at the size of its content.
    #[default]
    Flyout,
    /// Larger anchored panel, with the Theme's dimensions.
    Panel,
    /// Full screen (or work area) of the targeted screen.
    Overlay,
}

impl Kind {
    /// `popup_surface` (or the former `mode`); `fallback` for a missing or unknown value.
    pub fn parse(value: Option<&str>, fallback: Self) -> Self {
        match value {
            Some("flyout") => Self::Flyout,
            Some("panel" | "system-menu-panel") => Self::Panel,
            Some("overlay" | "fullscreen") => Self::Overlay,
            _ => fallback,
        }
    }

    /// The same surface, named as the Effects' scope names it.
    pub fn presentation(self) -> PresentationKind {
        match self {
            Self::Flyout => PresentationKind::Flyout,
            Self::Panel => PresentationKind::Panel,
            Self::Overlay => PresentationKind::Overlay,
        }
    }
}

/// Background and frame of a surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Surface {
    pub background: Rgba,
    pub material: loof_style::Material,
    pub blur_radius: f32,
    /// Veil of the Acrylic and Thin system materials.
    pub veil: loof_shell_native::material_surface::SystemVeil,
    pub item: Rgba,
    /// Width of the border: top, right, bottom, left.
    pub border_width: [f32; 4],
    pub border: Rgba,
    pub radius: f32,
    /// Glass grain.
    pub glass: crate::glass::Glass,
    /// What the surface draws its text, secondary text and accent in.
    pub ink: Ink,
    /// The wind of the Effect Windy over this kind of popup: off where the Effect does not
    /// apply, and when Windows reduces motion.
    pub wind: loof_shell_native::wind::Wind,
    /// The drops of Rainy and the flashes of Lightning over this kind of popup: clear where
    /// the Effects do not apply, and when Windows reduces motion.
    pub weather: loof_style::weather::Weather,
}

/// The ink of a popup surface (`surfaces.<surface>.composed.*`): the same three colors as the
/// Bar's. Separators and the hover of the items are derived from `text`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ink {
    pub text: Rgba,
    pub muted: Rgba,
    pub accent: Rgba,
}

impl Surface {
    /// The thickest side of the border: the one scalar of a place that is not tied to a side (the
    /// band Pick outlines).
    pub fn widest_border_width(&self) -> f32 {
        self.border_width.into_iter().fold(0., f32::max)
    }

    /// What the border takes of the width of the window: its left and right sides. A side that
    /// reads negative counts for nothing, as in the frame.
    pub fn border_horizontal(&self) -> f32 {
        self.border_width[1].max(0.) + self.border_width[3].max(0.)
    }

    /// What the border takes of the height of the window: its top and bottom sides.
    pub fn border_vertical(&self) -> f32 {
        self.border_width[0].max(0.) + self.border_width[2].max(0.)
    }
}

/// The live input meter of the Microphone Flyout: `modules.mic.flyout.level`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LevelMeter {
    pub height: f32,
    pub radius: f32,
    /// The track the peak is drawn on.
    pub track: Rgba,
    /// The peak itself.
    pub fill: Rgba,
}

/// The badge that leads each layout of the Keyboard language Flyout:
/// `modules.language.flyout.code`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CodeBadge {
    pub width: f32,
    pub height: f32,
    pub radius: f32,
    pub background: Rgba,
}

/// The large cover of the Media Flyout: `modules.media.flyout.cover`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MediaCover {
    pub size: f32,
    pub radius: f32,
    /// Behind the application's icon when the track has no cover.
    pub placeholder: Rgba,
}

/// The inline confirmation of the Windows Update Flyout:
/// `modules.windows-update.flyout.confirm`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Confirm {
    pub padding: f32,
    pub radius: f32,
    pub background: Rgba,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub flyout: Surface,
    pub panel: Surface,
    pub overlay: Surface,
    /// How each surface enters and leaves (Flyout, Panel, Overlay): [`Score::STILL`] while the
    /// Effect Popup motion is off, or does not apply to it. See [`Theme::motion`].
    motion: [Score; 3],
    /// The liquid each surface's material is made of, where the Effect Liquid is given it.
    /// Popup motion still opens and closes it. See [`Theme::liquid`].
    liquid: [Option<PopupLiquid>; 3],
    /// How deep the content of a liquid popup sits in its Custom Glass while the body moves:
    /// 0 floats on it, untouched; 1 takes the whole lens of the liquid. The Bar's and the Dock's
    /// setting. Their Content tone is not read: at rest a popup's content keeps its own colours, and
    /// it keeps them while it ripples, so that nothing changes when the ripple ends.
    pub content_depth: f32,
    pub flyout_anchor_gap: f32,
    pub flyout_screen_margin: f32,
    pub flyout_max_width: f32,
    pub panel_anchor_gap: f32,
    pub panel_screen_margin: f32,
    pub panel_width: f32,
    pub panel_height: f32,
    pub overlay_inset: f32,
    pub overlay_content_max_width: f32,
    /// The ink of the surface being drawn ([`current`], [`Theme::drawn_on`]): its text, its muted
    /// text and its accent. `strong` (the title of a Flyout, a chosen item, a figure) is the
    /// palette's while the surface's text is the palette's, and that text once the surface has a
    /// text of its own ([`strong_over`]). The other steps of `primary` stay the palette's.
    pub text: Rgba,
    pub muted: Rgba,
    pub strong: Rgba,
    /// The palette's text and strong text, which [`Theme::drawn_on`] compares an ink with.
    palette_text: Rgba,
    palette_strong: Rgba,
    pub primary: Rgba,
    /// `primary-200`: the call, the pulsed attention glow (the halo of the Bar update dot).
    pub primary_attention: Rgba,
    /// `primary-400`: what answers the hand one step above rest, the keyboard focus ring.
    pub primary_hover: Rgba,
    pub primary_soft: Rgba,
    pub primary_strong: Rgba,
    pub danger: Rgba,
    /// `--warn`: a nearly full volume in the Flyout of a Dock.
    pub warn: Rgba,
    /// Information blue: what a gesture is about to do (the move out of a group).
    pub info: Rgba,
    pub raised: Rgba,
    pub radius: f32,
    /// The live input meter of the Microphone Flyout.
    pub mic_level: LevelMeter,
    /// The code badge of the Keyboard language Flyout.
    pub language_code: CodeBadge,
    /// The large cover of the Media Flyout.
    pub media_cover: MediaCover,
    /// The restart confirmation of the Windows Update Flyout.
    pub windows_update_confirm: Confirm,
    /// The line that names a card in the GPU Flyout.
    pub gpu_adapter: GpuAdapterLine,
    /// The dot of a connected device in the Bluetooth Flyout.
    pub bluetooth_dot: StatusDot,
    /// The line that names a screen above its slider in the Brightness Flyout.
    pub brightness_screen: ScreenLine,
    /// The hour of the strip and the range bar of a day in the Weather Flyout.
    pub weather: WeatherParts,
    /// The tabs, quick durations, ring, stopwatch, alarms and chooser of the Timer tab of the
    /// Date & time Flyout.
    pub timer: TimerParts,
    /// The Launcher: its frame, field, sections, items and tiles.
    pub launcher: launcher::Look,
}

/// A small filled dot that says something is on (`modules.bluetooth.flyout.status-dot`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StatusDot {
    pub size: f32,
    pub color: Rgba,
}

/// The parts of the Brightness Flyout's screen line the Theme sets
/// (`modules.brightness.flyout.screen.*`): the padding around the name and its colour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenLine {
    /// Left, right.
    pub padding: [f32; 2],
    pub color: Rgba,
}

/// The parts of the Weather Flyout the Theme sets (`modules.weather.flyout.hour.*` and
/// `modules.weather.flyout.range.*`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeatherParts {
    /// Width of one hour of the strip.
    pub hour_width: f32,
    /// Top, bottom.
    pub hour_padding: [f32; 2],
    pub hour_radius: f32,
    /// Height and radius of the range bar of a day, its track and its fill.
    pub range_height: f32,
    pub range_radius: f32,
    pub range_track: Rgba,
    pub range_fill: Rgba,
}

/// The parts of the Date & time Flyout that the timer adds (`modules.datetime.flyout.*`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimerParts {
    pub tabs_radius: f32,
    pub tabs_border: Rgba,
    pub tab_radius: f32,
    pub tab_text: Rgba,
    pub tab_selected_background: Rgba,
    pub tab_selected_border: Rgba,
    pub tab_selected_text: Rgba,
    /// Height, radius, border and text of a quick duration.
    pub preset_height: f32,
    pub preset_radius: f32,
    pub preset_border: Rgba,
    pub preset_text: Rgba,
    /// The ring: its side, the track, the part that is left, and that part during a break.
    pub ring_size: f32,
    pub ring_track: Rgba,
    pub ring_progress: Rgba,
    pub ring_rest: Rgba,
    pub remaining_text: Rgba,
    pub status_text: Rgba,
    pub stopwatch_text: Rgba,
    pub alarm_time: Rgba,
    pub alarm_repeat: Rgba,
    pub segmented_radius: f32,
    pub segmented_border: Rgba,
    pub segment_radius: f32,
    pub segment_selected_background: Rgba,
    pub segment_selected_border: Rgba,
    pub segment_selected_text: Rgba,
}

/// The parts of the GPU Flyout's card line the Theme sets (`modules.gpu.flyout.adapter.*`): the
/// padding before the name and after the load, and the colour of each.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GpuAdapterLine {
    /// Left, right.
    pub padding: [f32; 2],
    pub label: Rgba,
    pub value: Rgba,
}

const fn rgba(hex: u32) -> Rgba {
    Rgba::new(
        ((hex >> 24) & 0xff) as f32 / 255.,
        ((hex >> 16) & 0xff) as f32 / 255.,
        ((hex >> 8) & 0xff) as f32 / 255.,
        (hex & 0xff) as f32 / 255.,
    )
}

const SURFACE: Rgba = rgba(0x0e0f13ff);
const RAISED: Rgba = rgba(0x14161cff);
const PRIMARY: Rgba = rgba(0xb853caff);
impl Default for Theme {
    /// Defaults resolved from the registry defaults alone, before the first
    /// `ToUi::Style`.
    fn default() -> Self {
        Self {
            // Before the first style the Effect Popup motion is taken to be on, as it is for a new
            // user: its tokens are absent from the registry defaults.
            motion: [Score::DEFAULT; 3],
            ..Self::from_style(&popup::defaults())
        }
    }
}

impl Theme {
    /// Hard-coded fallback, last resort if a registry default failed to evaluate (never
    /// observed on the `loof-style` side) — the base used *inside* `from_style`, never
    /// `Self::default()` itself: no circularity.
    fn hardcoded_fallback() -> Self {
        let flyout = Surface {
            background: faded(SURFACE, 0.72),
            material: loof_style::Material::Off,
            blur_radius: 1.5,
            veil: loof_shell_native::material_surface::SystemVeil::default(),
            item: RAISED,
            border_width: [1.; 4],
            border: faded(PRIMARY, 0.18),
            radius: 20.,
            glass: crate::glass::Glass::default(),
            ink: Ink {
                text: rgba(0xeceef2ff),
                muted: rgba(0x8a8f9eff),
                accent: PRIMARY,
            },
            wind: loof_shell_native::wind::Wind::OFF,
            weather: loof_style::weather::Weather::CLEAR,
        };
        Self {
            flyout,
            panel: flyout,
            overlay: Surface {
                background: faded(SURFACE, 0.86),
                border_width: [0.; 4],
                border: Rgba::TRANSPARENT,
                radius: 0.,
                ..flyout
            },
            // Before the first style, the Effect is taken to be on, as it is for a new user.
            motion: [Score::DEFAULT; 3],
            liquid: [None; 3],
            content_depth: 0.5,
            flyout_anchor_gap: 8.,
            flyout_screen_margin: 8.,
            flyout_max_width: 420.,
            panel_anchor_gap: 20.,
            panel_screen_margin: 8.,
            panel_width: 480.,
            panel_height: 720.,
            overlay_inset: 32.,
            overlay_content_max_width: 960.,
            text: flyout.ink.text,
            muted: flyout.ink.muted,
            strong: rgba(0xeceef2ff),
            palette_text: rgba(0xeceef2ff),
            palette_strong: rgba(0xeceef2ff),
            primary: flyout.ink.accent,
            primary_attention: rgba(0xdab9dfff),
            primary_hover: rgba(0xbe61ceff),
            primary_soft: rgba(0xd98be4ff),
            primary_strong: rgba(0x9934aaff),
            danger: rgba(0xe5636bff),
            warn: rgba(0xe8b34bff),
            info: rgba(0x4cc2ffff),
            raised: RAISED,
            radius: 8.,
            mic_level: LevelMeter {
                height: 4.,
                radius: 999.,
                track: faded(rgba(0xeceef2ff), 0.22),
                fill: faded(rgba(0xeceef2ff), 0.86),
            },
            language_code: CodeBadge {
                width: 28.,
                height: 20.,
                radius: 6.,
                background: faded(rgba(0xeceef2ff), 0.10),
            },
            media_cover: MediaCover {
                size: 200.,
                radius: 12.,
                placeholder: faded(rgba(0xeceef2ff), 0.10),
            },
            windows_update_confirm: Confirm {
                padding: 10.,
                radius: 8.,
                background: faded(rgba(0xeceef2ff), 0.08),
            },
            gpu_adapter: GpuAdapterLine {
                padding: [10., 10.],
                label: faded(rgba(0xeceef2ff), 0.86),
                value: faded(rgba(0xeceef2ff), 0.86),
            },
            bluetooth_dot: StatusDot {
                size: 6.,
                color: rgba(0x47c78aff),
            },
            brightness_screen: ScreenLine {
                padding: [10., 10.],
                color: rgba(0xeceef2ff),
            },
            weather: WeatherParts {
                hour_width: 40.,
                hour_padding: [4., 4.],
                hour_radius: 8.,
                range_height: 4.,
                range_radius: 2.,
                range_track: faded(rgba(0xeceef2ff), 0.22),
                range_fill: faded(rgba(0xeceef2ff), 0.86),
            },
            timer: TimerParts {
                tabs_radius: 10.,
                tabs_border: faded(rgba(0xeceef2ff), 0.1),
                tab_radius: 7.,
                tab_text: rgba(0x8a8f9eff),
                tab_selected_background: faded(PRIMARY, 0.16),
                tab_selected_border: faded(PRIMARY, 0.5),
                tab_selected_text: rgba(0xeceef2ff),
                preset_height: 28.,
                preset_radius: 8.,
                preset_border: faded(rgba(0xeceef2ff), 0.1),
                preset_text: faded(rgba(0xeceef2ff), 0.86),
                ring_size: 124.,
                ring_track: faded(rgba(0xeceef2ff), 0.5),
                ring_progress: faded(rgba(0xeceef2ff), 0.86),
                ring_rest: rgba(0x47c78aff),
                remaining_text: rgba(0xeceef2ff),
                status_text: rgba(0x8a8f9eff),
                stopwatch_text: rgba(0xeceef2ff),
                alarm_time: rgba(0xeceef2ff),
                alarm_repeat: rgba(0x8a8f9eff),
                segmented_radius: 10.,
                segmented_border: faded(rgba(0xeceef2ff), 0.1),
                segment_radius: 7.,
                segment_selected_background: faded(PRIMARY, 0.16),
                segment_selected_border: faded(PRIMARY, 0.5),
                segment_selected_text: rgba(0xeceef2ff),
            },
            launcher: launcher::Look::fallback(),
        }
    }
}

/// The parts of the Timer tab (`modules.datetime.flyout.*`).
fn read_timer(read: &crate::style_reader::Reader, base: TimerParts) -> TimerParts {
    use loof_registry::ids as id;
    TimerParts {
        tabs_radius: read.length(id::MODULES_DATETIME_FLYOUT_TABS_RADIUS, base.tabs_radius),
        tabs_border: read.color(
            id::MODULES_DATETIME_FLYOUT_TABS_BORDER_COLOR,
            base.tabs_border,
        ),
        tab_radius: read.length(id::MODULES_DATETIME_FLYOUT_TAB_RADIUS, base.tab_radius),
        tab_text: read.color(id::MODULES_DATETIME_FLYOUT_TAB_TEXT_COLOR, base.tab_text),
        tab_selected_background: read.color(
            id::MODULES_DATETIME_FLYOUT_TAB_SELECTED_BACKGROUND_COLOR,
            base.tab_selected_background,
        ),
        tab_selected_border: read.color(
            id::MODULES_DATETIME_FLYOUT_TAB_SELECTED_BORDER_COLOR,
            base.tab_selected_border,
        ),
        tab_selected_text: read.color(
            id::MODULES_DATETIME_FLYOUT_TAB_SELECTED_TEXT_COLOR,
            base.tab_selected_text,
        ),
        preset_height: read.length(id::MODULES_DATETIME_FLYOUT_PRESET_SIZE, base.preset_height),
        preset_radius: read.length(
            id::MODULES_DATETIME_FLYOUT_PRESET_RADIUS,
            base.preset_radius,
        ),
        preset_border: read.color(
            id::MODULES_DATETIME_FLYOUT_PRESET_BORDER_COLOR,
            base.preset_border,
        ),
        preset_text: read.color(
            id::MODULES_DATETIME_FLYOUT_PRESET_TEXT_COLOR,
            base.preset_text,
        ),
        ring_size: read.length(id::MODULES_DATETIME_FLYOUT_RING_SIZE, base.ring_size),
        ring_track: read.color(
            id::MODULES_DATETIME_FLYOUT_RING_BACKGROUND_COLOR,
            base.ring_track,
        ),
        ring_progress: read.color(
            id::MODULES_DATETIME_FLYOUT_RING_TEXT_COLOR,
            base.ring_progress,
        ),
        ring_rest: read.color(
            id::MODULES_DATETIME_FLYOUT_RING_REST_TEXT_COLOR,
            base.ring_rest,
        ),
        remaining_text: read.color(
            id::MODULES_DATETIME_FLYOUT_REMAINING_TEXT_COLOR,
            base.remaining_text,
        ),
        status_text: read.color(
            id::MODULES_DATETIME_FLYOUT_STATUS_TEXT_COLOR,
            base.status_text,
        ),
        stopwatch_text: read.color(
            id::MODULES_DATETIME_FLYOUT_STOPWATCH_TEXT_COLOR,
            base.stopwatch_text,
        ),
        alarm_time: read.color(
            id::MODULES_DATETIME_FLYOUT_ALARM_TIME_TEXT_COLOR,
            base.alarm_time,
        ),
        alarm_repeat: read.color(
            id::MODULES_DATETIME_FLYOUT_ALARM_REPEAT_TEXT_COLOR,
            base.alarm_repeat,
        ),
        segmented_radius: read.length(
            id::MODULES_DATETIME_FLYOUT_SEGMENTED_RADIUS,
            base.segmented_radius,
        ),
        segmented_border: read.color(
            id::MODULES_DATETIME_FLYOUT_SEGMENTED_BORDER_COLOR,
            base.segmented_border,
        ),
        segment_radius: read.length(
            id::MODULES_DATETIME_FLYOUT_SEGMENT_RADIUS,
            base.segment_radius,
        ),
        segment_selected_background: read.color(
            id::MODULES_DATETIME_FLYOUT_SEGMENT_SELECTED_BACKGROUND_COLOR,
            base.segment_selected_background,
        ),
        segment_selected_border: read.color(
            id::MODULES_DATETIME_FLYOUT_SEGMENT_SELECTED_BORDER_COLOR,
            base.segment_selected_border,
        ),
        segment_selected_text: read.color(
            id::MODULES_DATETIME_FLYOUT_SEGMENT_SELECTED_TEXT_COLOR,
            base.segment_selected_text,
        ),
    }
}

/// Background and frame of a surface: goes through the shared `Reader`
/// (`crate::style_reader::Reader`), which records the ids read in tests.
fn read_surface(
    read: &crate::style_reader::Reader,
    tokens: popup::Surface,
    base: Surface,
) -> Surface {
    Surface {
        background: read.color(tokens.background_color.id, base.background),
        material: read.material(tokens.background_material.id, base.material),
        blur_radius: read.length(tokens.background_blur_radius.id, base.blur_radius),
        veil: read.veil(tokens.veil, base.veil),
        item: read.color(tokens.item_background_color.id, base.item),
        border_width: std::array::from_fn(|side| {
            read.length(tokens.border_width[side].id, base.border_width[side])
        }),
        border: read.color(tokens.border_color.id, base.border),
        radius: read.length(tokens.radius.id, base.radius),
        glass: crate::glass::Glass::from_style(read.style(), tokens.glass),
        ink: Ink {
            text: read.color(tokens.text.id, base.ink.text),
            muted: read.color(tokens.muted_text.id, base.ink.muted),
            accent: read.color(tokens.accent.id, base.ink.accent),
        },
        wind: base.wind,
        weather: base.weather,
    }
}

impl Theme {
    pub fn from_style(style: &Style) -> Self {
        let mut base = Self::hardcoded_fallback();
        let read = crate::style_reader::Reader::new(style);
        // A style without a surface's ink (an old core) draws it in the palette's, as before.
        let palette = Ink {
            text: read.color(loof_registry::ids::PALETTE_SEMANTIC_TEXT, base.text),
            muted: read.color(loof_registry::ids::PALETTE_SEMANTIC_TEXT_MUTED, base.muted),
            accent: read.color(loof_registry::ids::PALETTE_PRIMARY_500, base.primary),
        };
        for surface in [&mut base.flyout, &mut base.panel, &mut base.overlay] {
            surface.ink = palette;
        }
        // The wind of Windy, the rain of Rainy and the flashes of Lightning over each kind
        // of popup the Effects apply to.
        let windy = |surface: Surface, kind: PresentationKind| Surface {
            wind: crate::materials::wind_of(loof_style::windy::Windy::for_popup(style, kind)),
            weather: crate::materials::weather_of(loof_style::weather::Weather::for_popup(
                style, kind,
            )),
            ..surface
        };
        let flyout = windy(
            read_surface(&read, popup::flyout(), base.flyout),
            PresentationKind::Flyout,
        );
        let palette_strong = read.color(loof_registry::ids::PALETTE_TEXT_STRONG, base.strong);
        Self {
            flyout,
            panel: windy(
                read_surface(&read, popup::panel(), base.panel),
                PresentationKind::Panel,
            ),
            overlay: windy(
                read_surface(&read, popup::overlay(), base.overlay),
                PresentationKind::Overlay,
            ),
            // The Effect's own tokens are absent while it is off: the surfaces then stay still.
            motion: PresentationKind::ALL
                .map(|kind| Score::from_style(style, kind).unwrap_or(Score::STILL)),
            liquid: PresentationKind::ALL.map(|kind| PopupLiquid::from_style(style, kind)),
            content_depth: read
                .number(
                    loof_registry::ids::SHELL_BACKGROUND_CUSTOM_GLASS_CONTENT_DEPTH,
                    base.content_depth,
                )
                .clamp(0., 1.),
            flyout_anchor_gap: read.length(
                loof_registry::ids::SURFACES_FLYOUT_GEOMETRY_ANCHOR_GAP,
                base.flyout_anchor_gap,
            ),
            flyout_screen_margin: read.length(
                loof_registry::ids::SURFACES_FLYOUT_GEOMETRY_SCREEN_MARGIN,
                base.flyout_screen_margin,
            ),
            flyout_max_width: read.length(
                loof_registry::ids::SURFACES_FLYOUT_GEOMETRY_MAX_WIDTH,
                base.flyout_max_width,
            ),
            panel_anchor_gap: read.length(
                loof_registry::ids::SURFACES_PANEL_GEOMETRY_ANCHOR_GAP,
                base.panel_anchor_gap,
            ),
            panel_screen_margin: read.length(
                loof_registry::ids::SURFACES_PANEL_GEOMETRY_SCREEN_MARGIN,
                base.panel_screen_margin,
            ),
            panel_width: read.length(
                loof_registry::ids::SURFACES_PANEL_GEOMETRY_WIDTH,
                base.panel_width,
            ),
            panel_height: read.length(
                loof_registry::ids::SURFACES_PANEL_GEOMETRY_HEIGHT,
                base.panel_height,
            ),
            overlay_inset: read.length(
                loof_registry::ids::SURFACES_OVERLAY_GEOMETRY_INSET,
                base.overlay_inset,
            ),
            overlay_content_max_width: read.length(
                loof_registry::ids::SURFACES_OVERLAY_GEOMETRY_CONTENT_MAX_WIDTH,
                base.overlay_content_max_width,
            ),
            // The Flyout's ink until a popup of another surface is drawn (`drawn_on`).
            text: flyout.ink.text,
            muted: flyout.ink.muted,
            strong: strong_over(flyout.ink.text, palette.text, palette_strong),
            palette_text: palette.text,
            palette_strong,
            primary: flyout.ink.accent,
            primary_attention: read.color(
                loof_registry::ids::PALETTE_PRIMARY_200,
                base.primary_attention,
            ),
            primary_hover: read.color(loof_registry::ids::PALETTE_PRIMARY_400, base.primary_hover),
            primary_soft: read.color(loof_registry::ids::PALETTE_PRIMARY_300, base.primary_soft),
            primary_strong: read
                .color(loof_registry::ids::PALETTE_PRIMARY_600, base.primary_strong),
            danger: read.color(loof_registry::ids::PALETTE_FEEDBACK_DANGER, base.danger),
            warn: read.color(loof_registry::ids::PALETTE_FEEDBACK_WARN, base.warn),
            info: read.color(loof_registry::ids::PALETTE_FEEDBACK_INFO, base.info),
            raised: read.color(loof_registry::ids::PALETTE_PLANE_RAISED, base.raised),
            radius: read.length(loof_registry::ids::SHAPE_RADIUS, base.radius),
            mic_level: LevelMeter {
                height: read
                    .length(
                        loof_registry::ids::MODULES_MIC_FLYOUT_LEVEL_HEIGHT,
                        base.mic_level.height,
                    )
                    .max(0.),
                radius: read
                    .length(
                        loof_registry::ids::MODULES_MIC_FLYOUT_LEVEL_RADIUS,
                        base.mic_level.radius,
                    )
                    .max(0.),
                track: read.color(
                    loof_registry::ids::MODULES_MIC_FLYOUT_LEVEL_BACKGROUND_COLOR,
                    base.mic_level.track,
                ),
                fill: read.color(
                    loof_registry::ids::MODULES_MIC_FLYOUT_LEVEL_FILL_BACKGROUND_COLOR,
                    base.mic_level.fill,
                ),
            },
            language_code: CodeBadge {
                width: read
                    .length(
                        loof_registry::ids::MODULES_LANGUAGE_FLYOUT_CODE_WIDTH,
                        base.language_code.width,
                    )
                    .max(0.),
                height: read
                    .length(
                        loof_registry::ids::MODULES_LANGUAGE_FLYOUT_CODE_HEIGHT,
                        base.language_code.height,
                    )
                    .max(0.),
                radius: read
                    .length(
                        loof_registry::ids::MODULES_LANGUAGE_FLYOUT_CODE_RADIUS,
                        base.language_code.radius,
                    )
                    .max(0.),
                background: read.color(
                    loof_registry::ids::MODULES_LANGUAGE_FLYOUT_CODE_BACKGROUND_COLOR,
                    base.language_code.background,
                ),
            },
            media_cover: MediaCover {
                size: read
                    .length(
                        loof_registry::ids::MODULES_MEDIA_FLYOUT_COVER_SIZE,
                        base.media_cover.size,
                    )
                    .max(0.),
                radius: read
                    .length(
                        loof_registry::ids::MODULES_MEDIA_FLYOUT_COVER_RADIUS,
                        base.media_cover.radius,
                    )
                    .max(0.),
                placeholder: read.color(
                    loof_registry::ids::MODULES_MEDIA_FLYOUT_COVER_BACKGROUND_COLOR,
                    base.media_cover.placeholder,
                ),
            },
            windows_update_confirm: Confirm {
                padding: read
                    .length(
                        loof_registry::ids::MODULES_WINDOWS_UPDATE_FLYOUT_CONFIRM_PADDING,
                        base.windows_update_confirm.padding,
                    )
                    .max(0.),
                radius: read
                    .length(
                        loof_registry::ids::MODULES_WINDOWS_UPDATE_FLYOUT_CONFIRM_RADIUS,
                        base.windows_update_confirm.radius,
                    )
                    .max(0.),
                background: read.color(
                    loof_registry::ids::MODULES_WINDOWS_UPDATE_FLYOUT_CONFIRM_BACKGROUND_COLOR,
                    base.windows_update_confirm.background,
                ),
            },
            gpu_adapter: GpuAdapterLine {
                padding: [
                    read.length(
                        loof_registry::ids::MODULES_GPU_FLYOUT_ADAPTER_PADDING_LEFT,
                        base.gpu_adapter.padding[0],
                    ),
                    read.length(
                        loof_registry::ids::MODULES_GPU_FLYOUT_ADAPTER_PADDING_RIGHT,
                        base.gpu_adapter.padding[1],
                    ),
                ],
                label: read.color(
                    loof_registry::ids::MODULES_GPU_FLYOUT_ADAPTER_LABEL_TEXT_COLOR,
                    base.gpu_adapter.label,
                ),
                value: read.color(
                    loof_registry::ids::MODULES_GPU_FLYOUT_ADAPTER_VALUE_TEXT_COLOR,
                    base.gpu_adapter.value,
                ),
            },
            bluetooth_dot: StatusDot {
                size: read.length(
                    loof_registry::ids::MODULES_BLUETOOTH_FLYOUT_STATUS_DOT_SIZE,
                    base.bluetooth_dot.size,
                ),
                color: read.color(
                    loof_registry::ids::MODULES_BLUETOOTH_FLYOUT_STATUS_DOT_BACKGROUND_COLOR,
                    base.bluetooth_dot.color,
                ),
            },
            brightness_screen: ScreenLine {
                padding: [
                    read.length(
                        loof_registry::ids::MODULES_BRIGHTNESS_FLYOUT_SCREEN_PADDING_LEFT,
                        base.brightness_screen.padding[0],
                    ),
                    read.length(
                        loof_registry::ids::MODULES_BRIGHTNESS_FLYOUT_SCREEN_PADDING_RIGHT,
                        base.brightness_screen.padding[1],
                    ),
                ],
                color: read.color(
                    loof_registry::ids::MODULES_BRIGHTNESS_FLYOUT_SCREEN_TEXT_COLOR,
                    base.brightness_screen.color,
                ),
            },
            weather: WeatherParts {
                hour_width: read.length(
                    loof_registry::ids::MODULES_WEATHER_FLYOUT_HOUR_SIZE,
                    base.weather.hour_width,
                ),
                hour_padding: [
                    read.length(
                        loof_registry::ids::MODULES_WEATHER_FLYOUT_HOUR_PADDING_TOP,
                        base.weather.hour_padding[0],
                    ),
                    read.length(
                        loof_registry::ids::MODULES_WEATHER_FLYOUT_HOUR_PADDING_BOTTOM,
                        base.weather.hour_padding[1],
                    ),
                ],
                hour_radius: read.length(
                    loof_registry::ids::MODULES_WEATHER_FLYOUT_HOUR_RADIUS,
                    base.weather.hour_radius,
                ),
                range_height: read.length(
                    loof_registry::ids::MODULES_WEATHER_FLYOUT_RANGE_SIZE,
                    base.weather.range_height,
                ),
                range_radius: read.length(
                    loof_registry::ids::MODULES_WEATHER_FLYOUT_RANGE_RADIUS,
                    base.weather.range_radius,
                ),
                range_track: read.color(
                    loof_registry::ids::MODULES_WEATHER_FLYOUT_RANGE_BACKGROUND_COLOR,
                    base.weather.range_track,
                ),
                range_fill: read.color(
                    loof_registry::ids::MODULES_WEATHER_FLYOUT_RANGE_FILL_BACKGROUND_COLOR,
                    base.weather.range_fill,
                ),
            },
            timer: read_timer(&read, base.timer),
            launcher: launcher::Look::from_style(&read, base.launcher),
        }
    }

    pub fn surface(&self, kind: Kind) -> &Surface {
        match kind {
            Kind::Flyout => &self.flyout,
            Kind::Panel => &self.panel,
            Kind::Overlay => &self.overlay,
        }
    }

    /// The surface the Launcher is drawn on in the presentation that borrows `kind`: that popup's,
    /// with what the Theme sets for the Launcher over it.
    pub fn launcher_surface(&self, kind: Kind) -> Surface {
        self.launcher.surface(self.surface(kind))
    }

    /// How a surface of `kind` enters and leaves by the Effect Popup motion, liquid or not.
    pub fn motion(&self, kind: Kind) -> Score {
        self.motion[kind.presentation().index()]
    }

    /// The liquid a surface of `kind` is made of, where the Effect Liquid applies to it: the inertia
    /// of [`Self::motion`] sloshes it (`loof_style::popup_body`).
    pub fn liquid(&self, kind: Kind) -> Option<PopupLiquid> {
        self.liquid[kind.presentation().index()]
    }

    /// This Theme as a view on a `kind` popup reads it: `text`, `muted` and `primary` are that
    /// surface's ink, and `strong` follows its text.
    pub fn drawn_on(&self, kind: Kind) -> Self {
        let ink = self.surface(kind).ink;
        Self {
            text: ink.text,
            muted: ink.muted,
            strong: strong_over(ink.text, self.palette_text, self.palette_strong),
            primary: ink.accent,
            ..self.clone()
        }
    }
}

/// The strong text over a surface whose text is `text`: the palette's strong text while the
/// surface draws in the palette's text, so that nothing changes without a setting, and the
/// surface's own text otherwise. A title left in the palette's strong text over a surface that
/// chose its text would be the one line that does not follow `Text color`.
fn strong_over(text: Rgba, palette_text: Rgba, palette_strong: Rgba) -> Rgba {
    if text == palette_text {
        palette_strong
    } else {
        text
    }
}

thread_local! {
    /// Style received by the Popup connection; Gloof defaults before the first one.
    static THEME: RefCell<Theme> = RefCell::new(Theme::default());
    /// The surface of the window being drawn, whose ink [`current`] gives.
    static DRAWING: std::cell::Cell<Kind> = const { std::cell::Cell::new(Kind::Flyout) };
    /// Custom Glass settings of the popups, from the same style.
    static GLASS: std::cell::Cell<crate::material_surface::GlassProbeSettings> =
        std::cell::Cell::new(crate::materials::default_glass());
}

/// New style of the Popup connection.
pub fn set_style(style: &Style) {
    THEME.with_borrow_mut(|theme| *theme = Theme::from_style(style));
    GLASS.with(|glass| glass.set(crate::materials::glass_from_style(style)));
}

/// Current Custom Glass settings of the popups.
pub fn glass() -> crate::material_surface::GlassProbeSettings {
    GLASS.with(std::cell::Cell::get)
}

/// [`glass`] for a popup drawn on `surface`, with the wind of Windy, the rain of Rainy and the
/// flashes of Lightning over it.
pub fn glass_on(surface: &Surface) -> crate::material_surface::GlassProbeSettings {
    crate::material_surface::GlassProbeSettings {
        wind: surface.wind,
        weather: surface.weather,
        ..glass()
    }
}

/// Current appearance of the popups, with the ink of the surface being drawn ([`draw_on`]).
pub fn current() -> Theme {
    THEME.with_borrow(|theme| theme.drawn_on(DRAWING.get()))
}

/// The surface whose window is being drawn: the views that read [`current`] during that draw take
/// its ink. GPUI draws one window at a time, and the views of a window render after its root
/// view, so each root sets it first: a popup's `Stage` to its surface, and the windows that borrow
/// the Flyout's look (the Bar, the Dock, a folder) to the Flyout.
pub fn draw_on(kind: Kind) {
    DRAWING.set(kind);
}

/// What an icon of a Flyout lies on, without cloning the whole Theme: the tray asks for it once
/// per cell.
pub fn icon_ground() -> crate::icon_filter::Ground {
    THEME.with_borrow(|theme| crate::icon_filter::Ground {
        background: theme.flyout.background,
        text: theme.flyout.ink.text,
    })
}

/// The look of the Launcher, without cloning the whole Theme: the view asks for it at each frame
/// and at each wheel notch.
pub fn launcher_look() -> launcher::Look {
    THEME.with_borrow(|theme| theme.launcher)
}

/// Corners of the rows, cells and buttons of the popups (`shape.radius`), without cloning the
/// whole Theme: a view asks for it once per cell.
pub fn radius() -> f32 {
    THEME.with_borrow(|theme| theme.radius)
}

#[cfg(test)]
mod tests {
    use super::*;
    use loof_style::{Declaration, Layer, Origin, resolve};

    /// A window that hugs an asymmetric border takes the left and right sides for its
    /// width, the top and bottom ones for its height; equal sides give twice one of them.
    #[test]
    fn the_border_takes_its_sides_from_the_width_and_the_height_of_the_window() {
        let mut surface = Theme::from_style(&style(&[])).flyout;
        surface.border_width = [4., 1., 2., 0.];
        assert_eq!(surface.border_horizontal(), 1.);
        assert_eq!(surface.border_vertical(), 6.);
        assert_eq!(surface.widest_border_width(), 4.);
        surface.border_width = [-1., 3., 0., 3.];
        assert_eq!(surface.border_vertical(), 0.);
        assert_eq!(surface.border_horizontal(), 6.);
        surface.border_width = [1.; 4];
        assert_eq!(surface.border_horizontal(), 2.);
        assert_eq!(surface.border_vertical(), 2.);
    }

    /// Each surface reads its own veil; without a declaration it is the historical one.
    #[test]
    fn each_surface_reads_its_veil_and_defaults_to_the_historical_one() {
        use loof_shell_native::material_surface::SystemVeil;
        let theme = Theme::from_style(&style(&[]));
        for surface in [theme.flyout, theme.panel, theme.overlay] {
            assert_eq!(surface.veil, SystemVeil::default());
        }
        let theme = Theme::from_style(&style(&[
            ("--panel-background-veil-color", "#a0b0c0"),
            ("--panel-background-veil-strength", "0.9"),
            ("--panel-background-veil-depth", "0.05"),
        ]));
        assert_eq!(theme.panel.veil.color, (0xa0, 0xb0, 0xc0));
        assert_eq!(
            (theme.panel.veil.strength, theme.panel.veil.depth),
            (0.9, 0.05)
        );
        assert_eq!(theme.flyout.veil, SystemVeil::default());
        assert_eq!(theme.overlay.veil, SystemVeil::default());
    }

    fn style(declarations: &[(&str, &str)]) -> Style {
        resolve(
            popup::tokens(),
            &[Layer {
                origin: Origin::Theme,
                declarations: declarations
                    .iter()
                    .map(|(name, raw)| Declaration {
                        name: (*name).to_owned(),
                        raw: (*raw).to_owned(),
                    })
                    .collect(),
            }],
        )
    }

    /// The style the core sends: the registry defaults, then the Theme's values (by id).
    fn style_over_defaults(values: &[(&str, &str)]) -> Style {
        let values = values
            .iter()
            .map(|(id, value)| ((*id).to_owned(), (*value).to_owned()))
            .collect();
        crate::theme_captures::style(popup::tokens(), &values)
    }

    /// Without a value of its own, each surface draws in the palette's text, muted text and
    /// `primary-500`, as before; the Theme's top-level ink is the Flyout's.
    #[test]
    fn each_surface_draws_in_the_palette_ink_by_default() {
        let theme = Theme::from_style(&style_over_defaults(&[
            ("palette.semantic.text", "#102030"),
            ("palette.semantic.text-muted", "#405060"),
            ("palette.primary.500", "#708090"),
        ]));
        let palette = Ink {
            text: rgba(0x102030ff),
            muted: rgba(0x405060ff),
            accent: rgba(0x708090ff),
        };
        for kind in [Kind::Flyout, Kind::Panel, Kind::Overlay] {
            assert_eq!(theme.surface(kind).ink, palette, "{kind:?}");
            let drawn = theme.drawn_on(kind);
            assert_eq!(
                (drawn.text, drawn.muted, drawn.primary),
                (palette.text, palette.muted, palette.accent)
            );
            // Without a text of its own, a surface keeps the palette's strong text.
            assert_eq!(drawn.strong, theme.palette_strong);
            assert_ne!(drawn.strong, drawn.text);
        }
        assert_eq!(
            (theme.text, theme.muted, theme.primary),
            (palette.text, palette.muted, palette.accent)
        );
        // A style without any ink (an old core) keeps the palette's.
        let bare = Theme::from_style(&style(&[("--primary-500", "#708090")]));
        assert_eq!(bare.panel.ink.accent, rgba(0x708090ff));
    }

    /// The ink of All popups reaches the three surfaces; one surface's own ink stays its own,
    /// and the views on another surface keep All popups'.
    #[test]
    fn all_popups_set_the_ink_and_a_surface_keeps_its_own() {
        let common = Ink {
            text: rgba(0xffffffff),
            muted: rgba(0xccccccff),
            accent: rgba(0xff3366ff),
        };
        let theme = Theme::from_style(&style_over_defaults(&[
            ("surfaces.common.composed.text", "#ffffff"),
            ("surfaces.common.composed.muted-text", "#cccccc"),
            ("surfaces.common.composed.accent", "#ff3366"),
        ]));
        for kind in [Kind::Flyout, Kind::Panel, Kind::Overlay] {
            assert_eq!(theme.surface(kind).ink, common, "{kind:?}");
        }
        let theme = Theme::from_style(&style_over_defaults(&[
            ("surfaces.common.composed.text", "#ffffff"),
            ("surfaces.common.composed.muted-text", "#cccccc"),
            ("surfaces.common.composed.accent", "#ff3366"),
            ("surfaces.flyout.composed.text", "#112233"),
            ("surfaces.flyout.composed.accent", "#00aa55"),
        ]));
        assert_eq!(
            theme.flyout.ink,
            Ink {
                text: rgba(0x112233ff),
                muted: common.muted,
                accent: rgba(0x00aa55ff),
            }
        );
        assert_eq!(theme.panel.ink, common);
        assert_eq!(theme.overlay.ink, common);
        // The views take the ink of the surface being drawn.
        set_style(&style_over_defaults(&[
            ("surfaces.common.composed.text", "#ffffff"),
            ("surfaces.flyout.composed.text", "#112233"),
        ]));
        draw_on(Kind::Panel);
        assert_eq!(current().text, rgba(0xffffffff));
        draw_on(Kind::Flyout);
        assert_eq!(current().text, rgba(0x112233ff));
        // The title of a Flyout and its other strong lines follow the text the surface chose.
        assert_eq!(current().strong, rgba(0x112233ff));
        assert_eq!(icon_ground().text, rgba(0x112233ff));
        draw_on(Kind::Overlay);
        assert_eq!(current().text, rgba(0xffffffff));
        // The icons of a Flyout lie on the Flyout, whatever is being drawn.
        assert_eq!(icon_ground().text, rgba(0x112233ff));
    }

    #[test]
    fn the_gpu_card_line_reads_its_padding_and_its_colours() {
        let theme = Theme::from_style(&style(&[
            ("modules.gpu.flyout.adapter.padding.left", "24px"),
            ("modules.gpu.flyout.adapter.padding.right", "4px"),
            ("modules.gpu.flyout.adapter.label.text.color", "#102030"),
            ("modules.gpu.flyout.adapter.value.text.color", "#405060"),
        ]));
        assert_eq!(theme.gpu_adapter.padding, [24., 4.]);
        assert_eq!(theme.gpu_adapter.label, rgba(0x102030ff));
        assert_eq!(theme.gpu_adapter.value, rgba(0x405060ff));
        // Without a value, the line is that of the other Flyout rows.
        let default = Theme::from_style(&style(&[])).gpu_adapter;
        assert_eq!(default.padding, [10., 10.]);
        assert_eq!(default.label, faded(theme.text, 0.86));
        assert_eq!(default.value, faded(theme.text, 0.86));
    }

    #[test]
    fn the_bluetooth_dot_reads_its_size_and_its_colour() {
        let theme = Theme::from_style(&style(&[
            ("modules.bluetooth.flyout.status-dot.size", "9px"),
            (
                "modules.bluetooth.flyout.status-dot.background.color",
                "#102030",
            ),
        ]));
        assert_eq!(theme.bluetooth_dot.size, 9.);
        assert_eq!(theme.bluetooth_dot.color, rgba(0x102030ff));
        // Without a value, the dot is the success colour of the palette.
        let default = Theme::from_style(&style(&[])).bluetooth_dot;
        assert_eq!(default.size, 6.);
        assert_eq!(default.color, rgba(0x47c78aff));
    }

    #[test]
    fn the_brightness_screen_line_reads_its_padding_and_its_colour() {
        let theme = Theme::from_style(&style(&[
            ("modules.brightness.flyout.screen.padding.left", "24px"),
            ("modules.brightness.flyout.screen.padding.right", "4px"),
            ("modules.brightness.flyout.screen.text.color", "#102030"),
        ]));
        assert_eq!(theme.brightness_screen.padding, [24., 4.]);
        assert_eq!(theme.brightness_screen.color, rgba(0x102030ff));
        // Without a value, the name is in the text colour of the Flyout, 10 px from the edges.
        let default = Theme::from_style(&style(&[])).brightness_screen;
        assert_eq!(default.padding, [10., 10.]);
        assert_eq!(default.color, theme.text);
    }

    #[test]
    fn the_timer_tab_reads_its_parts_and_defaults_to_the_text_and_primary_colours() {
        let theme = Theme::from_style(&style(&[
            ("modules.datetime.flyout.tabs.radius", "4px"),
            ("modules.datetime.flyout.tab.selected.text.color", "#102030"),
            ("modules.datetime.flyout.preset.size", "32px"),
            ("modules.datetime.flyout.ring.size", "140px"),
            ("modules.datetime.flyout.ring.background.color", "#112233"),
            ("modules.datetime.flyout.ring.rest.text.color", "#223344"),
            ("modules.datetime.flyout.alarm.time.text.color", "#334455"),
            (
                "modules.datetime.flyout.segment.selected.border.color",
                "#445566",
            ),
        ]));
        let parts = theme.timer;
        assert_eq!(parts.tabs_radius, 4.);
        assert_eq!(parts.tab_selected_text, rgba(0x102030ff));
        assert_eq!(parts.preset_height, 32.);
        assert_eq!(parts.ring_size, 140.);
        assert_eq!(parts.ring_track, rgba(0x112233ff));
        assert_eq!(parts.ring_rest, rgba(0x223344ff));
        assert_eq!(parts.alarm_time, rgba(0x334455ff));
        assert_eq!(parts.segment_selected_border, rgba(0x445566ff));
        // Without a value: the measures are in the text colour, the break in the success colour,
        // the selection in the primary colour over the surface.
        let default = Theme::from_style(&style(&[])).timer;
        assert_eq!(default.tabs_radius, 10.);
        assert_eq!(default.preset_height, 28.);
        assert_eq!(default.ring_size, 124.);
        assert_eq!(default.ring_progress, faded(theme.text, 0.86));
        assert_eq!(default.ring_track, faded(theme.text, 0.5));
        assert_eq!(default.ring_rest, rgba(0x47c78aff));
        assert_eq!(default.tab_selected_background, faded(theme.primary, 0.16));
        assert_eq!(default.tab_selected_border, faded(theme.primary, 0.5));
        assert_eq!(default.remaining_text, theme.strong);
    }

    #[test]
    fn the_weather_flyout_reads_its_hour_and_its_range_bar() {
        let theme = Theme::from_style(&style(&[
            ("modules.weather.flyout.hour.size", "52px"),
            ("modules.weather.flyout.hour.radius", "3px"),
            ("modules.weather.flyout.hour.padding.top", "6px"),
            ("modules.weather.flyout.hour.padding.bottom", "2px"),
            ("modules.weather.flyout.range.size", "6px"),
            ("modules.weather.flyout.range.radius", "1px"),
            ("modules.weather.flyout.range.background.color", "#102030"),
            (
                "modules.weather.flyout.range.fill.background.color",
                "#405060",
            ),
        ]));
        let parts = theme.weather;
        assert_eq!((parts.hour_width, parts.hour_radius), (52., 3.));
        assert_eq!(parts.hour_padding, [6., 2.]);
        assert_eq!((parts.range_height, parts.range_radius), (6., 1.));
        assert_eq!(parts.range_track, rgba(0x102030ff));
        assert_eq!(parts.range_fill, rgba(0x405060ff));
        // Without a value: the strip of the mockup, the track and the fill in the text colour.
        let default = Theme::from_style(&style(&[])).weather;
        assert_eq!((default.hour_width, default.hour_radius), (40., 8.));
        assert_eq!(default.hour_padding, [4., 4.]);
        assert_eq!((default.range_height, default.range_radius), (4., 2.));
        assert_eq!(default.range_track, faded(theme.text, 0.22));
        assert_eq!(default.range_fill, faded(theme.text, 0.86));
    }

    #[test]
    fn each_surface_reads_its_own_frame_and_keeps_gloof_defaults() {
        let theme = Theme::from_style(&style(&[
            ("--panel-background-color", "#10203080"),
            ("--panel-radius", "12px"),
            ("--panel-width", "600px"),
            ("--overlay-inset", "48px"),
            ("--flyout-border-color", "rgba(0, 0, 0, .4)"),
        ]));
        assert!((theme.panel.background.a - 0.5).abs() < 0.005);
        assert_eq!(theme.panel.radius, 12.);
        assert_eq!(theme.panel_width, 600.);
        assert_eq!(theme.overlay_inset, 48.);
        assert!((theme.flyout.border.a - 0.4).abs() < 1e-6);
        // Missing tokens: values of `popup.css`.
        assert_eq!(theme.flyout.radius, 20.);
        assert_eq!(theme.overlay.radius, 0.);
        assert_eq!(theme.panel_height, 720.);
    }

    /// The style of the popup slice with the Effect Popup motion's tokens on top, as the core
    /// resolves it: `effect` is the Effect layer (CSS names of the tokens it declares).
    fn style_with_effect(effect: &[(&str, &str)]) -> Style {
        let mut tokens = popup::tokens().to_vec();
        tokens.extend(popup::motion_tokens());
        tokens.extend(popup::liquid_tokens());
        resolve(
            &tokens,
            &[
                loof_style::derive::registry_layer(popup::tokens()),
                Layer {
                    origin: Origin::Effect,
                    declarations: effect
                        .iter()
                        .map(|(name, raw)| Declaration {
                            name: (*name).to_owned(),
                            raw: (*raw).to_owned(),
                        })
                        .collect(),
                },
            ],
        )
    }

    /// The Effect at its defaults, applied to the Flyout and the Panel only: what the core writes
    /// of version 3, the components of the entrance, the exit's mirror.
    const MOTION_DEFAULTS: &[(&str, &str)] = &[
        ("--gloof-effect-surface-motion-origin", "center"),
        ("--gloof-effect-surface-motion-enter-duration", "180"),
        ("--gloof-effect-surface-motion-exit-duration", "140"),
        ("--gloof-effect-surface-motion-exit-mirror", "1"),
        ("--gloof-effect-surface-motion-zoom", "1"),
        ("--gloof-effect-surface-motion-zoom-from", ".92"),
        ("--gloof-effect-surface-motion-fade", "1"),
        ("--gloof-effect-surface-motion-slide", "0"),
        ("--gloof-effect-surface-motion-bounce", "0"),
        ("--gloof-effect-surface-motion-funnel", "0"),
        ("--gloof-effect-surface-motion-flyout", "1"),
        ("--gloof-effect-surface-motion-panel", "1"),
        ("--gloof-effect-surface-motion-overlay", "0"),
    ];

    /// How the popups enter and leave is the Effect's: each surface reads it from the
    /// Effect's tokens, and is still where the Effect is off or does not apply.
    #[test]
    fn the_surfaces_move_as_the_effect_says_and_stay_still_without_it() {
        let theme = Theme::from_style(&style_with_effect(MOTION_DEFAULTS));
        assert_eq!(theme.motion(Kind::Flyout), Score::DEFAULT);
        assert_eq!(theme.motion(Kind::Panel), Score::DEFAULT);
        assert_eq!(
            theme.motion(Kind::Overlay),
            Score::STILL,
            "the Effect does not apply to the Overlay"
        );
        // Tuned: the same for every surface it applies to.
        let mut tuned = MOTION_DEFAULTS.to_vec();
        tuned.retain(|(name, _)| {
            !name.ends_with("-motion-bounce")
                && !name.ends_with("-enter-duration")
                && !name.ends_with("-overlay")
        });
        tuned.extend([
            ("--gloof-effect-surface-motion-bounce", "1"),
            ("--gloof-effect-surface-motion-bounce-overshoot", "3.5"),
            ("--gloof-effect-surface-motion-enter-duration", "240"),
            ("--gloof-effect-surface-motion-overlay", "1"),
        ]);
        let theme = Theme::from_style(&style_with_effect(&tuned));
        for kind in [Kind::Flyout, Kind::Panel, Kind::Overlay] {
            let motion = theme.motion(kind);
            assert!(motion.enter.bounce.on, "{kind:?}");
            assert!((motion.enter.overshoot() - 0.035).abs() < 1e-6, "{kind:?}");
            assert_eq!(motion.enter_ms, 240., "{kind:?}");
            assert_eq!(motion.exit, None, "{kind:?}: the mirror");
        }
        // Effect off: none of its tokens is declared, and nothing moves.
        let off = Theme::from_style(&style_with_effect(&[]));
        for kind in [Kind::Flyout, Kind::Panel, Kind::Overlay] {
            assert_eq!(off.motion(kind), Score::STILL, "{kind:?}");
            assert!(!off.motion(kind).enters());
            assert_eq!(off.motion(kind).exit_duration_ms(), 0.);
        }
        // The style the Theme gives before the first one: the Effect is taken to be on.
        assert_eq!(Theme::default().motion(Kind::Flyout), Score::DEFAULT);
        // The Theme alone, which no longer holds any motion, leaves them still.
        assert_eq!(
            Theme::from_style(&style(&[])).motion(Kind::Panel),
            Score::STILL
        );
    }

    /// Where the Effect Liquid is given a kind of popup its material is liquid, and Surface
    /// motion still opens and closes it; the other kinds have no liquid.
    #[test]
    fn the_liquid_is_read_beside_surface_motion() {
        let mut effects = MOTION_DEFAULTS.to_vec();
        effects.retain(|(name, _)| !name.ends_with("-flyout"));
        effects.extend([
            ("--gloof-effect-surface-motion-flyout", "0"),
            ("--gloof-effect-liquid-character", "mercury"),
            ("--gloof-effect-liquid-amount", "2"),
            ("--gloof-effect-liquid-stiffness", "2400"),
            ("--gloof-effect-liquid-wave-speed", "800"),
            ("--gloof-effect-liquid-damping", "6"),
            ("--gloof-effect-liquid-viscosity", "100"),
            ("--gloof-effect-liquid-highlights", "0.7"),
            ("--gloof-effect-liquid-flyout", "1"),
            ("--gloof-effect-liquid-panel", "0"),
            ("--gloof-effect-liquid-overlay", "0"),
            // What the Effect writes for a Dock, which a popup does not read.
            ("--liquid-enabled", "1"),
            ("--liquid-wave-speed", "800"),
        ]);
        let resolved = style_with_effect(&effects);
        assert!(resolved.issues.is_empty(), "{:#?}", resolved.issues);
        let theme = Theme::from_style(&resolved);
        // The wake keys are not written: the popup reads their defaults, not the character's
        // (the Preset writes those).
        let expected = PopupLiquid {
            highlights: 0.7,
            wake_strength: 1.,
            wake_width: 1.,
            ..PopupLiquid::preset(loof_style::DockLiquid::Mercury, 2.)
        };
        assert_eq!(theme.liquid(Kind::Flyout), Some(expected));
        // The liquid does not take the motion: the Flyout is not Popup motion's here, so it is
        // still; the Panel is Popup motion's; the Overlay nobody's.
        assert_eq!(theme.motion(Kind::Flyout), Score::STILL);
        assert_eq!(theme.liquid(Kind::Panel), None);
        assert_eq!(theme.motion(Kind::Panel), Score::DEFAULT);
        assert_eq!(theme.liquid(Kind::Overlay), None);
        assert_eq!(theme.motion(Kind::Overlay), Score::STILL);
        // Without the Effect, and before the first style: no liquid.
        let without = Theme::from_style(&style_with_effect(MOTION_DEFAULTS));
        for kind in [Kind::Flyout, Kind::Panel, Kind::Overlay] {
            assert_eq!(without.liquid(kind), None);
            assert_eq!(Theme::default().liquid(kind), None);
        }
    }

    /// A popup border has no opacity of its own, its colour carries the alpha. The
    /// Overlay used to read its border through `Reader::faded` with no opacity and a transparent
    /// fallback, which multiplied the colour by 0: its border was invisible whatever the Theme set.
    #[test]
    fn the_overlay_border_is_its_colour_as_written() {
        let theme = Theme::from_style(&style(&[
            ("--overlay-border-color", "rgba(255, 255, 255, .6)"),
            ("--overlay-border-top-width", "2px"),
            ("--overlay-border-right-width", "2px"),
            ("--overlay-border-bottom-width", "2px"),
            ("--overlay-border-left-width", "2px"),
        ]));
        assert_eq!(theme.overlay.border_width, [2.; 4]);
        assert!(
            (theme.overlay.border.a - 0.6).abs() < 1e-6,
            "{:?}",
            theme.overlay.border
        );
        assert_eq!(theme.overlay.border.r, 1.);
        // Nothing set: the registry default, a transparent border of no width.
        let default = Theme::from_style(&style(&[]));
        assert_eq!(default.overlay.border_width, [0.; 4]);
        assert_eq!(default.overlay.border.a, 0.);
        // The Flyout and the Panel read theirs the same way: the colour of the Theme, with the
        // alpha the registry gives it (the shared border opacity), not an opacity token.
        let themed = Theme::from_style(&style(&[
            ("--flyout-border-color", "#336699"),
            (
                "--panel-border-color",
                "color-mix(in srgb, #336699 25%, transparent)",
            ),
        ]));
        assert_eq!(themed.flyout.border.a, 1.);
        assert!((themed.panel.border.a - 0.25).abs() < 1e-6);
    }

    /// The transparency of the tint is its own alpha, and the item fill keeps its own.
    #[test]
    fn the_tint_alpha_is_its_own_and_the_item_fill_is_untouched() {
        let theme = Theme::from_style(&style(&[
            ("--flyout-background-color", "#10203080"),
            ("--flyout-item-background-color", "#ffffff80"),
        ]));
        assert!((theme.flyout.background.a - 128. / 255.).abs() < 1e-3);
        assert!((theme.flyout.item.a - 128. / 255.).abs() < 1e-3);
    }

    #[test]
    fn the_keyboard_focus_is_primary_400_of_the_theme() {
        // The focus lights one step above rest (400), not the 500 of rest.
        let default = Theme::default();
        assert_eq!(default.primary_hover, rgba(0xbe61ceff));
        assert_ne!(default.primary_hover, default.primary);
        let themed = Theme::from_style(&style(&[("--primary-400", "#112233")]));
        assert_eq!(themed.primary_hover, rgba(0x112233ff));
        assert_eq!(themed.primary, default.primary);
    }

    #[test]
    fn the_attention_glow_is_primary_200_of_the_theme() {
        let default = Theme::default();
        assert_eq!(default.primary_attention, rgba(0xdab9dfff));
        let themed = Theme::from_style(&style(&[("--primary-200", "#112233")]));
        assert_eq!(themed.primary_attention, rgba(0x112233ff));
        assert_eq!(themed.primary, default.primary);
    }

    #[test]
    fn popup_surface_names_follow_the_former_settings_host() {
        assert_eq!(Kind::parse(Some("overlay"), Kind::Flyout), Kind::Overlay);
        assert_eq!(Kind::parse(Some("fullscreen"), Kind::Flyout), Kind::Overlay);
        assert_eq!(
            Kind::parse(Some("system-menu-panel"), Kind::Flyout),
            Kind::Panel
        );
        assert_eq!(Kind::parse(None, Kind::Panel), Kind::Panel);
        assert_eq!(Kind::parse(Some("bogus"), Kind::Flyout), Kind::Flyout);
    }

    /// WCAG relative luminance of an opaque colour.
    fn luminance(color: Rgba) -> f32 {
        let linear = |channel: f32| {
            if channel <= 0.039_28 {
                channel / 12.92
            } else {
                ((channel + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
    }

    /// WCAG contrast ratio of `mark` laid on the opaque `ground`.
    fn contrast(mark: Rgba, ground: Rgba) -> f32 {
        let seen = crate::dock_theme::over(mark, ground);
        let (a, b) = (luminance(seen), luminance(ground));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// The ring of the Timer reads against the Flyout, whatever the Theme: its track and its
    /// progress keep 3:1 against the Flyout laid on the grounds of the captures, under the shipped
    /// Themes with their real resolved values. A ground where the Flyout's own text falls under 4.5:1
    /// is not one the Theme claims (Daylight's glass is a light milky tint and its text white: on the
    /// light ground nothing of it reads) and is left out; each Theme keeps at least one ground.
    #[test]
    fn the_timer_ring_keeps_three_to_one_against_the_flyout_under_every_shipped_theme() {
        let mut failures = Vec::new();
        for (id, values) in crate::theme_captures::themes() {
            let style = crate::theme_captures::style(popup::tokens(), &values);
            let theme = Theme::from_style(&style);
            let mut grounds_checked = 0;
            for (ground, rgb) in crate::theme_captures::GROUNDS {
                let ground_color = rgba((rgb << 8) | 0xff);
                let surface = crate::dock_theme::over(theme.flyout.background, ground_color);
                if contrast(theme.text, surface) < 4.5 {
                    continue;
                }
                grounds_checked += 1;
                for (name, mark) in [
                    ("track", theme.timer.ring_track),
                    ("progress", theme.timer.ring_progress),
                ] {
                    let ratio = contrast(mark, surface);
                    if ratio < 3. {
                        failures.push(format!("{id} on {ground}: ring {name} {ratio:.2}:1"));
                    }
                }
            }
            assert!(grounds_checked > 0, "{id}: no ground where its text reads");
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }
}
