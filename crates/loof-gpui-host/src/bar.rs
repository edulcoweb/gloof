//! Bar drawn by GPUI: three zones (left, center, right) of built-in modules declared by the core
//! config (`{ type, options }`), values received through topics, clicks sent back as commands.
//! Appearance: Gloof defaults from the CSS schema; the style registry will make it
//! configurable.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use gpui::{
    Context, FontWeight, MouseButton, SharedString, Timer, Window, div, img, prelude::*, px, rgb,
};
use loof_ipc::systray::SystrayEvent;
use serde_json::{Value, json};

use crate::bar_theme::ChipKind;
use crate::dock::Command;
use crate::module_presence::{self, Presence};
use loof_ipc::dock::IconContrast;

// The built-in Bar Modules, one file each: a child of this module, so that each one
// writes its own `impl Bar` with the Bar's private fields.
#[path = "bar_modules/mod.rs"]
pub(crate) mod extra;

pub(crate) const TRAY_ICON: f32 = 16.;
/// `.active-window-icon` and `max-width` of `.active-window` (px bound of `min(48vw, 720px)`).
const ACTIVE_WINDOW_ICON: f32 = 16.;
const ACTIVE_WINDOW_MAX_WIDTH: f32 = 720.;
/// `.resource-icon` / `.volume-icon`, radial gauge, bell and systray chevron.
const RESOURCE_ICON: f32 = 15.;
const GAUGE: f32 = 20.;
/// Width of the history curve drawn as a chip value; its height is the gauge's.
const GRAPH_WIDTH: f32 = 44.;
const NOTIFICATION_BELL: f32 = 14.;
/// Wheel notch of the volume module (`threshold`) and at most this many steps per event.
const WHEEL_STEP: f32 = 120.;
const WHEEL_MAX_STEPS: i32 = 5;

/// Volume steps from an accumulated wheel delta, and the remainder carried over: positive is up.
pub fn wheel_steps(total: f32) -> (i32, f32) {
    let steps = ((total / WHEEL_STEP).trunc() as i32).clamp(-WHEEL_MAX_STEPS, WHEEL_MAX_STEPS);
    (steps, total - steps as f32 * WHEEL_STEP)
}
/// Cell of an icon of the systray flyout.
pub(crate) const TRAY_CELL: f32 = 30.;

/// A zone module, as the Bar draws it.
#[derive(Clone, Debug, PartialEq)]
pub enum Module {
    Brand {
        text: String,
        /// What a left and a right click on Gloofy open (`left_click`, `right_click`).
        left: GloofyClick,
        right: GloofyClick,
        /// Gloofy motion: `motion`, `frequency`, `force_animations`.
        gloofy: crate::gloofy::Options,
    },
    DateTime {
        blocks: Vec<String>,
        /// What a click does, and the calendar it opens.
        calendar: crate::calendar::Options,
        /// The timer of its Flyout, and what its chip shows of it.
        timer: crate::calendar::TimerOptions,
    },
    Label(String),
    Spacer(f32),
    Separator,
    Resource {
        label: &'static str,
        topic: &'static str,
        gauge: Gauge,
    },
    Battery,
    Volume(Gauge),
    /// Bell and notification panel, in the `popup_surface` surface (Panel by default), aligned by
    /// `alignment` (end by default).
    Notifications {
        surface: crate::popup_theme::Kind,
        align: crate::popup::Align,
    },
    /// Notification area (`chevron_position`, `overflow_mode`, `collapsed`).
    Systray(crate::systray::Options),
    /// Start button: the Windows Start menu, or the Launcher (`click`).
    Start {
        click: StartClick,
    },
    /// System actions (lock, sleep, sign out, restart, shut down) in the popup surface of the
    /// config; destructive actions ask for confirmation.
    SystemMenu(crate::system_menu::Options),
    /// Foreground window: icon, shortened title and chosen controls, hidden without a window.
    ActiveWindow {
        show_icon: bool,
        /// `minimize`, `maximize` and `close`, in config order, without duplicates.
        controls: Vec<&'static str>,
        max_length: usize,
        ellipsis: String,
        /// Only a window of the Bar's screen.
        monitor_exclusive: bool,
    },
    /// Open applications of the Bar, grouped in recent-use order.
    Applications(crate::bar_applications::Options),
    /// A Bar Module (`bar_modules/`), with its options as the config gives them.
    Extra(extra::Kind, Value),
    /// Module not yet ported: nothing is drawn.
    Unsupported(String),
}

/// What a click on Gloofy, the `brand` Module, opens (its `left_click` and `right_click` options).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GloofyClick {
    /// Nothing: Gloofy only winks, and a right click goes on to the surface behind it, which opens
    /// nothing either unless the key of `customize_modifier` is held.
    None,
    /// The gloof Settings application.
    Settings,
    /// Carve, the compact editor.
    Carve,
    /// The Start menu of Windows.
    StartMenu,
    /// The keyboard Launcher.
    Launcher,
}

impl GloofyClick {
    /// The value as the registry spells it; an absent or unknown value is `fallback`.
    fn parse(value: Option<&str>, fallback: Self) -> Self {
        match value {
            Some("none") => Self::None,
            Some("settings") => Self::Settings,
            Some("carve") => Self::Carve,
            Some("start_menu") => Self::StartMenu,
            Some("launcher") => Self::Launcher,
            _ => fallback,
        }
    }

    /// The left click: `left_click`, Settings by default. The former `open_settings` is the
    /// core's to read: it hands over the `left_click` it stood for.
    pub fn parse_left(options: &Value) -> Self {
        Self::parse(
            options.get("left_click").and_then(Value::as_str),
            Self::Settings,
        )
    }

    /// The right click: `right_click`, nothing by default.
    pub fn parse_right(options: &Value) -> Self {
        Self::parse(
            options.get("right_click").and_then(Value::as_str),
            Self::None,
        )
    }

    /// The method and params the click sends to the core, `None` for nothing.
    pub fn request(self) -> Option<(&'static str, Value)> {
        match self {
            Self::None => None,
            Self::Settings => Some((loof_ipc::system::method::OPEN_SETTINGS, json!({}))),
            // Settings opens as Carve next to the pointer, where the click was.
            Self::Carve => Some((
                loof_ipc::system::method::OPEN_SETTINGS,
                json!({ "presentation": "carve" }),
            )),
            Self::StartMenu => Some(("system.start_menu", json!({}))),
            Self::Launcher => Some((loof_ipc::launcher::method::TOGGLE, json!({}))),
        }
    }

    /// Whether the click acts on the press: the Launcher does, like the menus of the Bar (see
    /// [`StartClick::sends`]); the others on the release of a click.
    pub fn on_press(self) -> bool {
        self == Self::Launcher
    }

    /// Sends the click's request through `send`, unless there is none or the Launcher is open
    /// (the press that reaches Gloofy already closed it).
    pub fn run(self, send: impl FnOnce(&'static str, Value)) {
        if self == Self::Launcher && crate::launcher::is_open() {
            return;
        }
        if let Some((method, params)) = self.request() {
            send(method, params);
        }
    }
}

/// What a click on the `start` Module does (its `click` option).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StartClick {
    /// The Start menu of Windows.
    #[default]
    StartMenu,
    /// The keyboard Launcher.
    Launcher,
}

impl StartClick {
    /// The option as the registry spells it; an absent or unknown value is the Start menu.
    pub fn parse(value: Option<&str>) -> Self {
        match value {
            Some("launcher") => Self::Launcher,
            _ => Self::StartMenu,
        }
    }

    /// The method the click sends to the core.
    pub fn method(self) -> &'static str {
        match self {
            Self::StartMenu => "system.start_menu",
            Self::Launcher => loof_ipc::launcher::method::TOGGLE,
        }
    }

    /// Whether a click is for the Launcher *now*: not while the Launcher is open. The press that
    /// reaches this button already closed it, as every click outside a popup does; asking the core
    /// to toggle would open it again at once.
    pub fn sends(self) -> bool {
        self != Self::Launcher || !crate::launcher::is_open()
    }
}

/// Head and value of a resource or volume module (`leading`, `value_display`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gauge {
    /// Icon rather than label as the head.
    pub icon: bool,
    pub display: ValueDisplay,
    /// `manager = "resource_monitor"` of the CPU and RAM modules.
    pub resource_monitor: bool,
    /// Alignment of the Module's Flyout on its chip (`alignment`, end by default).
    pub align: crate::popup::Align,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueDisplay {
    Percentage,
    Vertical,
    Radial,
    /// Transfer rate of the busiest direction (`net` only); a percentage elsewhere.
    Rate,
    /// The 90 s history curve (`cpu`, `ram` and `net` only).
    Graph,
}

impl Gauge {
    /// `fallback` carries the product defaults of the type (registry): icon head or not, and
    /// representation of the value when the option is missing or unknown. `graph`: the type has a
    /// history; otherwise `graph` falls back to the default.
    fn parse(options: &Value, fallback: (bool, ValueDisplay), graph: bool) -> Self {
        let text = |key: &str| options.get(key).and_then(Value::as_str);
        Self {
            icon: match text("leading") {
                Some("icon") => true,
                Some("label") => false,
                _ => fallback.0,
            },
            display: match text("value_display") {
                Some("vertical_gauge") => ValueDisplay::Vertical,
                Some("radial_gauge") => ValueDisplay::Radial,
                Some("percentage") => ValueDisplay::Percentage,
                Some("rate") => ValueDisplay::Rate,
                Some("graph") if graph => ValueDisplay::Graph,
                _ => fallback.1,
            },
            resource_monitor: text("manager") == Some("resource_monitor"),
            align: crate::popup::Align::from_options(options, crate::popup::Align::End),
        }
    }
}

/// Product defaults of CPU, RAM and Disk: icon head, circular gauge.
const METER_DEFAULTS: (bool, ValueDisplay) = (true, ValueDisplay::Radial);

/// Controls accepted by the `active_window` module, and their command.
const ACTIVE_WINDOW_CONTROLS: [(&str, &str); 3] = [
    ("minimize", loof_ipc::dock::method::MINIMIZE),
    ("maximize", loof_ipc::dock::method::MAXIMIZE),
    ("close", loof_ipc::dock::method::CLOSE),
];

/// Foreground window of the last `windows` snapshot, like the module's worker: off the Bar's
/// screen, it only counts with `monitor_exclusive = false`.
pub fn active_window(
    payload: Option<&Value>,
    monitor_exclusive: bool,
) -> Option<loof_ipc::dock::DockWindow> {
    match loof_ipc::dock::WindowsEvent::from_payload(payload?) {
        Ok(loof_ipc::dock::WindowsEvent::Snapshot { windows, .. }) => {
            windows.into_iter().find(|window| {
                window.focused && (!monitor_exclusive || window.on_monitor != Some(false))
            })
        }
        _ => None,
    }
}

/// Title cut to `max_length` characters, followed by `ellipsis` if it was cut.
pub fn shorten(title: &str, max_length: usize, ellipsis: &str) -> String {
    if title.chars().count() <= max_length {
        return title.to_owned();
    }
    title
        .chars()
        .take(max_length)
        .chain(ellipsis.chars())
        .collect()
}

/// How a module answers the hand: the one rule that ties the click to the hover.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reaction {
    /// Nothing happens on a click: no hover either.
    Inert,
    /// The module is a single control: a click does something and the hover lights up its whole
    /// shape (the inside of its chip, or the common module shape outside a chip).
    Control,
    /// Several controls, each with its own click, shape and hover (icons of the tray, of the
    /// applications, window controls).
    Parts,
}

impl Reaction {
    /// Whether a click does anything, on the module or on one of its parts.
    pub fn clickable(self) -> bool {
        self != Self::Inert
    }

    /// Whether the hover lights something up: the module itself, or its parts. Always what answers
    /// a click, never anything else.
    pub fn hovers(self) -> bool {
        self.clickable()
    }
}

impl Module {
    /// How this module answers a click, and so the hover. The render reads it to give the
    /// hover of the Theme (`Control::apply`) to every module that answers, and to none that does
    /// not.
    pub fn reaction(&self) -> Reaction {
        match self {
            Self::Brand { left, right, .. } => {
                if (*left, *right) != (GloofyClick::None, GloofyClick::None) {
                    Reaction::Control
                } else {
                    Reaction::Inert
                }
            }
            Self::DateTime { calendar, .. } => {
                if calendar.click == crate::calendar::Click::Nothing {
                    Reaction::Inert
                } else {
                    Reaction::Control
                }
            }
            Self::Resource { .. }
            | Self::Battery
            | Self::Volume(_)
            | Self::Notifications { .. }
            | Self::Start { .. }
            | Self::SystemMenu(_) => Reaction::Control,
            Self::Systray(_) | Self::Applications(_) => Reaction::Parts,
            // The title says what is in front and nothing more; only its controls answer.
            Self::ActiveWindow { controls, .. } => {
                if controls.is_empty() {
                    Reaction::Inert
                } else {
                    Reaction::Parts
                }
            }
            Self::Extra(kind, options) => kind.reaction(options),
            Self::Label(_) | Self::Spacer(_) | Self::Separator | Self::Unsupported(_) => {
                Reaction::Inert
            }
        }
    }

    /// A single control: in a chip it takes the whole inside and lights it up. The others
    /// keep the chip's padding: nothing to light up, or several controls with their own shapes.
    /// What the Flyout of this Module reads of its declaration: all of it for a Bar Module, the
    /// alignment for a resource or volume chip, which keeps no other option.
    pub(crate) fn flyout_options(&self) -> Value {
        match self {
            Self::Extra(_, options) => options.clone(),
            Self::Resource { gauge, .. } | Self::Volume(gauge) => {
                json!({ "alignment": gauge.align.name() })
            }
            _ => Value::Null,
        }
    }

    /// The popup of this module a sample of the `Popups` page can show, and its rank in the
    /// order of preference (the lowest first): the calendar of the clock, then the Flyouts of the
    /// volume, the network, the CPU, the RAM and the disk, then the notifications in the surface
    /// they open in, then the system menu in its own. `direct`: the click opens a Windows tool instead (`click = "tool"`). A module in
    /// standby, or whose click opens nothing, has none.
    pub(crate) fn sample(&self, direct: bool) -> Option<(loof_ipc::pick::SampleKind, usize)> {
        use loof_ipc::pick::SampleKind;
        let flyout = |topic: &str, rank: usize| {
            (!direct
                && crate::module_flyout::module_of(topic)
                    .is_some_and(crate::module_flyout::has_flyout))
            .then_some((SampleKind::Flyout, rank))
        };
        match self {
            Self::DateTime { calendar, .. } => (calendar.click == crate::calendar::Click::Flyout)
                .then_some((SampleKind::Flyout, 0)),
            Self::Volume(_) => flyout("vol", 1),
            Self::Resource { topic, .. } => {
                let rank = ["net", "cpu", "ram", "disk"]
                    .iter()
                    .position(|known| known == topic)?;
                flyout(topic, 2 + rank)
            }
            Self::Notifications { surface, .. } => match surface {
                crate::popup_theme::Kind::Flyout => Some((SampleKind::Flyout, 6)),
                crate::popup_theme::Kind::Panel => Some((SampleKind::Panel, 0)),
                crate::popup_theme::Kind::Overlay => Some((SampleKind::Overlay, 0)),
            },
            // The system menu, in the surface it is set to open in (the Overlay page showed
            // the placeholder beside one).
            Self::SystemMenu(options) => Some(match options.surface {
                crate::popup_theme::Kind::Flyout => (SampleKind::Flyout, 7),
                crate::popup_theme::Kind::Panel => (SampleKind::Panel, 1),
                crate::popup_theme::Kind::Overlay => (SampleKind::Overlay, 1),
            }),
            _ => None,
        }
    }

    fn fills_chip(&self) -> bool {
        self.reaction() == Reaction::Control
    }

    /// The chip a module is wrapped in: the one of its type (`modules.<type>.chip.*`), none for the
    /// structural Spacer and Separator and for a module that draws nothing.
    pub fn chip_kind(&self) -> Option<ChipKind> {
        Some(match self {
            Self::Brand { .. } => ChipKind::Brand,
            Self::DateTime { .. } => ChipKind::DateTime,
            Self::Label(_) => ChipKind::Label,
            Self::Spacer(_) | Self::Separator | Self::Unsupported(_) => return None,
            Self::Resource { topic, .. } => ChipKind::of_resource(topic),
            Self::Battery => ChipKind::Bat,
            Self::Volume(_) => ChipKind::Vol,
            Self::Notifications { .. } => ChipKind::Notifications,
            Self::Systray(_) => ChipKind::Tray,
            Self::Start { .. } => ChipKind::Start,
            Self::SystemMenu(_) => ChipKind::SystemMenu,
            Self::ActiveWindow { .. } => ChipKind::ActiveWindow,
            Self::Applications(_) => ChipKind::Applications,
            Self::Extra(kind, _) => kind.chip_kind(),
        })
    }

    /// Whether the Module has an entrance of its own: a Spacer shows nothing, a Module in
    /// standby or unknown draws nothing.
    pub(crate) fn enters(&self) -> bool {
        !matches!(self, Self::Spacer(_) | Self::Unsupported(_))
    }

    /// How the Module comes in: a pictogram scales up, anything that shows text fades in and
    /// rises, so that no text ever scales. A Module that mixes both counts as text.
    pub(crate) fn entrance_kind(&self) -> loof_style::entrance::ItemKind {
        use loof_style::entrance::ItemKind::{Icon, Text};
        let gauge = |gauge: &Gauge| {
            if gauge.icon && matches!(gauge.display, ValueDisplay::Vertical | ValueDisplay::Radial)
            {
                Icon
            } else {
                Text
            }
        };
        match self {
            Self::Brand { text, .. } if text.is_empty() => Icon,
            Self::Resource { gauge: value, .. } | Self::Volume(value) => gauge(value),
            Self::Separator
            | Self::Spacer(_)
            | Self::Notifications { .. }
            | Self::Systray(_)
            | Self::Start { .. }
            | Self::SystemMenu(_)
            | Self::Applications(_)
            | Self::Unsupported(_) => Icon,
            Self::Extra(kind, _) => match kind {
                extra::Kind::WindowsUpdate
                | extra::Kind::Privacy
                | extra::Kind::Mic
                | extra::Kind::Bluetooth => Icon,
                extra::Kind::Media
                | extra::Kind::Language
                | extra::Kind::Gpu
                | extra::Kind::Brightness
                | extra::Kind::Weather => Text,
            },
            Self::Brand { .. }
            | Self::DateTime { .. }
            | Self::Label(_)
            | Self::Battery
            | Self::ActiveWindow { .. } => Text,
        }
    }

    pub fn parse(declaration: &Value) -> Self {
        let kind = declaration
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let options = declaration.get("options").cloned().unwrap_or(Value::Null);
        // In standby (`enabled = false`): it keeps its rank in the declaration and draws and
        // subscribes to nothing, like a Module the host does not know.
        if options.get("enabled").and_then(Value::as_bool) == Some(false) {
            return Self::Unsupported("standby".to_owned());
        }
        let text = |key: &str| {
            options
                .get(key)
                .and_then(Value::as_str)
                .map(|text| text.trim().to_owned())
                .unwrap_or_default()
        };
        match kind {
            "brand" => Self::Brand {
                text: text("text"),
                left: GloofyClick::parse_left(&options),
                right: GloofyClick::parse_right(&options),
                gloofy: crate::gloofy::Options::parse(&options),
            },
            "datetime" => Self::DateTime {
                blocks: crate::datetime::normalize(options.get("blocks")),
                calendar: crate::calendar::Options::parse(&options),
                timer: crate::calendar::TimerOptions::parse(&options),
            },
            "label" => Self::Label(text("text")),
            "spacer" => Self::Spacer(
                options
                    .get("width")
                    .and_then(Value::as_f64)
                    .filter(|width| width.is_finite() && *width >= 0.)
                    .unwrap_or(24.) as f32,
            ),
            "separator" => Self::Separator,
            "cpu" => Self::Resource {
                label: "CPU",
                topic: "cpu",
                gauge: Gauge::parse(&options, METER_DEFAULTS, true),
            },
            "ram" => Self::Resource {
                label: "RAM",
                topic: "ram",
                gauge: Gauge::parse(&options, METER_DEFAULTS, true),
            },
            "disk" => Self::Resource {
                label: "DISK",
                topic: "disk",
                gauge: Gauge::parse(&options, METER_DEFAULTS, false),
            },
            "net" => Self::Resource {
                label: "NET",
                topic: "net",
                // Live glyph and transfer rate by default.
                gauge: Gauge::parse(&options, (true, ValueDisplay::Rate), true),
            },
            "bat" => Self::Battery,
            "vol" => Self::Volume(Gauge::parse(
                &options,
                (true, ValueDisplay::Vertical),
                false,
            )),
            "notifications" => Self::Notifications {
                surface: crate::popup_theme::Kind::parse(
                    options
                        .get("popup_surface")
                        .or(options.get("mode"))
                        .and_then(Value::as_str),
                    crate::popup_theme::Kind::Panel,
                ),
                align: match options.get("alignment").and_then(Value::as_str) {
                    Some("start") => crate::popup::Align::Start,
                    Some("center") => crate::popup::Align::Center,
                    _ => crate::popup::Align::End,
                },
            },
            "systray" => Self::Systray(crate::systray::Options::parse(&options)),
            "start" => Self::Start {
                click: StartClick::parse(options.get("click").and_then(Value::as_str)),
            },
            "system_menu" => Self::SystemMenu(crate::system_menu::Options::parse(&options)),
            "applications" => Self::Applications(crate::bar_applications::Options::parse(&options)),
            "active_window" => {
                let mut controls = Vec::new();
                for control in options
                    .get("controls")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                {
                    if let Some(&(known, _)) = ACTIVE_WINDOW_CONTROLS
                        .iter()
                        .find(|(known, _)| *known == control)
                        && !controls.contains(&known)
                    {
                        controls.push(known);
                    }
                }
                Self::ActiveWindow {
                    show_icon: options.get("show_icon").and_then(Value::as_bool) != Some(false),
                    controls,
                    max_length: options
                        .get("max_length")
                        .and_then(Value::as_u64)
                        .map_or(80, |length| length.clamp(8, 256) as usize),
                    ellipsis: options
                        .get("ellipsis")
                        .and_then(Value::as_str)
                        .map_or_else(|| "…".to_owned(), |text| text.chars().take(8).collect()),
                    monitor_exclusive: options.get("monitor_exclusive").and_then(Value::as_bool)
                        != Some(false),
                }
            }
            other => match extra::Kind::parse(other) {
                Some(kind) => Self::Extra(kind, options),
                None => Self::Unsupported(other.to_owned()),
            },
        }
    }
}

/// 12 px glyph of a window control, drawn like the `activeWindowControlGlyph` SVGs: low bar, square
/// (or two offset squares to restore), cross.
fn window_control_glyph(control: &str, maximized: bool, color: gpui::Rgba) -> gpui::AnyElement {
    let frame = div().relative().size(px(12.));
    let square = |x: f32, y: f32, side: f32| {
        div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .size(px(side))
            .border_1()
            .border_color(color)
    };
    match control {
        "minimize" => frame
            .child(
                div()
                    .absolute()
                    .left(px(2.))
                    .top(px(9.))
                    .w(px(8.))
                    .h(px(1.))
                    .bg(color),
            )
            .into_any_element(),
        "maximize" if maximized => frame
            .child(square(4., 2., 6.))
            .child(square(2., 4., 6.))
            .into_any_element(),
        "maximize" => frame.child(square(2., 2., 8.)).into_any_element(),
        _ => frame
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(11.))
            .child("✕")
            .into_any_element(),
    }
}

/// `filter: grayscale(1)` of a disconnected Gloofy: each color brought down to its luminance.
pub(crate) fn grayscale(palette: crate::glyphs::Palette) -> crate::glyphs::Palette {
    let gray = |color: loof_style::Rgba| {
        let luma = 0.2126 * color.r + 0.7152 * color.g + 0.0722 * color.b;
        loof_style::Rgba::new(luma, luma, luma, color.a)
    };
    crate::glyphs::Palette {
        primary: gray(palette.primary),
        strong: gray(palette.strong),
        raised: gray(palette.raised),
        border: gray(palette.border),
    }
}

/// Gloofy options of the Brand module designated by `bar-{zone}-{index}`.
fn gloofy_module(zones: &[Vec<Module>; 3], id: &str) -> Option<crate::gloofy::Options> {
    let mut parts = id.strip_prefix("bar-")?.split('-');
    let zone: usize = parts.next()?.parse().ok()?;
    let index: usize = parts.next()?.parse().ok()?;
    match zones.get(zone)?.get(index)? {
        Module::Brand { gloofy, .. } => Some(*gloofy),
        _ => None,
    }
}

/// The module of `zones` whose popup a sample of `kind` shows, as `bar-{zone}-{index}`: the
/// best rank of [`Module::sample`], the first in the order of the zones among equals. `direct` holds
/// the ids whose click opens a Windows tool.
fn sample_spot_in(
    zones: &[Vec<Module>; 3],
    direct: &std::collections::HashSet<String>,
    kind: loof_ipc::pick::SampleKind,
) -> Option<String> {
    zones
        .iter()
        .enumerate()
        .flat_map(|(zone, modules)| {
            modules
                .iter()
                .enumerate()
                .filter_map(move |(index, module)| {
                    let id = format!("bar-{zone}-{index}");
                    let (offered, rank) = module.sample(direct.contains(&id))?;
                    (offered == kind).then_some((rank, id))
                })
        })
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, id)| id)
}

/// `start`, `center` and `end` zones of the surface config.
pub fn zones(surface: &Value) -> [Vec<Module>; 3] {
    ["start", "center", "end"].map(|zone| {
        surface
            .get(zone)
            .and_then(Value::as_array)
            .map(|modules| modules.iter().map(Module::parse).collect())
            .unwrap_or_default()
    })
}

pub(crate) fn percent(value: Option<&Value>) -> Option<i64> {
    value
        .and_then(|value| value.get("pct"))
        .and_then(Value::as_f64)
        .map(|pct| pct.round().clamp(0., 100.) as i64)
}

/// Text of a resource module; `None` hides the module.
pub fn resource_text(topic: &str, value: Option<&Value>) -> Option<String> {
    match topic {
        "net"
            if value
                .and_then(|value| value.get("online"))
                .and_then(Value::as_bool)
                == Some(false) =>
        {
            Some("offline".into())
        }
        "bat" => {
            let value = value?;
            (value.get("present").and_then(Value::as_bool) == Some(true)).then(|| {
                let pct = percent(Some(value)).map_or("—".into(), |pct| format!("{pct}%"));
                let ac = value.get("ac").and_then(Value::as_bool) == Some(true);
                if ac { format!("{pct} ⚡") } else { pct }
            })
        }
        "vol" => Some(
            if value
                .and_then(|value| value.get("muted"))
                .and_then(Value::as_bool)
                == Some(true)
            {
                "muted".into()
            } else {
                percent(value).map_or("—%".into(), |pct| format!("{pct}%"))
            },
        ),
        _ => Some(percent(value).map_or("—%".into(), |pct| format!("{pct}%"))),
    }
}

/// Dismissals sent to the core and not yet confirmed by a new state: the chip and the panel hide
/// them right away, since the core rereads the whole list before republishing.
pub type Dismissed = std::rc::Rc<std::cell::RefCell<std::collections::HashSet<u32>>>;

/// Forgets the confirmed dismissals: a notification absent from the new state is indeed gone.
pub fn confirm_dismissed(dismissed: &mut std::collections::HashSet<u32>, present: &[u32]) {
    dismissed.retain(|id| present.contains(id));
}

/// A hovered application, as its previews show it.
struct Hovered {
    key: String,
    title: String,
    image: Option<Arc<gpui::Image>>,
    ids: Vec<loof_ipc::dock::WindowId>,
    layout: crate::preview::Layout,
    thumbnails: bool,
}

/// Where a Bar icon is drawn, which decides what it is filtered for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum IconUse {
    /// Notifications and the like: no treatment.
    Plain,
    /// An application on the band or its chip.
    Band,
    /// An application in a Flyout of the Bar, on the ground of the popup.
    Flyout,
    /// The icon of Active window, under its own treatment.
    Window,
}

thread_local! {
    /// Auto-hide Bars, advanced at each turn of the cursor tracking with the Docks.
    static AUTO_HIDE: RefCell<Vec<gpui::WeakEntity<Bar>>> = const { RefCell::new(Vec::new()) };
}

/// One auto-hide turn for each registered Bar; a closed Bar is forgotten.
pub fn tick_auto_hide(cx: &mut gpui::App) {
    let bars = AUTO_HIDE.with_borrow(|bars| bars.clone());
    if bars.is_empty() {
        return;
    }
    let mut alive = Vec::with_capacity(bars.len());
    for bar in bars {
        if bar.update(cx, |bar, cx| bar.tick_hide(cx)).is_ok() {
            alive.push(bar);
        }
    }
    AUTO_HIDE.with_borrow_mut(|bars| *bars = alive);
}

/// The Bars registered for auto-hide, for the census of the frame trace.
pub fn auto_hide_count() -> usize {
    AUTO_HIDE.with_borrow(Vec::len)
}

/// The slide of a Bar that hides or comes back: the one of a Dock at the defaults of
/// `dock.motion.auto-hide`, until the Bar has a Theme parameter of its own.
const HIDE_MS: f32 = 150.;
/// The wind leans the icons at 30 frames per second, like those of a Dock.
const WIND_FRAME: Duration = Duration::from_millis(33);
const HIDE_EASING: loof_style::easing::CubicBezier = loof_style::easing::CubicBezier::EASE;
/// What a retracted Bar travels past its own thickness, in logical pixels: its shadow and border
/// leave the screen with it.
const HIDE_PAST: f32 = 8.;

/// How far the band of a Bar `thickness` thick is slid toward its edge at `progress` of its
/// retraction (0 out, 1 retracted), in logical pixels: nothing of it is left on screen at 1.
fn hide_travel(progress: f32, thickness: f32) -> f32 {
    progress * (thickness + HIDE_PAST)
}

pub struct Bar {
    /// Auto-hide: its settings when it is on, where it stands, and the slide of its band.
    auto_hide: Option<crate::dock::AutoHide>,
    hide: crate::dock::HideState,
    slide: crate::tween::Transition,
    /// Registered with the cursor tracking.
    watching: bool,
    /// Thickness of the band as last painted, in physical pixels: the zone the pointer keeps it out
    /// in.
    extent: f32,
    /// The zones that drew something at the last frame (start, center, end): with a background per
    /// zone (`bar.frame.extent = content`), the ones that carry a background and its glass.
    filled: [bool; 3],
    /// The tessellated border of the frames, when their sides do not share a color.
    border_paths: Rc<RefCell<crate::bar_border::Cache>>,
    material_surface: Option<crate::materials::Surface>,
    /// The liquid of the Bar: each capsule moves with the Effect Liquid given to this Bar
    /// (`Theme::liquid`). Behind a
    /// cell: a popup that opens from a Module (`button_anchor`, which only reads the Bar) splashes it.
    liquid: Rc<RefCell<Option<crate::bar_liquid::Liquid>>>,
    /// The Modules (by `uid`) whose coming or going has already disturbed the liquid.
    liquid_marks: std::collections::HashSet<u64>,
    /// Tests: the glass is over the content whatever the environment says.
    #[cfg(test)]
    pub(crate) over_forced: bool,
    /// Tests: the glass stands as islands without a material surface.
    #[cfg(test)]
    islands_forced: bool,
    /// Where the Bar stands in its entrance, handed by its Surface at each frame.
    entrance: crate::entrance::Scene,
    glass: crate::material_surface::GlassProbeSettings,
    /// The glass settings displayed when the running style change arrived: the change blends from
    /// them.
    glass_from: crate::material_surface::GlassProbeSettings,
    /// The material cross-fade of this frame, when its pair fades.
    fading: Option<crate::material_fade::MaterialFade>,
    /// A change of the Bar's thickness that animates: the plate is painted at its thickness,
    /// against the Bar's edge, while the window holds the larger end. Not a Theme field: the
    /// thickness comes from the configuration.
    span: Option<crate::tween::Span>,
    /// The window has been told that the span is over (it gives the held thickness back).
    span_released: bool,
    /// The thickness the plate is painted at this frame, while a span lasts; the window's otherwise.
    painted: Option<f32>,
    surface: loof_ipc::SurfaceId,
    dismissed: Dismissed,
    zones: [Vec<Module>; 3],
    /// What the zones display: the live Modules, in the order of `zones`, and those that
    /// are still leaving, each with its presence.
    shown: [Vec<Slot>; 3],
    /// The `uid` of the next slot.
    next_uid: u64,
    /// A configuration has been received: the first one lands at once.
    composed: bool,
    values: HashMap<String, Value>,
    /// Notification area, shared with the Dock.
    tray: crate::systray::TrayState,
    /// The Bar is at the top of the screen: its popups open below it.
    top: bool,
    icons: PathBuf,
    /// Icons of the cache by URL, physical size, where they are drawn and the contrast chosen for
    /// their application: two applications can share one file.
    loaded: HashMap<(String, u32, IconUse, IconContrast), Option<Arc<gpui::Image>>>,
    /// Treatment of the icons of the Applications module, which follows the Bar's until the module
    /// has its own. The Tray's is held by the tray itself.
    icon_filter: Option<crate::icon_filter::IconFilter>,
    /// What the application icons of the band lie on, for the contrast they are redrawn for.
    icon_ground: Option<crate::icon_filter::Ground>,
    /// Treatment of the icon of Active window and what it lies on.
    window_filter: Option<crate::icon_filter::IconFilter>,
    window_ground: Option<crate::icon_filter::Ground>,
    /// The contrast chosen for the icon of each application, from the last `windows` snapshot.
    icon_contrast: std::collections::BTreeMap<String, IconContrast>,
    /// Applications clicked to launch whose window has not shown yet: their icon is not faded.
    lit: crate::icon_idle::Lit,
    /// A timer is out to fade the lit icons again when their time is up.
    lit_wake: bool,
    commands: Sender<Command>,
    candidate: bool,
    ticking: bool,
    /// A redraw for the measures (CPU, RAM, network…) is waiting for the next second.
    ambient_pending: bool,
    /// What the core last published of the timer of the Date & time Module.
    timer: Option<loof_ipc::datetime::TimerStatus>,
    /// The state of the timer changed since the tasks that draw it were started.
    timer_dirty: bool,
    /// Generation of those tasks: a newer state or declaration starts them again.
    timer_gen: u64,
    /// When the call of an end began.
    call_since: Option<Instant>,
    /// Generation of the clock's wake-up: a new declaration starts it again at its cadence.
    clock: u64,
    /// Appearance resolved by the core (L3 registry); Gloof defaults before the first style.
    ///
    /// The Theme being displayed: every reader uses this one. It follows `style` while a style
    /// change is blending, and is exactly its target once the change is over.
    theme: crate::bar_theme::Theme,
    /// The blend from the displayed Theme to the one the last style resolved.
    style: crate::tween::StyleTransition<crate::bar_theme::Theme>,
    /// `theme` still follows `style`: refreshed at each frame until the change is over.
    styling: bool,
    /// Wheel accumulation of the volume module below one notch.
    wheel: f32,
    /// Last `windows` snapshot and recent-use order of the `applications` module.
    windows: Vec<loof_ipc::dock::DockWindow>,
    recency: crate::bar_applications::Recency,
    /// Pinned applications of the Bar, in pinning order: a single list, shared by all its
    /// `applications` occurrences.
    pins: Vec<crate::bar_applications::Pin>,
    /// Fold of each `applications` occurrence (by module id) and, for the current frame, the icons
    /// shown and wanted.
    fits: HashMap<String, usize>,
    frame_fits: Vec<(String, usize, usize)>,
    /// Painted bounds: band, then left, center and right zones; application icons.
    layout: Rc<RefCell<Layout>>,
    /// Common height of the pills at this frame, `None` without pills.
    pill_height: Option<f32>,
    /// Usable height of the band at this frame (without margins, borders or paddings).
    usable_height: f32,
    /// Generation of the hover on an application (thumbnail delay).
    hover: u64,
    /// Gloofy of each Brand module, by module id.
    gloofy: HashMap<String, crate::gloofy::State>,
    /// The frame each Brand module shows.
    gloofy_frames: crate::glyphs::GloofyFrames,
    /// Windows "Animation effects" setting turned off, reread at each frame.
    reduced_motion: bool,
    /// The wind of this frame and the time on its clock, which the glass reads too: it leans
    /// the icons.
    wind_now: crate::wind_lean::Gust,
    /// The next frame the wind asks for, at [`WIND_FRAME`]; `None` without wind.
    wind_wake: Option<gpui::Task<()>>,
    /// Core link open: when it is cut, the Bar stays displayed and Gloofy drowses, grayed out.
    connected: bool,
    /// A full-screen application covers the Bar's screen: animations and refreshes suspended until
    /// it closes.
    covered: bool,
    frame_trace: crate::frame_trace::FrameTrace,
    /// The fold of the `applications` module asked for another frame in this render.
    refitted: bool,
    /// Update item, as long as the core announces an offer or Theme updates to this Bar.
    update: Option<crate::bar_update::State>,
    /// Generation of the hover on the update item (delay of its tooltip).
    update_tip: u64,
    /// The open tooltip of the update item, its anchor and its text: a new event (the progress of a
    /// download) reopens it up to date at the next render.
    update_tip_shown: Option<(
        crate::popup::Anchor,
        crate::bar_update::Tip,
        (String, String),
    )>,
    update_tip_stale: bool,
    /// Connection state of the `net` module: dot delay, last link, tooltip.
    net: crate::bar_net::State,
    /// The last 90 s of the CPU, RAM and NET values, for their Flyouts and their chips with
    /// `value_display = "graph"`.
    history: crate::module_flyout::History,
    /// Module ids whose click opens the Windows tool rather than their Flyout.
    direct_tools: std::collections::HashSet<String>,
    /// The monitor target of the Bar's surface (`"primary"`, a GDI device or an EDID identity): the
    /// screen the Brightness Module follows.
    screen: String,
}

/// A Module of a zone as displayed. `live`: it is in the declaration; otherwise it is
/// leaving, drawn from its last Module until its presence is gone.
#[derive(Clone, Debug)]
struct Slot {
    /// Stable through the changes of declaration, unlike the place (`bar-{zone}-{index}`).
    uid: u64,
    module: Module,
    presence: Presence,
    live: bool,
}

/// Bounds read at paint time for the application fold and the thumbnail anchor.
#[derive(Default)]
struct Layout {
    zones: [Option<gpui::Bounds<gpui::Pixels>>; 4],
    items: HashMap<String, gpui::Bounds<gpui::Pixels>>,
    /// The applications painted this frame, with their windows, for the core to know where their
    /// icons are.
    apps: Vec<(Vec<loof_ipc::dock::WindowId>, gpui::Bounds<gpui::Pixels>)>,
    /// What the core was last told of it.
    icons_sent: Option<Vec<loof_ipc::dock::WindowIcons>>,
    /// Natural width of each slot (by `uid`) as last painted, for the place it opens or closes.
    natural: HashMap<u64, f32>,
    /// The centre of each slot (by `uid`) as last painted: where it disturbs the liquid as it
    /// comes or goes.
    centers: HashMap<u64, (f32, f32)>,
    /// Painted pills, by zone and module rank: regions of the glass as islands.
    pills: std::collections::BTreeMap<(usize, usize), PillBounds>,
}

/// A painted chip: its bounds, and the radius of its chip (each type has its own).
#[derive(Clone, Copy, Debug, PartialEq)]
struct PillBounds {
    bounds: gpui::Bounds<gpui::Pixels>,
    radius: f32,
}

/// Absolute probe that reads the painted bounds of its parent.
fn probe(
    layout: &Rc<RefCell<Layout>>,
    write: impl Fn(&mut Layout, gpui::Bounds<gpui::Pixels>) + 'static,
) -> impl IntoElement {
    let layout = layout.clone();
    gpui::canvas(
        move |bounds, _, _| write(&mut layout.borrow_mut(), bounds),
        |_, (), _, _| {},
    )
    .absolute()
    .left_0()
    .top_0()
    .size_full()
}

/// Tells the core, once a frame is laid out, where the band shows the icons of its applications'
/// windows, when that changed: every minimize of those windows flies into one.
fn icons_publisher(layout: &Rc<RefCell<Layout>>, commands: Sender<Command>) -> impl IntoElement {
    let layout = layout.clone();
    gpui::canvas(
        |_, _, _| {},
        move |_, (), window, _| {
            let origin = window.bounds().origin;
            let scale = window.scale_factor();
            let mut layout = layout.borrow_mut();
            let icons = layout
                .apps
                .iter()
                .map(|(windows, bounds)| loof_ipc::dock::WindowIcons {
                    windows: windows.clone(),
                    icon: crate::dock::icon_in_window(*bounds, origin, scale),
                })
                .collect();
            crate::dock::publish_icons(icons, &mut layout.icons_sent, &commands);
        },
    )
    .absolute()
    .size_0()
}
impl crate::gloofy::Stage for Bar {
    fn gloofy_states(&mut self) -> &mut HashMap<String, crate::gloofy::State> {
        &mut self.gloofy
    }

    fn motion_reduced(&self) -> bool {
        self.reduced_motion
    }

    fn gloofy_awake(&self) -> bool {
        self.gloofy_active()
    }
}

impl Bar {
    pub fn new(
        surface: loof_ipc::SurfaceId,
        icons: PathBuf,
        commands: Sender<Command>,
        candidate: bool,
    ) -> Self {
        let tray = crate::systray::TrayState::new(commands.clone(), surface.clone(), icons.clone());
        Self {
            auto_hide: None,
            hide: Default::default(),
            slide: crate::tween::Transition::at_rest(0.),
            watching: false,
            extent: 0.,
            filled: [false; 3],
            material_surface: None,
            liquid: Rc::default(),
            liquid_marks: Default::default(),
            #[cfg(test)]
            over_forced: false,
            #[cfg(test)]
            islands_forced: false,
            entrance: Default::default(),
            glass: crate::materials::default_glass(),
            glass_from: crate::materials::default_glass(),
            fading: None,
            span: None,
            span_released: false,
            painted: None,
            surface,
            dismissed: Default::default(),
            zones: Default::default(),
            shown: Default::default(),
            next_uid: 0,
            composed: false,
            values: HashMap::new(),
            tray,
            top: true,
            icons,
            loaded: HashMap::new(),
            icon_filter: None,
            window_filter: None,
            window_ground: None,
            icon_ground: None,
            icon_contrast: Default::default(),
            lit: crate::icon_idle::Lit::default(),
            lit_wake: false,
            commands,
            candidate,
            ticking: false,
            ambient_pending: false,
            timer: None,
            timer_dirty: false,
            timer_gen: 0,
            call_since: None,
            clock: 0,
            theme: Default::default(),
            style: crate::tween::StyleTransition::at_rest(Default::default()),
            styling: false,
            wheel: 0.,
            windows: Vec::new(),
            recency: Default::default(),
            pins: Vec::new(),
            fits: HashMap::new(),
            frame_fits: Vec::new(),
            layout: Rc::default(),
            pill_height: None,
            usable_height: 28.,
            hover: 0,
            gloofy: HashMap::new(),
            gloofy_frames: Default::default(),
            reduced_motion: false,
            wind_now: crate::wind_lean::Gust::CALM,
            wind_wake: None,
            connected: true,
            covered: false,
            frame_trace: Default::default(),
            refitted: false,
            update: None,
            update_tip: 0,
            update_tip_shown: None,
            update_tip_stale: false,
            net: Default::default(),
            history: Default::default(),
            direct_tools: Default::default(),
            screen: String::new(),
            border_paths: Rc::default(),
        }
    }

    /// The monitor target of the surface this Bar is on, which the Brightness Module resolves
    /// against the screens the core lists.
    pub fn set_screen(&mut self, target: &str) {
        self.screen = target.to_owned();
    }

    /// The auto-hide of the Bar, at launch and when a declaration changes it: turned off, a
    /// retracted Bar comes back, and the pointer has nothing more to say about it.
    pub fn set_auto_hide(
        &mut self,
        auto_hide: Option<crate::dock::AutoHide>,
        cx: &mut Context<Self>,
    ) {
        if self.auto_hide.is_some() && auto_hide.is_none() {
            self.hide = Default::default();
            self.slide
                .retarget(0., Instant::now(), HIDE_MS, HIDE_EASING);
            cx.notify();
        }
        self.auto_hide = auto_hide;
        if auto_hide.is_some() && !std::mem::replace(&mut self.watching, true) {
            let bar = cx.entity().downgrade();
            AUTO_HIDE.with_borrow_mut(|bars| bars.push(bar));
        }
    }

    /// One auto-hide turn, as a Dock's: the pointer in physical pixels against the edge of the
    /// Bar's screen. The Bar stays out while the pointer is on its band, while a popup hangs from a
    /// surface or thumbnails show, and while the editor holds it; a full screen retracts it at once.
    fn tick_hide(&mut self, cx: &mut Context<Self>) {
        let Some(config) = self.auto_hide else {
            return;
        };
        let hwnd = crate::seating::hwnd_of(self.surface.as_str());
        let Some((left, top, right, bottom)) = hwnd.and_then(crate::native::monitor_rect) else {
            return;
        };
        let now = Instant::now();
        if self.covered || hwnd.is_some_and(crate::foreground::is_covered) {
            if self.hide.suspend() {
                self.apply_hide(now, cx);
            }
            return;
        }
        if crate::carve_focus::holds_open(self.surface.as_str()) {
            if self.hide.hold() {
                self.apply_hide(now, cx);
            }
            return;
        }
        let mut cursor = windows::Win32::Foundation::POINT::default();
        // SAFETY: reading the cursor position into a local structure.
        if unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut cursor) }.is_err() {
            return;
        }
        let (x, y) = (cursor.x as f32, cursor.y as f32);
        let zone = crate::dock::RevealZone {
            monitor: (left as f32, top as f32, right as f32, bottom as f32),
            extent: self.extent,
            wake: config.wake_px.max(1) as f32,
            edge: self.edge(),
        };
        let inside = zone.contains(x, y) || crate::popup::is_open() || crate::preview::is_shown();
        if self.hide.tick(&config, inside, zone.at_edge(x, y), now) {
            self.apply_hide(now, cx);
        }
    }

    /// Slides the band to the auto-hide state that just flipped.
    fn apply_hide(&mut self, now: Instant, cx: &mut Context<Self>) {
        let target = if self.hide.hidden { 1. } else { 0. };
        let duration = if crate::materials::reduced_motion() {
            0.
        } else {
            HIDE_MS
        };
        self.slide.retarget(target, now, duration, HIDE_EASING);
        if self.hide.hidden {
            crate::preview::schedule_hide();
        }
        cx.notify();
    }

    /// A full-screen application covers the Bar: nothing must redraw it.
    pub fn covered(&self) -> bool {
        self.covered
    }

    /// A measure came in (CPU, RAM, network…): the Bar redraws once, at the next second, with every
    /// measure that came meanwhile. Each one arrived at its own moment of the second and redrew the
    /// whole Bar, three or four times a second at rest; the clock ticks at the same instant.
    pub fn redraw_at_next_second(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.ambient_pending, true) {
            return;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        let delay = until_next_second(now.as_millis() as u64);
        cx.spawn(async move |bar, cx| {
            // Thread-pool timer: one wake-up where `gpui::Timer` costs the async-io thread two.
            cx.background_executor()
                .timer(Duration::from_millis(delay))
                .await;
            let _ = bar.update(cx, |bar, cx| {
                bar.ambient_pending = false;
                if !bar.covered {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Core link open or cut: Gloofy drowses, then wakes up when it returns.
    pub fn set_connected(&mut self, connected: bool, cx: &mut Context<Self>) {
        if self.connected == connected {
            return;
        }
        self.connected = connected;
        self.resume_gloofy(true, cx);
    }

    /// Full screen opened or closed on the Bar's screen (tracked by the Surface).
    pub fn set_covered(&mut self, covered: bool, cx: &mut Context<Self>) {
        if self.covered == covered {
            return;
        }
        self.covered = covered;
        if covered && let Some(surface) = &mut self.material_surface {
            let _ = surface.hide();
        }
        self.resume_gloofy(false, cx);
    }

    /// Full-screen application in the foreground, or end of it: Gloofy freezes under
    /// `fullscreen_saving` `economy` or `standby`, then resumes.
    pub fn follow_saving(&mut self, cx: &mut Context<Self>) {
        self.resume_gloofy(false, cx);
    }

    fn gloofy_active(&self) -> bool {
        crate::gloofy::active(self.connected, self.covered, crate::foreground::saving())
    }

    fn resume_gloofy(&mut self, wake: bool, cx: &mut Context<Self>) {
        crate::gloofy::resume(self, wake, cx);
    }

    /// The material follows the plate of the entrance: cloaked with the window, faded with
    /// the plate. Set before the material is placed, so that it never shows ahead of the band.
    fn follow_entrance(&mut self, plate: loof_style::entrance::PlatePose) {
        let cloaked = self.entrance.cloaked;
        if let Some(surface) = &mut self.material_surface {
            surface.set_cloaked(cloaked);
            surface.set_opacity(plate.opacity);
        }
    }

    /// Is the glass of the band drawn over its content? On every Custom Glass that stays
    /// what it is (the cross-fade of two materials keeps the band's own colour) and whose content
    /// takes some of the lens: the same rule as the Dock's, [`crate::content_bridge::glass_over`].
    fn glass_over(&self) -> bool {
        #[cfg(test)]
        if self.over_forced {
            return true;
        }
        crate::content_bridge::glass_over(
            self.material(),
            self.fading.is_none(),
            self.theme.content_depth,
        )
    }

    /// The colour the shader lays under the content when the glass is over it: the band's, or the
    /// common chip's for the glass as islands, whose regions are the chips.
    fn glass_tint(&self) -> loof_style::Rgba {
        if self.islands() {
            self.theme.pill.background
        } else {
            self.theme.background
        }
    }

    /// What the glass draws over (`Some`), with the strength of the lens and the tone the Dock
    /// reads from the same place.
    fn glass_over_of(&self) -> Option<crate::material_surface::GlassOver> {
        self.glass_over().then(|| {
            let tint = self.glass_tint();
            crate::material_surface::GlassOver {
                tint: [tint.r, tint.g, tint.b, tint.a],
                content_lens: self.theme.content_depth,
                content_tone: self.theme.content_tone,
                content_on_top: false,
            }
        })
    }

    /// Tells the material whether it stands over the content, before its regions are set.
    fn follow_over(&mut self, over: Option<crate::material_surface::GlassOver>) {
        if let Some(surface) = &mut self.material_surface {
            surface.set_over(over);
        }
    }

    fn sync_material(&mut self, window: &Window, plate: loof_style::entrance::PlatePose) {
        let _span = crate::frame_trace::span("· material bar");
        let material = self.material();
        let now = Instant::now();
        let (glass, blur_radius) = (self.glass_at(now), self.theme.blur_radius);
        // Covered by a full-screen application: material turned off, capture included.
        // Fully retracted: nothing of the band is on screen, and nothing is captured for it.
        if material == loof_style::Material::Off || self.covered || self.slide.value(now) >= 1. {
            if let Some(surface) = &mut self.material_surface {
                let _ = surface.hide();
            }
            return;
        }
        let Some(hwnd) = crate::native::hwnd_of(window) else {
            return;
        };
        let scale = window.scale_factor();
        let size = window.viewport_size();
        let over = self.glass_over_of();
        // The islands follow the pills, and each zone with its own background its painted
        // bounds: both already carry the plate's offset.
        let (keys, regions) = self.glass_regions(size, scale, plate, now);
        if self.material_surface.is_none() {
            match crate::materials::Surface::new(hwnd) {
                Ok(surface) => self.material_surface = Some(surface),
                Err(error) => {
                    eprintln!("[loof-gpui-host] Bar material unavailable ({error})");
                    return;
                }
            }
        }
        self.follow_entrance(plate);
        self.follow_over(over);
        self.follow_liquid(&keys);
        if let Some(surface) = &mut self.material_surface
            && let Err(error) = surface.set_regions_fading(
                self.fading,
                material,
                blur_radius,
                self.theme.veil,
                glass,
                scale,
                &regions,
            )
        {
            eprintln!("[loof-gpui-host] Bar material not synchronized ({error})");
        }
    }

    /// The regions of the Bar's glass this frame, in physical pixels, each with the capsule it is:
    /// one per pill for the glass as islands, one per zone that draws something when each zone has
    /// its background, the band otherwise.
    fn glass_regions(
        &self,
        size: gpui::Size<gpui::Pixels>,
        scale: f32,
        plate: loof_style::entrance::PlatePose,
        now: Instant,
    ) -> (
        Vec<crate::bar_liquid::Key>,
        Vec<crate::material_geometry::GlassGeometry>,
    ) {
        use crate::bar_liquid::Key;
        let layout = self.layout.borrow();
        if self.islands() {
            let keys = layout
                .pills
                .keys()
                .take(loof_shell_native::material_surface::MAX_REGIONS)
                .map(|(zone, rank)| Key::Pill(*zone, *rank))
                .collect();
            return (keys, island_regions(&layout, scale));
        }
        if self.fits_content() {
            let keys = (0..3)
                .filter(|zone| self.filled[*zone] && layout.zones[zone + 1].is_some())
                .map(Key::Zone)
                .collect();
            let regions = zone_regions(&layout, self.filled, self.theme.radius, scale);
            return (keys, regions);
        }
        drop(layout);
        (
            vec![Key::Band],
            vec![self.band_geometry(size, scale, plate, now)],
        )
    }

    /// The hills of the liquid's capsules for the material, in the order of its regions
    /// (`keys`): none for a capsule at rest.
    fn follow_liquid(&mut self, keys: &[crate::bar_liquid::Key]) {
        let Some(surface) = &mut self.material_surface else {
            return;
        };
        let liquid = self.liquid.borrow();
        match liquid.as_ref() {
            Some(liquid) => {
                let mut hills = liquid.hills(keys);
                surface.set_hill(hills.next().flatten());
                surface.set_more_hills(hills);
            }
            None => {
                surface.set_hill(None);
                surface.set_more_hills(std::iter::empty());
            }
        }
    }

    /// One frame of the Bar's liquid, before the material reads its hills. The Bar reads the
    /// Effect Liquid from its own style; nothing moves under reduced motion, while the Bar comes in, hides
    /// or is covered, and then the liquid is dropped. A Module that comes or goes disturbs it where
    /// it stands. True while a capsule still moves: the Bar asks for another frame.
    fn step_liquid(
        &mut self,
        window: &Window,
        plate: loof_style::entrance::PlatePose,
        still: bool,
        now: Instant,
    ) -> bool {
        let settings = if still {
            None
        } else {
            crate::bar_liquid::settings(self.theme.liquid, crate::materials::reduced_motion())
        };
        let Some(settings) = settings else {
            self.liquid.borrow_mut().take();
            self.liquid_marks.clear();
            return false;
        };
        {
            let mut liquid = self.liquid.borrow_mut();
            match liquid.as_mut() {
                Some(liquid) => liquid.retune(settings),
                None => *liquid = Some(crate::bar_liquid::Liquid::new(settings)),
            }
        }
        self.mark_presence(now);
        let gust = self.wind_now;
        if let Some(liquid) = self.liquid.borrow_mut().as_mut() {
            liquid.set_wind(gust.blows().then_some(gust));
        }
        if self
            .liquid
            .borrow()
            .as_ref()
            .is_none_or(|liquid| liquid.idle())
        {
            return false;
        }
        let scale = window.scale_factor();
        let size = window.viewport_size();
        let (keys, regions) = self.glass_regions(size, scale, plate, now);
        let capsules = crate::bar_liquid::capsules(&keys, &regions, scale, size);
        let _span = crate::frame_trace::span("· liquid bar");
        self.liquid
            .borrow_mut()
            .as_mut()
            .is_some_and(|liquid| liquid.frame(&capsules, scale, now))
    }

    /// Lays on the liquid the Modules that start coming or going, once each, where they stand.
    fn mark_presence(&mut self, now: Instant) {
        let layout = self.layout.borrow();
        let mut liquid = self.liquid.borrow_mut();
        let Some(liquid) = liquid.as_mut() else {
            return;
        };
        let mut running = std::collections::HashSet::new();
        for slot in self.shown.iter().flatten() {
            if !slot.presence.running(now) {
                continue;
            }
            running.insert(slot.uid);
            let Some(center) = layout.centers.get(&slot.uid) else {
                continue;
            };
            if self.liquid_marks.insert(slot.uid) {
                if slot.live {
                    liquid.arrive(*center);
                } else {
                    liquid.hollow(*center);
                }
            }
        }
        self.liquid_marks.retain(|uid| running.contains(uid));
    }
    /// The glass of a band that spans the edge, in physical pixels: the painted plate, slid by the
    /// entrance and the retraction.
    fn band_geometry(
        &self,
        size: gpui::Size<gpui::Pixels>,
        scale: f32,
        plate: loof_style::entrance::PlatePose,
        now: Instant,
    ) -> crate::material_geometry::GlassGeometry {
        let [top, right, bottom, left] = self.theme.margin;
        let [tl, tr, br, bl] = self.theme.radius;
        // While the thickness animates, the plate is shorter or taller than the window and stays
        // against the Bar's edge.
        let window_height = f32::from(size.height);
        let painted = self.painted.unwrap_or(window_height);
        // The band slides with the plate of the entrance, and with its own retraction.
        let shift = self.plate_offset(plate) + self.hide_offset(now, painted);
        let origin = plate_origin(self.top, window_height, painted);
        crate::material_geometry::GlassGeometry {
            left: left * scale,
            top: (origin + top + shift) * scale,
            right: (f32::from(size.width) - right) * scale,
            bottom: (origin + painted - bottom + shift) * scale,
            radius_top_left: tl * scale,
            radius_top_right: tr * scale,
            radius_bottom_right: br * scale,
            radius_bottom_left: bl * scale,
        }
    }

    /// The background hugs the modules of each zone instead of spanning the edge.
    fn fits_content(&self) -> bool {
        self.theme.extent == loof_style::DockExtent::Content
    }

    /// Common height of the pills at the painted thickness of the band.
    fn pill_height(&self, painted: f32) -> f32 {
        pill_height(&self.theme, painted)
    }

    /// Height of the modules with their own background (gauges, chips, notifications): 28 px,
    /// reduced to fit in a pill, or in the band when it is lower.
    fn control_height(&self) -> f32 {
        self.pill_height.unwrap_or(self.usable_height).min(28.)
    }

    /// Shape of a Module made of a single control for this frame: the inside of the chip of its
    /// type (`kind`) when that chip is on, its own small shape otherwise. `None` is
    /// the update element, which is not a module type and follows the common base.
    fn control(&self, kind: Option<ChipKind>) -> Control {
        let chip = kind.map_or(&self.theme.pill, |kind| self.theme.chip(kind));
        match self.pill_height {
            Some(height) if chip.enabled => Control::filling(chip, height, self.theme.common.hover),
            _ => Control::own(self.control_height(), &self.theme.common),
        }
    }

    /// Glass as islands: under the pills only, for a material computed by gloof (Custom Blur,
    /// Custom Glass); system materials always cover the band, as does Windows Blur standing in for
    /// them below build 28000.
    fn islands(&self) -> bool {
        #[cfg(test)]
        if self.islands_forced {
            return self.theme.any_chip() && self.theme.glass_islands;
        }
        self.theme.any_chip()
            && self.theme.glass_islands
            && matches!(
                crate::materials::available(self.material()),
                loof_style::Material::Blur | loof_style::Material::CustomGlass
            )
    }

    /// The material drawn this frame: the displayed Theme's, or the one a cross-fade applies from
    /// its start.
    fn material(&self) -> loof_style::Material {
        self.fading
            .map_or(self.theme.material, |fade| fade.applied())
    }

    /// The material cross-fade of `now`: the displayed material and the target, on the colour
    /// channel of the running change; `None` at rest, for a pair that flips, and once the channel
    /// is done.
    fn material_fade(&self, now: Instant) -> Option<crate::material_fade::MaterialFade> {
        if !self.styling {
            return None;
        }
        crate::material_fade::MaterialFade::between(
            crate::materials::available(self.style.from().material),
            crate::materials::available(self.style.target().material),
            self.style.color_progress(now),
        )
    }

    /// The wind of the Effect Windy that blows over the Bar at `now`, whatever its material
    /// (its glass ripples or its blur frosts only on a custom one), where its window stands on the
    /// screen; none under reduced motion, nor while the band is hidden or covered.
    fn wind(&self, now: Instant, window: &Window) -> crate::wind_lean::Gust {
        let wind = self.glass_at(now).wind;
        if !wind.is_on() || self.reduced_motion || self.hide.hidden || self.covered {
            return crate::wind_lean::Gust::CALM;
        }
        crate::wind_lean::Gust::over(wind, window)
    }

    /// Asks for the next frame of the wind, unless one is already asked for.
    fn schedule_wind_wake(&mut self, cx: &mut Context<Self>) {
        if self.wind_wake.is_some() {
            return;
        }
        self.wind_wake = Some(cx.spawn(async move |bar, cx| {
            Timer::after(WIND_FRAME).await;
            let _ = bar.update(cx, |bar, cx| {
                bar.wind_wake = None;
                cx.notify();
            });
        }));
    }

    /// `icon`, leaning with the wind of this frame about the middle of its base.
    fn windy(&self, icon: impl IntoElement) -> gpui::AnyElement {
        self.wind_now.lean(self.edge(), icon)
    }

    /// The glass settings of `now`: blended from the Glass displayed to the target.
    fn glass_at(&self, now: Instant) -> crate::material_surface::GlassProbeSettings {
        if self.styling {
            self.glass_from
                .blended(self.glass, self.style.color_progress(now))
        } else {
            self.glass
        }
    }

    /// New typed style resolved by the core: the whole appearance of the band. It blends from the
    /// displayed Theme unless it is `immediate`: a live edit, the first style, reduced
    /// motion, or the shell coming in.
    pub fn set_style(&mut self, style: &loof_style::Style, immediate: bool) {
        self.set_style_at(style, immediate, Instant::now());
    }

    /// [`Self::set_style`] at a given instant.
    fn set_style_at(&mut self, style: &loof_style::Style, immediate: bool, now: Instant) {
        // A value of the Status bar Carve has selected changed: its mark answers.
        crate::carve_focus::answer(self.surface.as_str());
        let theme = crate::bar_theme::Theme::from_style(style);
        let instant = immediate || self.entrance.cloaked || self.entrance_play().running(now);
        // The glass the change starts from is the one displayed now.
        let displayed_glass = self.glass_at(now);
        // A thickness change that began just before, in the same Save, shares its clock.
        let now = crate::tween::joined(
            now,
            self.span
                .filter(|span| span.running(now))
                .map(|span| span.start()),
        );
        // What the rest of this method derives from the Theme reads the target, at once.
        self.style.retarget(theme.clone(), now, instant);
        self.theme = self.style.value(now);
        self.styling = self.style.running(now);
        self.glass_from = displayed_glass;
        self.glass = crate::materials::glass_from_style(style);
        // The wind of Windy, where the Effect applies to this Bar.
        self.glass.wind = crate::materials::wind_from_style(style);
        // The rain of Rainy and the flashes of Lightning, where they apply to this Bar.
        self.glass.weather = crate::materials::weather_from_style(style);
        // The adaptive contrast looks at what lies under the icons: the chip of their Module
        // when it has one, otherwise the band.
        let ground = |theme: &crate::bar_theme::Theme, kind: ChipKind| {
            let chip = theme.chip(kind);
            if chip.enabled {
                crate::icon_filter::Ground {
                    background: crate::dock_theme::over(chip.background, theme.background),
                    text: chip.text,
                }
            } else {
                crate::icon_filter::Ground {
                    background: theme.background,
                    text: theme.text,
                }
            }
        };
        let applications_ground = ground(&theme, ChipKind::Applications);
        let icon_filter = crate::icon_filter::IconFilter::from_style(
            style,
            &loof_style::bar::application_icon(),
            applications_ground,
        );
        // The Tray and Active window have their own treatment, which follows the Bar's until it is
        // set apart.
        self.tray
            .set_filter(crate::icon_filter::IconFilter::from_style(
                style,
                &loof_style::bar::tray_icon(),
                ground(&theme, ChipKind::Tray),
            ));
        let window_ground = ground(&theme, ChipKind::ActiveWindow);
        let window_filter = crate::icon_filter::IconFilter::from_style(
            style,
            &loof_style::bar::active_window_icon(),
            window_ground,
        );
        // What an icon becomes depends on its treatment and, for a choice of contrast, on its ground.
        // The grid of the Flyout lies on the ground of the popup, which changes with the same style.
        if icon_filter != self.icon_filter
            || Some(applications_ground) != self.icon_ground
            || window_filter != self.window_filter
            || Some(window_ground) != self.window_ground
        {
            self.icon_filter = icon_filter;
            self.icon_ground = Some(applications_ground);
            self.window_filter = window_filter;
            self.window_ground = Some(window_ground);
            self.loaded
                .retain(|(_, _, used, _), _| *used == IconUse::Plain);
        } else {
            self.loaded
                .retain(|(_, _, used, _), _| *used != IconUse::Flyout);
        }
    }

    /// Brings `theme` to what `style` shows at `now`; whether the change is still blending. One
    /// last refresh lands exactly on the target.
    fn refresh_style(&mut self, now: Instant) -> bool {
        if !self.styling {
            return false;
        }
        self.theme = self.style.value(now);
        self.styling = self.style.running(now);
        self.styling
    }

    /// Tests: no material (an off-screen capture must not start Custom Blur, which captures the
    /// desktop); the tint is drawn over whatever the window shows behind the Bar.
    #[cfg(test)]
    pub(crate) fn without_material(&mut self) {
        self.theme.material = loof_style::Material::Off;
    }

    /// Where the Bar stands in its entrance: cloaked or not, and the clock of its play.
    pub fn set_entrance(&mut self, scene: crate::entrance::Scene) {
        self.entrance = scene;
    }

    /// The items of the Bar's entrance and exit: one per drawn Module, across the three zones.
    pub(crate) fn entrance_items(&self) -> usize {
        self.zones
            .iter()
            .flatten()
            .filter(|module| module.enters())
            .count()
    }

    /// The play of this frame.
    fn entrance_play(&self) -> crate::entrance::Play {
        self.entrance
            .play(self.entrance_items(), crate::entrance::BAR_TRAVEL)
    }

    /// The shell is going: the material is cloaked at once, with its window, so that
    /// nothing of it shows until the process ends.
    pub(crate) fn cloak_material(&mut self) {
        if let Some(surface) = &mut self.material_surface {
            surface.set_cloaked(true);
        }
    }

    /// Signed offset of the band of a Bar that hides or comes back: toward its own edge.
    fn hide_offset(&self, now: Instant, painted: f32) -> f32 {
        let travel = hide_travel(self.slide.value(now), painted);
        if self.top { -travel } else { travel }
    }

    /// Signed offset of the plate: toward the Bar's own edge.
    fn plate_offset(&self, plate: loof_style::entrance::PlatePose) -> f32 {
        if self.top {
            -plate.offset
        } else {
            plate.offset
        }
    }

    /// The window moves to the other edge or changes thickness while the shell runs:
    /// the folds are measured again at the next frame, and a popup that hung from the Bar closes.
    pub fn reseated(&mut self) {
        self.fits.clear();
        crate::popup::request_close();
        // A sample held for the editor is not closed by that: it opens again from its place.
        crate::carve_sample::reopen_later();
    }

    /// The window of the Bar changes thickness, on the same edge: the plate grows or shrinks
    /// over [`crate::tween::SIZE_MS`] while the window holds the larger end. Returns the thickness
    /// the window must hold, or `None` when nothing animates: an `instant` change, the reduced
    /// motion of Windows (the caller's), the entrance of the shell. A change in flight restarts from the displayed
    /// thickness, and a change that begins with a style change (the same Save) shares its clock.
    pub fn begin_span(&mut self, from: f32, to: f32, instant: bool, now: Instant) -> Option<f32> {
        let instant = instant || self.entrance.cloaked || self.entrance_play().running(now);
        let displayed = self.span.map_or(from, |span| span.value(now));
        if instant || displayed == to {
            self.span = None;
            self.span_released = false;
            self.painted = None;
            return None;
        }
        let style = self.styling.then(|| self.style.started_at());
        let span = crate::tween::Span::new(displayed, to, crate::tween::joined(now, style));
        self.span = Some(span);
        self.span_released = false;
        Some(span.hold())
    }

    /// The thickness of the plate at `now`, for this frame (`self.painted`); whether it still plays.
    /// The window is told when it is over, and the span goes once the window is at its final size.
    fn step_span(&mut self, window_height: f32, now: Instant, cx: &mut Context<Self>) -> bool {
        let Some(span) = self.span else {
            self.painted = None;
            return false;
        };
        let step = span_step(&span, window_height, now);
        if !step.running && !self.span_released {
            self.span_released = true;
            crate::seating::end_widen(self.surface.as_str(), cx);
        }
        if step.settled {
            self.span = None;
            self.span_released = false;
            self.painted = None;
            return false;
        }
        self.painted = Some(step.height);
        true
    }

    /// Same Module, other settings, or another Module altogether.
    fn same_kind(a: &Module, b: &Module) -> bool {
        std::mem::discriminant(a) == std::mem::discriminant(b)
    }

    fn slot(&mut self, module: Module, presence: Presence) -> Slot {
        self.next_uid += 1;
        Slot {
            uid: self.next_uid,
            module,
            presence,
            live: true,
        }
    }

    /// Brings the display to a new declaration; whether the Modules changed. Each zone is aligned
    /// with what it displays (the Modules that are going included): a Module that stays keeps its
    /// slot (and comes back if it was going), one whose settings changed takes them without any
    /// animation, a new one comes in and a missing one goes. `instant`: every slot is at rest.
    ///
    /// What is kept by place (`bar-{zone}-{index}`: the fold of the applications, Gloofy) follows its
    /// Module to its new place.
    fn recompose(&mut self, zones: [Vec<Module>; 3], instant: bool, now: Instant) -> bool {
        use module_presence::Edit;
        let changed = zones != self.zones;
        let place = |zone: usize, index: usize| format!("bar-{zone}-{index}");
        // (old place, new place, the Module is the same).
        let mut moves: Vec<(String, String, bool)> = Vec::new();
        let mut shown: [Vec<Slot>; 3] = Default::default();
        for zone in 0..3 {
            let target = &zones[zone];
            let old = std::mem::take(&mut self.shown[zone]);
            if instant {
                let before = &self.zones[zone];
                for edit in module_presence::align(before, target, Self::same_kind) {
                    match edit {
                        Edit::Keep { shown, target } => {
                            moves.push((place(zone, shown), place(zone, target), true))
                        }
                        Edit::Modify { shown, target } => {
                            moves.push((place(zone, shown), place(zone, target), false))
                        }
                        _ => {}
                    }
                }
                let slots: Vec<Slot> = target
                    .iter()
                    .map(|module| self.slot(module.clone(), Presence::at_rest(true)))
                    .collect();
                shown[zone] = slots;
                continue;
            }
            // The place of each slot among the live ones.
            let mut live = 0;
            let places: Vec<Option<usize>> = old
                .iter()
                .map(|slot| {
                    slot.live.then(|| {
                        live += 1;
                        live - 1
                    })
                })
                .collect();
            let displayed: Vec<Module> = old.iter().map(|slot| slot.module.clone()).collect();
            let mut old: Vec<Option<Slot>> = old.into_iter().map(Some).collect();
            for edit in module_presence::align(&displayed, target, Self::same_kind) {
                match edit {
                    Edit::Keep {
                        shown: from,
                        target: to,
                    } => {
                        let mut slot = old[from].take().expect("each slot is edited once");
                        if let Some(before) = places[from] {
                            moves.push((place(zone, before), place(zone, to), true));
                        }
                        if !slot.live {
                            slot.live = true;
                            slot.presence.retarget(true, now);
                        }
                        shown[zone].push(slot);
                    }
                    // A Module that was going is not given new settings: it goes, the other comes.
                    Edit::Modify {
                        shown: from,
                        target: to,
                    } if places[from].is_none() => {
                        let gone = old[from].take().expect("each slot is edited once");
                        shown[zone].push(gone);
                        let entering = self.slot(target[to].clone(), Presence::entering(now));
                        shown[zone].push(entering);
                    }
                    Edit::Modify {
                        shown: from,
                        target: to,
                    } => {
                        let mut slot = old[from].take().expect("each slot is edited once");
                        if let Some(before) = places[from] {
                            moves.push((place(zone, before), place(zone, to), false));
                        }
                        slot.module = target[to].clone();
                        shown[zone].push(slot);
                    }
                    Edit::Enter { target: to } => {
                        let slot = self.slot(target[to].clone(), Presence::entering(now));
                        shown[zone].push(slot);
                    }
                    Edit::Leave { shown: from } => {
                        let mut slot = old[from].take().expect("each slot is edited once");
                        if slot.live {
                            slot.live = false;
                            slot.presence.retarget(false, now);
                        }
                        shown[zone].push(slot);
                    }
                }
            }
        }
        // The fold of an `applications` module is kept for a Module that stayed as it was.
        let fits = std::mem::take(&mut self.fits);
        self.fits = moves
            .iter()
            .filter(|(_, _, same)| *same)
            .filter_map(|(from, to, _)| Some((to.clone(), *fits.get(from)?)))
            .collect();
        // A Gloofy follows its Module; `configure` drops the ones whose options changed.
        let mut gloofy = std::mem::take(&mut self.gloofy);
        self.gloofy = moves
            .iter()
            .filter_map(|(from, to, _)| Some((to.clone(), gloofy.remove(from)?)))
            .collect();
        self.zones = zones;
        self.shown = shown;
        changed
    }

    /// The presence of the Modules at `now`: the ones that are gone are dropped; whether any still
    /// moves, which keeps the frames coming.
    fn settle_presence(&mut self, now: Instant) -> bool {
        let mut moving = false;
        let mut dropped = false;
        for slots in &mut self.shown {
            let before = slots.len();
            slots.retain(|slot| slot.live || !slot.presence.gone(now));
            dropped |= slots.len() != before;
            moving |= slots.iter().any(|slot| slot.presence.running(now));
        }
        if dropped {
            let shown = &self.shown;
            let kept = |uid: &u64| shown.iter().flatten().any(|slot| slot.uid == *uid);
            let mut layout = self.layout.borrow_mut();
            layout.natural.retain(|uid, _| kept(uid));
            layout.centers.retain(|uid, _| kept(uid));
        }
        moving
    }

    /// A new declaration of the surface. The Modules that come or go take their place over
    /// [`module_presence::PRESENCE_MS`], unless `immediate`, the first one, reduced motion,
    /// or the shell's entrance say otherwise.
    pub fn configure(&mut self, surface: &Value, immediate: bool, cx: &mut Context<Self>) {
        self.configure_at(surface, immediate, Instant::now(), cx);
    }

    /// [`Self::configure`] at a given instant.
    fn configure_at(
        &mut self,
        surface: &Value,
        immediate: bool,
        now: Instant,
        cx: &mut Context<Self>,
    ) {
        let instant = immediate
            || !self.composed
            || crate::materials::reduced_motion()
            || self.entrance.cloaked
            || self.entrance_play().running(now);
        if self.recompose(zones(surface), instant, now) {
            // Modules came, went or moved without a restart: a popup may hang from one
            // that left.
            crate::popup::request_close();
            // A sample held for the editor opens again, from the module that shows it now.
            crate::carve_sample::reopen_later();
        }
        self.composed = true;
        self.direct_tools = crate::module_flyout::direct_tools(surface);
        // The Weather Module follows a place the core must know.
        self.watch_weather();
        self.top = surface.get("edge").and_then(Value::as_str) != Some("bottom");
        // Its auto-hide, when the declaration says something of it.
        if let Some(auto_hide) = crate::dock::AutoHide::declared(surface) {
            self.set_auto_hide(auto_hide, cx);
        }
        // A Gloofy whose module stays in place with the same options does not wake up again; the
        // others start from zero.
        let zones = &self.zones;
        self.gloofy.retain(|id, state| {
            gloofy_module(zones, id).is_some_and(|options| options == state.options)
        });
        self.clock += 1;
        self.ticking = false;
        self.start_clock(cx);
        // The chips that show the timer may have come or gone.
        self.timer_dirty = true;
        self.sync_timer(cx);
    }

    /// Gloofy monogram of a Brand module, set by its running animation.
    fn gloofy_mark(
        &mut self,
        id: &str,
        options: crate::gloofy::Options,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        use crate::gloofy::{BLEED, HEIGHT, WIDTH};
        let pose = crate::gloofy::pose_of(self, id, options, cx);
        let (pose, palette) = if self.connected {
            (pose, self.palette())
        } else {
            (crate::gloofy::disconnected(), grayscale(self.palette()))
        };
        let Some(frame) = self.gloofy_frames.frame(id, &pose, palette, scale) else {
            return div().into_any_element();
        };
        // Gloofy leans with the wind where it stands, like the Bar's other icons, about the
        // middle of the base of its mark: the box that leans is the mark's, its image bleeds out of
        // it (`img` is not clipped).
        self.windy(
            div().flex().flex_none().w(px(WIDTH)).h(px(HEIGHT)).child(
                img(frame)
                    .w(px(WIDTH))
                    .h(px(HEIGHT + 2. * BLEED))
                    .mt(px(-BLEED))
                    .opacity(pose.mark.opacity),
            ),
        )
    }

    /// Takes an event of `topic`; `false` when it changes nothing the Bar shows (a notification
    /// area published again as it was), so that it is not redrawn for nothing.
    pub fn event(&mut self, topic: &str, payload: Value) -> bool {
        if topic == loof_ipc::update::OFFER_TOPIC {
            // An unreadable or `null` offer shows nothing.
            let offer = crate::bar_update::decode(&payload);
            self.update =
                crate::bar_update::State::apply(self.update.take(), offer, Instant::now());
            let open = crate::popup::is_open_from(crate::bar_update::TIP_OWNER);
            if self.update.is_none() && open {
                crate::popup::request_close();
            }
            // The tip shown says something else now (a download moved on): reopened at render.
            if let (Some(state), Some((_, tip, lines))) = (&self.update, &self.update_tip_shown)
                && open
                && state.shown.lines(*tip) != *lines
            {
                self.update_tip_stale = true;
            }
        } else if topic == loof_ipc::systray::TOPIC_SYSTRAY {
            match SystrayEvent::from_payload(&payload) {
                Ok(SystrayEvent::Snapshot { icons, pinned }) => {
                    return self.tray.snapshot(icons, pinned);
                }
                Err(error) => eprintln!("[loof-gpui-host] systray unreadable ({error})"),
            }
        } else {
            if topic == loof_ipc::dock::TOPIC_WINDOWS
                && let Ok(loof_ipc::dock::WindowsEvent::Snapshot {
                    windows,
                    order,
                    pinned,
                    icon_contrast,
                    ..
                }) = loof_ipc::dock::WindowsEvent::from_payload(&payload)
            {
                self.recency.observe(&windows);
                crate::preview::observe(self.surface.as_ref(), &windows);
                self.windows = windows;
                self.icon_contrast = icon_contrast;
                self.pins = crate::bar_applications::pins(&pinned, &order);
                if !self.lit.is_empty() {
                    self.settle_lit(Instant::now());
                }
            }
            if topic == loof_ipc::notifications::TOPIC_NOTIFICATIONS {
                let (_, items) = notifications(Some(&payload));
                let present: Vec<u32> = items.iter().map(|item| item.id).collect();
                confirm_dismissed(&mut self.dismissed.borrow_mut(), &present);
            }
            if topic == loof_ipc::net::TOPIC {
                self.net.observe(&payload, Instant::now());
            }
            self.history.record(topic, &payload, Instant::now());
            if topic == loof_ipc::gpu::TOPIC {
                self.record_gpu(&payload, Instant::now());
            }
            if topic == loof_ipc::datetime::TOPIC {
                self.record_timer(&payload);
            }
            self.values.insert(topic.to_owned(), payload);
        }
        true
    }

    /// What a module Flyout reads from its chip: the last value of `topic` and its 90 s
    /// history.
    pub(crate) fn flyout_feed(&self, topic: &str) -> (Option<Value>, Vec<(Instant, f32)>) {
        (self.values.get(topic).cloned(), self.history.samples(topic))
    }

    /// Feeds a topic as if its event had arrived at `at` (the history keeps the instants).
    #[cfg(test)]
    pub(crate) fn feed_at(&mut self, topic: &str, payload: Value, at: Instant) {
        self.history.record(topic, &payload, at);
        if topic == loof_ipc::gpu::TOPIC {
            self.record_gpu(&payload, at);
        }
        if topic == loof_ipc::datetime::TOPIC {
            self.record_timer(&payload);
        }
        self.values.insert(topic.to_owned(), payload);
    }

    /// Whether the network connection warns at this instant: the chip's dot, the tooltip and the
    /// NET Flyout turn `--warn` together, after the same delay.
    pub(crate) fn net_warned(&self) -> bool {
        self.net.warned(Instant::now()).0
    }

    /// The click of a resource or volume chip: its Flyout, opened on press like the Bar's
    /// other popups (a second press closes it); the Windows tool `direct` with `click = "tool"`.
    fn module_click(
        &self,
        chip: gpui::Stateful<gpui::Div>,
        id: &str,
        topic: &str,
        resource_monitor: bool,
        direct: (&'static str, Value),
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let Some(module) = crate::module_flyout::module_of(topic)
            .filter(|module| crate::module_flyout::has_flyout(*module))
            .filter(|_| !self.direct_tools.contains(id))
        else {
            let (method, params) = direct;
            return chip
                .on_click(cx.listener(move |bar, _, _, _| bar.send(method, params.clone())));
        };
        let key = id.to_owned();
        let probe_key = key.clone();
        chip.relative()
            .child(probe(&self.layout, move |layout, bounds| {
                layout.items.insert(probe_key.clone(), bounds);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |bar, event: &gpui::MouseDownEvent, window, cx| {
                    let owner = format!("module-flyout:{}:{key}", bar.surface);
                    if crate::popup::is_open_from(&owner) {
                        return;
                    }
                    let anchor = bar.button_anchor(&key, event.position.x, window, cx);
                    let parts = bar.flyout_parts(module, &key, owner, anchor, resource_monitor, cx);
                    cx.defer(move |cx| crate::module_flyout::open(cx, parts));
                }),
            )
    }

    /// What the Flyout of the resource or volume chip `key` opens with.
    fn flyout_parts(
        &self,
        module: loof_ipc::module_detail::DetailModule,
        key: &str,
        owner: String,
        anchor: crate::popup::Anchor,
        resource_monitor: bool,
        cx: &mut Context<Self>,
    ) -> crate::module_flyout::Parts {
        crate::module_flyout::Parts {
            module,
            anchor,
            owner,
            source: crate::module_flyout::Source::Bar(cx.entity().downgrade()),
            commands: self.commands.clone(),
            resource_monitor,
            icons: self.theme.icons,
            warn: self.theme.badge,
            options: self.options_at(key),
        }
    }

    /// The module whose popup a sample of `kind` shows, if the Bar has one.
    pub(crate) fn sample_spot(&self, kind: loof_ipc::pick::SampleKind) -> Option<String> {
        sample_spot_in(&self.zones, &self.direct_tools, kind)
    }

    /// Opens the popup of the module that shows a sample of `kind`, by the module's own
    /// opening, under an owner of [`crate::carve_sample`]: the popup takes neither the foreground nor
    /// the keyboard and stays open for the editor. `false` when the Bar has no such module.
    pub(crate) fn open_sample(
        &mut self,
        kind: loof_ipc::pick::SampleKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(key) = self.sample_spot(kind) else {
            return false;
        };
        let mut parts = key
            .strip_prefix("bar-")
            .into_iter()
            .flat_map(|at| at.split('-'));
        let (Some(Ok(zone)), Some(Ok(index))) = (
            parts.next().map(str::parse::<usize>),
            parts.next().map(str::parse::<usize>),
        ) else {
            return false;
        };
        let Some(module) = self
            .zones
            .get(zone)
            .and_then(|zone| zone.get(index))
            .cloned()
        else {
            return false;
        };
        // Under the middle of its chip, as a press there would open it.
        let x = self
            .layout
            .borrow()
            .items
            .get(&key)
            .map_or(gpui::px(0.), |chip| chip.center().x);
        let mut anchor = self.tip_anchor(&key, x, window, cx);
        if kind == loof_ipc::pick::SampleKind::Overlay {
            // An Overlay would cover the screen and the editor with it: the sample is smaller, in a
            // corner of the work area.
            let bounds = crate::sample_placeholder::overlay_bounds(anchor.work);
            anchor.screen = bounds;
            anchor.work = bounds;
        }
        let surface = self.surface.clone();
        let sample = |real: String| crate::carve_sample::owner_of(&real);
        match module {
            Module::DateTime {
                blocks,
                calendar,
                timer,
            } => {
                let parts = crate::calendar::Parts {
                    owner: sample(format!("calendar:{surface}:{key}")),
                    anchor,
                    commands: self.commands.clone(),
                    options: calendar,
                    show_time: !crate::datetime::shows_time(&blocks),
                    timer: Some(crate::calendar::TimerLink {
                        bar: cx.entity().downgrade(),
                        options: timer,
                    }),
                };
                cx.defer(move |cx| crate::calendar::open(cx, parts));
            }
            Module::Volume(_) | Module::Resource { .. } => {
                let (topic, monitor) = match &module {
                    Module::Resource { topic, gauge, .. } => (*topic, gauge.resource_monitor),
                    _ => ("vol", false),
                };
                let Some(detail) = crate::module_flyout::module_of(topic) else {
                    return false;
                };
                // The NET Flyout opens as the chip's does, without the Resource Monitor.
                let monitor = monitor && topic != "net";
                let owner = sample(format!("module-flyout:{surface}:{key}"));
                let parts = self.flyout_parts(detail, &key, owner, anchor, monitor, cx);
                cx.defer(move |cx| crate::module_flyout::open(cx, parts));
            }
            Module::Notifications {
                surface: kind,
                align,
            } => {
                let (access, rows) = self.notification_rows(window.scale_factor());
                let parts = PanelParts {
                    access,
                    rows,
                    commands: crate::popup::link(surface),
                    dismissed: self.dismissed.clone(),
                    owner: cx.entity().downgrade(),
                };
                let owner = sample("notifications".to_owned());
                cx.defer(move |cx| open_notifications(cx, owner, anchor, kind, align, parts));
            }
            Module::SystemMenu(options) => {
                // The sample's Overlay is the anchor's reduced screen, not the configured monitor.
                let options = crate::system_menu::Options {
                    monitor: None,
                    work_area: false,
                    ..options
                };
                let (buttons, inks) = (self.theme.icons.buttons, self.theme.icon_inks);
                let commands = crate::popup::link(surface);
                let owner = sample("system-menu".to_owned());
                cx.defer(move |cx| {
                    crate::system_menu::open(cx, owner, &options, buttons, inks, anchor, commands);
                });
            }
            _ => return false,
        }
        true
    }

    /// Opens the placeholder of a Panel or Overlay sample from this Bar, when no module of the Bars
    /// opens one.
    pub(crate) fn open_sample_placeholder(
        &self,
        kind: loof_ipc::pick::SampleKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let anchor = self.tip_anchor("", window.bounds().size.width, window, cx);
        cx.defer(move |cx| crate::sample_placeholder::open(cx, anchor, kind));
    }

    /// The notifications the panel lists, the dismissed ones left out, with their icons at `scale`.
    fn notification_rows(
        &mut self,
        scale: f32,
    ) -> (loof_ipc::notifications::AccessStatus, Vec<NotificationRow>) {
        let (access, mut items) = notifications(self.values.get("notifications"));
        items.retain(|item| !self.dismissed.borrow().contains(&item.id));
        let side = (NOTIFICATION_ICON * scale).round().max(1.) as u32;
        let rows = items
            .into_iter()
            .map(|item| NotificationRow {
                image: item
                    .icon
                    .as_deref()
                    .and_then(|url| self.tray_image(url, side)),
                item,
            })
            .collect();
        (access, rows)
    }

    /// Update item, at the very end of the right zone; nothing without an offer.
    fn update_element(&mut self, scale: f32, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        use crate::bar_update::{CLOSE_KEY, KEY, Look, TIP_OWNER, parts};
        let state = self.update.clone()?;
        // The tip follows a download that moves on.
        if std::mem::take(&mut self.update_tip_stale)
            && let Some((anchor, tip, _)) = self.update_tip_shown.clone()
            && crate::popup::is_open_from(TIP_OWNER)
        {
            let shown = state.shown.clone();
            self.update_tip_shown = Some((anchor, tip, shown.lines(tip)));
            cx.defer(move |cx| crate::bar_update::open_tip(cx, anchor, tip, &shown));
        }
        let look = Look {
            text: self.theme.text,
            muted: self.theme.muted,
            control: self.control(None),
            reduced: self.reduced_motion,
        };
        let glow = self.update_glow(&state);
        let parts = parts(&state, &look, glow, scale);
        let layout = self.layout.clone();
        let close = parts
            .close
            .child(probe(&layout, |layout, bounds| {
                layout.items.insert(CLOSE_KEY.to_owned(), bounds);
            }))
            .on_hover(cx.listener(|bar, hovered: &bool, window, cx| {
                if let Some(state) = &mut bar.update {
                    state.hover_close(*hovered);
                }
                bar.refresh_update_tip(window, cx);
                cx.notify();
            }))
            .on_click(cx.listener(|bar, _, _, cx| {
                // The cross does not open Updates: the click does not bubble up to the item.
                cx.stop_propagation();
                // Nothing to hide while an update runs: the cross only shows on a call.
                if let Some(state) = bar.update.as_ref().filter(|state| state.calls()) {
                    let (method, params) = state.shown.dismiss_command();
                    bar.send(method, params);
                }
            }));
        Some(
            parts
                .root
                .child(probe(&layout, |layout, bounds| {
                    layout.items.insert(KEY.to_owned(), bounds);
                }))
                .child(parts.glyph)
                .child(close)
                .on_hover(cx.listener(|bar, hovered: &bool, window, cx| {
                    if let Some(state) = &mut bar.update {
                        state.hover(*hovered, Instant::now());
                    }
                    bar.refresh_update_tip(window, cx);
                    cx.notify();
                }))
                .on_click(cx.listener(|bar, _, _, _| {
                    let (method, params) = crate::bar_update::open_command();
                    bar.send(method, params);
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|bar, event: &gpui::MouseDownEvent, window, cx| {
                        // The item has its own menu: the band behind it offers Carve.
                        cx.stop_propagation();
                        bar.update_menu(event.position, window, cx)
                    }),
                )
                .into_any_element(),
        )
    }

    /// Halo of the dot at this instant: neither under a full-screen application nor under reduced
    /// motion.
    fn update_glow(&self, state: &crate::bar_update::State) -> Option<f32> {
        if self.covered {
            return None;
        }
        state.glow(Instant::now(), self.reduced_motion)
    }

    /// Tooltip of the update item: that of the item or that of its cross, after the thumbnail delay
    /// the first time, immediately from one to the other. Outside hover, it closes. Another open
    /// popup (menu, notifications) stays in charge of the screen.
    fn refresh_update_tip(&mut self, window: &Window, cx: &mut Context<Self>) {
        use crate::bar_update::{CLOSE_KEY, KEY, TIP_OWNER, Tip};
        self.update_tip += 1;
        let generation = self.update_tip;
        let own = crate::popup::is_open_from(TIP_OWNER);
        let wanted = self
            .update
            .as_ref()
            .and_then(|state| state.tip().map(|tip| (tip, state.shown.clone())));
        let Some((tip, shown)) = wanted else {
            self.update_tip_shown = None;
            if own {
                crate::popup::request_close();
            }
            return;
        };
        if crate::popup::is_open() && !own {
            return;
        }
        let key = if tip == Tip::Dismiss { CLOSE_KEY } else { KEY };
        let anchor = self.tip_anchor(key, window.mouse_position().x, window, cx);
        let delay = if own {
            Duration::ZERO
        } else {
            crate::preview::DELAY
        };
        cx.spawn(async move |bar, cx| {
            Timer::after(delay).await;
            let still = bar
                .update(cx, |bar, _| {
                    let still = bar.update_tip == generation
                        && bar.update.as_ref().and_then(|state| state.tip()) == Some(tip)
                        && (!crate::popup::is_open() || crate::popup::is_open_from(TIP_OWNER));
                    if still {
                        let lines = shown.lines(tip);
                        bar.update_tip_shown = Some((anchor, tip, lines));
                    }
                    still
                })
                .unwrap_or(false);
            if still {
                let _ = cx.update(|cx| crate::bar_update::open_tip(cx, anchor, tip, &shown));
            }
        })
        .detach();
    }

    /// Right-click menu on the update item.
    fn update_menu(
        &mut self,
        position: gpui::Point<gpui::Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        const OWNER: &str = "bar-update-menu";
        let Some(state) = &self.update else {
            return;
        };
        let entries = state.shown.menu();
        // The menu replaces the tooltip: the pending one no longer opens.
        self.update_tip += 1;
        if crate::popup::is_open_from(OWNER) {
            return;
        }
        let anchor = window.bounds().origin + position;
        let screen = window
            .display(cx)
            .map(|display| display.bounds())
            .unwrap_or_else(|| window.bounds());
        let commands = crate::popup::link(self.surface.clone());
        cx.defer(move |cx| {
            crate::popup::open_menu(
                cx,
                OWNER.to_owned(),
                anchor,
                crate::args::Edge::Bottom,
                screen,
                entries,
                commands,
            )
        });
    }

    /// Menu of a module of the band: `Customize Clock`, `Remove Clock`, `Add a module`.
    fn module_menu(
        &mut self,
        segment: &'static str,
        zone: usize,
        index: usize,
        position: gpui::Point<gpui::Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        crate::preview::hide();
        self.hover += 1;
        crate::carve_menu::open_module(
            cx,
            crate::carve_menu::Kind::StatusBar,
            self.surface.as_ref(),
            &crate::carve_menu::ModuleAt::new(segment, zone, index),
            position,
            window,
            self.edge(),
            // A Bar's window is its band: nothing to leave out of the rectangle.
            0.,
            crate::popup::link(self.surface.clone()),
        );
    }

    /// The edge the Bar stands on.
    fn edge(&self) -> crate::args::Edge {
        if self.top {
            crate::args::Edge::Top
        } else {
            crate::args::Edge::Bottom
        }
    }

    /// Menu of the band behind the items, with the key of `customize_modifier` held: `Customize Top
    /// bar…`, `Add a module`. A right-click alone opens nothing.
    fn carve_menu(
        &mut self,
        position: gpui::Point<gpui::Pixels>,
        modifiers: &gpui::Modifiers,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        crate::preview::hide();
        self.hover += 1;
        crate::carve_menu::open(
            cx,
            crate::carve_menu::Kind::StatusBar,
            self.surface.as_ref(),
            position,
            modifiers,
            window,
            if self.top {
                crate::args::Edge::Top
            } else {
                crate::args::Edge::Bottom
            },
            // A Bar's window is its band: nothing to leave out of the rectangle.
            0.,
            crate::popup::link(self.surface.clone()),
        );
    }

    /// Wakes the Bar at each change of the finest configured clock cadence.
    fn start_clock(&mut self, cx: &mut Context<Self>) {
        if self.ticking {
            return;
        }
        self.ticking = true;
        let generation = self.clock;
        cx.spawn(async move |bar, cx| {
            loop {
                let Ok(Some(cadence)) = bar.update(cx, |bar, _| {
                    (bar.clock == generation).then(|| bar.cadence())
                }) else {
                    break;
                };
                // Aligned on the next second or minute, like `nextDelay`.
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default();
                let step = cadence.as_millis() as u64;
                let delay = step - (now.as_millis() as u64 % step) + 20;
                // Thread-pool timer: one wake-up where `gpui::Timer` costs the async-io thread two.
                cx.background_executor()
                    .timer(Duration::from_millis(delay))
                    .await;
                // Under a full-screen application, the time waits for it to close before redrawing.
                let redraw = |bar: &mut Self, cx: &mut Context<Self>| {
                    if !bar.covered {
                        cx.notify();
                    }
                };
                if bar.update(cx, redraw).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn cadence(&self) -> Duration {
        self.zones
            .iter()
            .flatten()
            .filter_map(|module| match module {
                Module::DateTime { blocks, .. } => Some(crate::datetime::cadence(blocks)),
                _ => None,
            })
            .min()
            .unwrap_or(Duration::from_secs(60))
    }

    fn send(&self, method: &'static str, params: Value) {
        let _ = self.commands.send(Command::notify(method, params));
    }

    fn tray_image(&mut self, url: &str, side: u32) -> Option<Arc<gpui::Image>> {
        self.icon_image(url, side, IconUse::Plain, IconContrast::Auto)
    }

    /// The icon of application `key` was clicked to launch: it lights up now, and fades again
    /// by itself if no window shows within [`crate::icon_idle::LIT_FOR`].
    pub(crate) fn light(&mut self, key: &str, cx: &mut Context<Self>) {
        self.lit.light(key, Instant::now());
        cx.notify();
        self.wake_lit(cx);
    }

    /// Forgets the launches whose window showed, or that waited for too long.
    fn settle_lit(&mut self, now: Instant) {
        let windows = &self.windows;
        self.lit.settle(
            |key| windows.iter().any(|window| window.app_key == key),
            now,
        );
    }

    /// Wakes the Bar up when the first lit icon times out, so that it fades again without waiting
    /// for the next repaint.
    fn wake_lit(&mut self, cx: &mut Context<Self>) {
        if self.lit_wake {
            return;
        }
        let Some(due) = self.lit.next_expiry(Instant::now()) else {
            return;
        };
        self.lit_wake = true;
        cx.spawn(async move |bar, cx| {
            // Thread-pool timer: one wake-up where `gpui::Timer` costs the async-io thread two.
            cx.background_executor().timer(due).await;
            let _ = bar.update(cx, |bar, cx| {
                bar.lit_wake = false;
                bar.settle_lit(Instant::now());
                cx.notify();
                bar.wake_lit(cx);
            });
        })
        .detach();
    }

    /// Application image of the Bar, under its color treatment when active and the contrast chosen
    /// for the application, on the ground of the band or of its chip.
    fn application_image(
        &mut self,
        url: &str,
        side: u32,
        contrast: IconContrast,
    ) -> Option<Arc<gpui::Image>> {
        self.icon_image(url, side, IconUse::Band, contrast)
    }

    /// Image of an application in a Flyout of the Bar (the overflow grid): the same treatment and
    /// choice, redrawn for the ground of the popup, which is not the band's.
    fn flyout_image(
        &mut self,
        url: &str,
        side: u32,
        contrast: IconContrast,
    ) -> Option<Arc<gpui::Image>> {
        self.icon_image(url, side, IconUse::Flyout, contrast)
    }

    /// What the previews of the contrast menu of an application of this Bar are drawn for, once
    /// its style is known.
    pub(crate) fn preview_ground(&self) -> Option<crate::dock::PreviewGround> {
        Some(crate::dock::PreviewGround {
            filter: self.icon_filter,
            ground: self.icon_ground?,
        })
    }

    /// The directory of the icon cache this Bar reads.
    pub(crate) fn icons_dir(&self) -> &std::path::Path {
        &self.icons
    }

    /// The contrast chosen for the application `key`.
    fn contrast_of(&self, key: &str) -> IconContrast {
        self.icon_contrast.get(key).copied().unwrap_or_default()
    }

    fn icon_image(
        &mut self,
        url: &str,
        side: u32,
        used: IconUse,
        contrast: IconContrast,
    ) -> Option<Arc<gpui::Image>> {
        let contrast = if used == IconUse::Plain {
            IconContrast::Auto
        } else {
            contrast
        };
        let key = (url.to_owned(), side, used, contrast);
        if let Some(image) = self.loaded.get(&key) {
            return image.clone();
        }
        let filter = match (used, self.icon_ground) {
            (IconUse::Plain, _) | (_, None) => None,
            (IconUse::Band, Some(ground)) => {
                crate::icon_filter::IconFilter::for_choice(self.icon_filter, contrast, ground)
            }
            (IconUse::Flyout, Some(_)) => crate::icon_filter::IconFilter::for_choice(
                self.icon_filter,
                contrast,
                crate::popup_theme::icon_ground(),
            ),
            (IconUse::Window, _) => self.window_ground.and_then(|ground| {
                crate::icon_filter::IconFilter::for_choice(self.window_filter, contrast, ground)
            }),
        };
        let image = crate::dock::load_icon(&self.icons, url, side, filter.as_ref());
        if image.is_some() {
            self.loaded.insert(key, image.clone());
        }
        image
    }

    fn chip(
        &self,
        id: impl Into<SharedString>,
        kind: ChipKind,
        label: &str,
        value: String,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id.into())
            .flex()
            .items_center()
            .gap_1()
            .map(|chip| self.control(Some(kind)).apply(chip))
            .child(
                div()
                    .text_color(crate::dock_theme::color(self.theme.label))
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(label.to_owned()),
            )
            .child(div().font_weight(FontWeight::SEMIBOLD).child(value))
    }

    /// Brand colors of the glyphs, taken from the Bar's theme.
    fn palette(&self) -> crate::glyphs::Palette {
        crate::glyphs::Palette {
            primary: self.theme.accent,
            strong: self.theme.text,
            ..Default::default()
        }
    }

    /// Chip of a resource or volume module (`resourceChip`): label or icon head, then percentage,
    /// vertical gauge, radial gauge or history curve of `topic`. `percent` absent: empty
    /// gauge.
    #[allow(clippy::too_many_arguments)]
    fn gauge_chip(
        &self,
        id: String,
        topic: &str,
        label: &str,
        icon: Option<Arc<gpui::Image>>,
        gauge: Gauge,
        percent: Option<i64>,
        text: String,
        dimmed: bool,
        scale: f32,
    ) -> gpui::Stateful<gpui::Div> {
        let fg = if dimmed {
            self.theme.muted
        } else {
            self.theme.text
        };
        let color = crate::dock_theme::color(fg);
        let track = gpui::Rgba {
            a: color.a * 0.22,
            ..color
        };
        let fraction = percent.unwrap_or(0).clamp(0, 100) as f32 / 100.;
        let leading = match (gauge.icon, icon) {
            (true, Some(icon)) => self.windy(img(icon).flex_none().size(px(RESOURCE_ICON))),
            _ => div()
                .text_color(crate::dock_theme::color(self.theme.label))
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(label.to_owned())
                .into_any_element(),
        };
        let value = match gauge.display {
            ValueDisplay::Percentage | ValueDisplay::Rate => div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color)
                .child(text)
                .into_any_element(),
            ValueDisplay::Vertical => div()
                .flex_none()
                .w(px(6.))
                .h(px(20.))
                .rounded_full()
                .bg(track)
                .flex()
                .flex_col()
                .justify_end()
                .overflow_hidden()
                .child(
                    div()
                        .w_full()
                        .h(gpui::relative(fraction))
                        .rounded_full()
                        .bg(color),
                )
                .into_any_element(),
            ValueDisplay::Radial => img(crate::glyphs::radial_gauge(
                (fraction * 100.).round() as u8,
                fg,
                GAUGE,
                scale,
            ))
            .flex_none()
            .size(px(GAUGE))
            .into_any_element(),
            ValueDisplay::Graph => {
                let samples = self.history.samples(topic);
                let top = crate::module_flyout::module_of(topic).map_or(100., |module| {
                    crate::module_flyout::ceiling(module, &samples)
                });
                let area = gpui::Rgba {
                    a: color.a * 0.18,
                    ..color
                };
                crate::module_flyout::curve(samples, top, area, color)
                    .flex_none()
                    .w(px(GRAPH_WIDTH))
                    .h(px(GAUGE))
                    .into_any_element()
            }
        };
        div()
            .id(SharedString::from(id))
            .flex()
            .items_center()
            .gap(px(6.))
            .map(|chip| self.control(Some(ChipKind::of_resource(topic))).apply(chip))
            .child(leading)
            .child(value)
    }

    /// Network chip: the live glyph (or `NET`), then the rate, a percentage, a gauge or a
    /// state word; its tooltip names the connection.
    fn net_chip(
        &mut self,
        id: String,
        gauge: Gauge,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        use crate::bar_net::{Leading, Look, TIP_OWNER, Value};
        let condition = self.net.condition();
        let now = Instant::now();
        let (warned, wait) = self.net.warned(now);
        // A frame at the end of the delay: the dot shows without waiting for the next event.
        if let Some(wait) = wait.filter(|_| !self.net.wake_pending) {
            self.net.wake_pending = true;
            cx.spawn(async move |bar, cx| {
                Timer::after(wait).await;
                let _ = bar.update(cx, |bar, cx| {
                    bar.net.wake_pending = false;
                    cx.notify();
                });
            })
            .detach();
        }
        // The open tooltip follows the connection.
        if let Some((anchor, shown)) = self.net.tip_shown.clone()
            && crate::popup::is_open_from(TIP_OWNER)
            && let Some(tip) = self.net.tip(now)
            && tip != shown
        {
            self.net.tip_shown = Some((anchor, tip.clone()));
            let warn = self.theme.badge;
            cx.defer(move |cx| crate::bar_net::open_tip(cx, anchor, tip, warn));
        }
        let muted = crate::bar_net::muted(condition);
        let fg = if muted {
            self.theme.muted
        } else {
            self.theme.text
        };
        // `--warn` through the notification badge colour (`palette.semantic.notification`, the
        // alert), the one warning colour the Bar's Theme carries today.
        let warn = warned.then_some(self.theme.badge);
        // The Theme's icon color replaces the ink of the glyph in every state; the dot keeps `warn`.
        let glyph_ink = self.theme.icon_inks.ink(ChipKind::Net, fg);
        let icon = gauge.icon.then(|| {
            crate::glyphs::network_with(
                self.net.glyph(),
                self.theme.icons.net,
                self.theme.icons.free.net,
                glyph_ink,
                warn,
                RESOURCE_ICON,
                scale,
            )
        });
        let status = self.net.status.clone();
        let chip = match gauge.display {
            ValueDisplay::Radial | ValueDisplay::Vertical | ValueDisplay::Graph => {
                let percent = status
                    .as_ref()
                    .filter(|_| !muted)
                    .map(|status| status.pct.clamp(0, 100));
                self.gauge_chip(
                    id.clone(),
                    "net",
                    "NET",
                    icon,
                    gauge,
                    percent,
                    String::new(),
                    muted,
                    scale,
                )
            }
            ValueDisplay::Percentage | ValueDisplay::Rate => {
                let word = crate::bar_net::value_word(condition, warned, gauge.icon);
                let value = match (word, &status) {
                    (Some(word), _) => Value::Word {
                        word,
                        dot: condition.warns(),
                    },
                    (None, None) => Value::Pending,
                    (None, Some(status)) if gauge.display == ValueDisplay::Rate => {
                        let (arrow, rate) = crate::bar_net::rate(status);
                        Value::Rate(arrow, rate)
                    }
                    (None, Some(status)) => Value::Text(format!("{}%", status.pct.clamp(0, 100))),
                };
                let look = Look {
                    text: self.theme.text,
                    muted: self.theme.muted,
                    label: self.theme.label,
                    warn: self.theme.badge,
                    control: self.control(Some(ChipKind::Net)),
                    icon: RESOURCE_ICON,
                };
                let leading = icon.map_or(Leading::Label, Leading::Glyph);
                crate::bar_net::chip(id.clone(), &look, leading, value)
            }
        };
        let layout = self.layout.clone();
        let key = id.clone();
        let chip = chip
            .child(probe(&layout, move |layout, bounds| {
                layout.items.insert(key.clone(), bounds);
            }))
            .on_hover(cx.listener({
                let id = id.clone();
                move |bar, hovered: &bool, window, cx| {
                    bar.refresh_net_tip(&id, *hovered, window, cx)
                }
            }));
        // The NET Flyout, or Quick Settings with `click = "tool"`.
        let direct = ("system.quick_settings", json!({}));
        self.module_click(chip, &id, "net", false, direct, cx)
            .into_any_element()
    }

    /// Tooltip of the network chip, after the delay of the Bar's tooltips; closed off hover. Never
    /// over another popup: the NET Flyout says more, in the same place.
    fn refresh_net_tip(
        &mut self,
        key: &str,
        hovered: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        use crate::bar_net::TIP_OWNER;
        self.net.tip_generation += 1;
        let generation = self.net.tip_generation;
        let own = crate::popup::is_open_from(TIP_OWNER);
        if !hovered || self.net.tip(Instant::now()).is_none() {
            self.net.tip_shown = None;
            if own {
                crate::popup::request_close();
            }
            return;
        }
        if crate::popup::is_open() && !own {
            return;
        }
        let anchor = self.tip_anchor(key, window.mouse_position().x, window, cx);
        let warn = self.theme.badge;
        cx.spawn(async move |bar, cx| {
            Timer::after(crate::preview::DELAY).await;
            let tip = bar
                .update(cx, |bar, _| {
                    let still = bar.net.tip_generation == generation
                        && (!crate::popup::is_open() || crate::popup::is_open_from(TIP_OWNER));
                    let tip = still.then(|| bar.net.tip(Instant::now())).flatten();
                    if let Some(tip) = &tip {
                        bar.net.tip_shown = Some((anchor, tip.clone()));
                    }
                    tip
                })
                .ok()
                .flatten();
            if let Some(tip) = tip {
                let _ = cx.update(|cx| crate::bar_net::open_tip(cx, anchor, tip, warn));
            }
        })
        .detach();
    }

    /// 26 px button of an icon (Start, system menu): `face` is what the Theme made of it.
    fn glyph_button(
        &self,
        id: String,
        kind: ChipKind,
        face: crate::bar_theme::Face,
        scale: f32,
    ) -> gpui::Stateful<gpui::Div> {
        let hover = crate::dock_theme::color(self.theme.common.hover);
        // The colour of the module's icon, if the Theme sets one.
        let (palette, ink) = self
            .theme
            .icon_inks
            .paint(kind, self.palette(), self.theme.text);
        div()
            .id(SharedString::from(id))
            .flex_none()
            .map(
                |button| match self.pill_height.filter(|_| self.theme.chip(kind).enabled) {
                    // In a chip, the button is the whole inside of the chip.
                    Some(_) => self.control(Some(kind)).apply(button.flex().items_center()),
                    None => button
                        .size(px(26.))
                        .p(px(4.))
                        .rounded(px(self.theme.control_radius))
                        .when(!crate::pick::active(), |element| {
                            element.hover(move |style| style.bg(hover))
                        }),
                },
            )
            .child(
                self.windy(
                    img(crate::glyphs::face(face, palette, ink, 18., scale))
                        .size(px(18.))
                        .when(face.is_tile(), |glyph| glyph.rounded(px(3.6))),
                ),
            )
    }

    fn module(
        &mut self,
        id: String,
        module: &Module,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        Some(match module {
            Module::Brand {
                text,
                gloofy,
                left,
                right,
            } => {
                // `.brand`: gloofy monogram 26 × 14, then the optional label.
                let options = *gloofy;
                let (left, right) = (*left, *right);
                let mark = self.gloofy_mark(&id, options, scale, cx);
                let hovered_id = id.clone();
                // With a click, a control like the others: it lights up under the hand.
                let hovers = module.reaction().hovers();
                div()
                    .id(SharedString::from(id))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(small_text(self.theme.text_sizes.of(ChipKind::Brand))))
                    .map(|brand| {
                        if hovers {
                            self.control(Some(ChipKind::Brand)).apply(brand)
                        } else {
                            brand.px_1().min_h(px(20.))
                        }
                    })
                    .child(mark)
                    // `pointerenter`: Gloofy wink outside `still`, and hover pose.
                    .on_hover(cx.listener(move |bar, hovered: &bool, _, cx| {
                        crate::gloofy::hover(bar, &hovered_id, options, *hovered);
                        cx.notify();
                    }))
                    .when(!text.is_empty(), |brand| {
                        brand.child(
                            div()
                                .text_color(crate::dock_theme::color(self.theme.muted))
                                .whitespace_nowrap()
                                .child(text.clone()),
                        )
                    })
                    .map(|brand| match left {
                        GloofyClick::None => brand,
                        // On the press, like the menus of the Bar: see `StartClick::sends`.
                        left if left.on_press() => brand.on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |bar, _, _, _| {
                                left.run(|method, params| bar.send(method, params))
                            }),
                        ),
                        left => brand.on_click(cx.listener(move |bar, _, _, _| {
                            left.run(|method, params| bar.send(method, params))
                        })),
                    })
                    // Without an action the right click is not taken: it reaches the menu of the
                    // band.
                    .when(right != GloofyClick::None, |brand| {
                        brand.on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |bar, _, _, cx| {
                                cx.stop_propagation();
                                right.run(|method, params| bar.send(method, params))
                            }),
                        )
                    })
                    .into_any_element()
            }
            Module::DateTime {
                blocks,
                calendar,
                timer,
            } => {
                use crate::calendar::Click;
                let segment = self.timer_segment(timer, scale);
                // The optional icon before the text: the glyphs' color and size, the
                // Theme's gap.
                let icon = self.theme.icons.free.datetime.and_then(|key| {
                    let ink = self
                        .theme
                        .icon_inks
                        .ink(ChipKind::DateTime, self.theme.muted);
                    crate::glyphs::free(key, ink, RESOURCE_ICON, scale)
                });
                let clock = div()
                    .id(SharedString::from(id.clone()))
                    .px_2()
                    .font_weight(FontWeight::SEMIBOLD)
                    .when_some(icon, |clock, icon| {
                        clock.flex().items_center().child(
                            div()
                                .flex_none()
                                .mr(px(self.theme.datetime_icon_gap))
                                .child(self.windy(img(icon).size(px(RESOURCE_ICON)))),
                        )
                    })
                    .child(crate::datetime::format(blocks, &crate::datetime::now()))
                    // After the clock, while something counts or calls.
                    .when_some(segment, |clock, segment| {
                        clock.flex().items_center().gap(px(6.)).child(segment)
                    });
                if !module.reaction().clickable() {
                    return Some(clock.into_any_element());
                }
                // A chip like the others: it lights up under the hand.
                let clock = self
                    .control(Some(ChipKind::DateTime))
                    .apply(clock.flex().items_center());
                if calendar.click == Click::Tool {
                    return Some(
                        clock
                            .on_click(cx.listener(|bar, _, _, _| {
                                bar.send(loof_ipc::system::method::DATETIME_SETTINGS, json!({}))
                            }))
                            .into_any_element(),
                    );
                }
                let options = *calendar;
                let timer_options = timer.clone();
                let show_time = !crate::datetime::shows_time(blocks);
                let key = id.clone();
                let probe_key = key.clone();
                clock
                    .relative()
                    .child(probe(&self.layout, move |layout, bounds| {
                        layout.items.insert(probe_key.clone(), bounds);
                    }))
                    // On the press, like the Bar's other popups: a second press closes it.
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |bar, event: &gpui::MouseDownEvent, window, cx| {
                            // A press on a chip that calls answers the call and nothing else.
                            if bar.timer.as_ref().is_some_and(|timer| timer.calls()) {
                                bar.acknowledge_timer();
                                return;
                            }
                            let owner = format!("calendar:{}:{key}", bar.surface);
                            if crate::popup::is_open_from(&owner) {
                                return;
                            }
                            let parts = crate::calendar::Parts {
                                owner,
                                anchor: bar.button_anchor(&key, event.position.x, window, cx),
                                // The Bar's own link: the commands of the timer are the Bar's
                                // (`module.datetime.*`, which a popup connection may not send),
                                // and so is the opening of the Windows settings.
                                commands: bar.commands.clone(),
                                options,
                                show_time,
                                timer: Some(crate::calendar::TimerLink {
                                    bar: cx.entity().downgrade(),
                                    options: timer_options.clone(),
                                }),
                            };
                            cx.defer(move |cx| crate::calendar::open(cx, parts));
                        }),
                    )
                    .into_any_element()
            }
            Module::Label(text) => div().px_1().child(text.clone()).into_any_element(),
            Module::Spacer(width) => div().w(px(*width)).into_any_element(),
            Module::Separator => {
                crate::dock_theme::rule(&self.theme.separator, false).into_any_element()
            }
            Module::Resource {
                topic: "net",
                gauge,
                ..
            } => self.net_chip(id, *gauge, scale, cx),
            Module::Resource {
                label,
                topic,
                gauge,
            } => {
                let value = self.values.get(*topic);
                let text = resource_text(topic, value)?;
                let offline = text == "offline";
                let manager = if gauge.resource_monitor {
                    "resource_monitor"
                } else {
                    "task_manager"
                };
                let (method, params) = match *topic {
                    "cpu" | "ram" => ("system.task_manager", json!({ "manager": manager })),
                    "disk" => ("system.storage_settings", json!({})),
                    _ => ("system.quick_settings", json!({})),
                };
                let ink = self
                    .theme
                    .icon_inks
                    .ink(ChipKind::of_resource(topic), self.theme.muted);
                let icon = gauge
                    .icon
                    .then(|| {
                        // A free icon draws the module in every state, whatever its pack.
                        self.theme
                            .icons
                            .free
                            .of_topic(topic)
                            .and_then(|key| crate::glyphs::free(key, ink, RESOURCE_ICON, scale))
                            .or_else(|| {
                                crate::glyphs::resource(
                                    topic,
                                    self.theme.icons.of_topic(topic),
                                    ink,
                                    RESOURCE_ICON,
                                    scale,
                                )
                            })
                    })
                    .flatten();
                let percent = (!offline).then(|| percent(value)).flatten();
                let chip = self.gauge_chip(
                    id.clone(),
                    topic,
                    label,
                    icon,
                    *gauge,
                    percent,
                    text,
                    offline,
                    scale,
                );
                let monitor = gauge.resource_monitor;
                self.module_click(chip, &id, topic, monitor, (method, params), cx)
                    .into_any_element()
            }
            Module::Battery => {
                let text = resource_text("bat", self.values.get("bat"))?;
                self.chip(id, ChipKind::Bat, "BAT", text)
                    .on_click(
                        cx.listener(|bar, _, _, _| bar.send("system.battery_settings", json!({}))),
                    )
                    .into_any_element()
            }
            Module::Volume(gauge) => {
                let value = self.values.get("vol");
                let text = resource_text("vol", value)?;
                let muted = value
                    .and_then(|value| value.get("muted"))
                    .and_then(Value::as_bool)
                    == Some(true);
                let ink = self.theme.icon_inks.ink(ChipKind::Vol, self.theme.muted);
                let icon = gauge.icon.then(|| {
                    self.theme
                        .icons
                        .free
                        .vol
                        .and_then(|key| crate::glyphs::free(key, ink, RESOURCE_ICON, scale))
                        .unwrap_or_else(|| {
                            crate::glyphs::volume(
                                crate::glyphs::Speaker::of(muted, percent(value)),
                                self.theme.icons.vol,
                                ink,
                                RESOURCE_ICON,
                                scale,
                            )
                        })
                });
                // Muted: empty gauge, like `--volume-percent: 0`.
                let percent = if muted { Some(0) } else { percent(value) };
                let chip = self.gauge_chip(
                    id.clone(),
                    "vol",
                    "VOL",
                    icon,
                    *gauge,
                    percent,
                    text,
                    false,
                    scale,
                );
                let direct = ("system.quick_settings", json!({}));
                self.module_click(chip, &id, "vol", false, direct, cx)
                    // Wheel: one volume step per notch of 120, five at most per event.
                    .on_scroll_wheel(cx.listener(|bar, event: &gpui::ScrollWheelEvent, _, _| {
                        let delta = match event.delta {
                            gpui::ScrollDelta::Lines(lines) => f32::from(px(lines.y * 40.)),
                            gpui::ScrollDelta::Pixels(pixels) => f32::from(pixels.y),
                        };
                        let (steps, rest) = wheel_steps(bar.wheel + delta);
                        bar.wheel = rest;
                        // Wheel up (positive delta in GPUI): louder volume.
                        let method = if steps > 0 {
                            "system.volume_up"
                        } else {
                            "system.volume_down"
                        };
                        for _ in 0..steps.unsigned_abs() {
                            bar.send(method, json!({}));
                        }
                    }))
                    .into_any_element()
            }
            Module::Notifications { surface, align } => {
                let (kind, align) = (*surface, *align);
                let (access, rows) = self.notification_rows(scale);
                let count = rows.len();
                // `.notif-bell` 14 px, faded without notification or without access, and its badge.
                let granted = access == loof_ipc::notifications::AccessStatus::Granted;
                let opacity = if !granted {
                    0.4
                } else if count == 0 {
                    0.5
                } else {
                    1.
                };
                let unread = granted && count > 0;
                let badge = unread.then(|| {
                    div()
                        .absolute()
                        .top(px(-5.))
                        .right(px(-7.))
                        .min_w(px(14.))
                        .h(px(14.))
                        .px(px(3.))
                        .rounded_full()
                        .bg(crate::dock_theme::color(self.theme.badge))
                        .text_color(crate::dock_theme::color(self.theme.badge_text))
                        .text_size(px(9.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(if count > 99 {
                            "99+".to_owned()
                        } else {
                            count.to_string()
                        })
                });
                let key = id.clone();
                let probe_key = key.clone();
                let bell_ink = self
                    .theme
                    .icon_inks
                    .ink(ChipKind::Notifications, self.theme.text);
                div()
                    .id(SharedString::from(id))
                    .relative()
                    .flex()
                    .items_center()
                    .map(|bell| self.control(Some(ChipKind::Notifications)).apply(bell))
                    .child(probe(&self.layout, move |layout, bounds| {
                        layout.items.insert(probe_key.clone(), bounds);
                    }))
                    .child(
                        div()
                            .relative()
                            .flex_none()
                            .size(px(NOTIFICATION_BELL))
                            .child(
                                self.windy(
                                    img(self
                                        .theme
                                        .icons
                                        .free
                                        .notifications
                                        .and_then(|key| {
                                            crate::glyphs::free(
                                                key,
                                                bell_ink,
                                                NOTIFICATION_BELL,
                                                scale,
                                            )
                                        })
                                        .unwrap_or_else(|| {
                                            crate::glyphs::bell(
                                                unread,
                                                self.theme.icons.notifications,
                                                bell_ink,
                                                NOTIFICATION_BELL,
                                                scale,
                                            )
                                        }))
                                    .size(px(NOTIFICATION_BELL))
                                    .opacity(opacity),
                                ),
                            )
                            .children(badge),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |bar, event: &gpui::MouseDownEvent, window, cx| {
                            if crate::popup::is_open_from("notifications") {
                                return;
                            }
                            let anchor = bar.button_anchor(&key, event.position.x, window, cx);
                            let commands = crate::popup::link(bar.surface.clone());
                            let rows = rows.clone();
                            let dismissed = bar.dismissed.clone();
                            let owner = cx.entity().downgrade();
                            cx.defer(move |cx| {
                                open_notifications(
                                    cx,
                                    "notifications".into(),
                                    anchor,
                                    kind,
                                    align,
                                    PanelParts {
                                        access,
                                        rows,
                                        commands,
                                        dismissed,
                                        owner,
                                    },
                                )
                            });
                        }),
                    )
                    .into_any_element()
            }
            Module::Systray(options) => {
                let metrics = self.tray_metrics();
                crate::systray::render(
                    self,
                    |bar| &mut bar.tray,
                    *options,
                    metrics,
                    scale,
                    std::time::Instant::now(),
                    cx,
                )
            }
            Module::Start { click } => {
                let click = *click;
                let face = self.theme.icons.buttons.start_face();
                let button = self.glyph_button(id, ChipKind::Start, face, scale);
                match click {
                    StartClick::StartMenu => button
                        .on_click(
                            cx.listener(move |bar, _, _, _| bar.send(click.method(), json!({}))),
                        )
                        .into_any_element(),
                    // On the press, like the menus of the Bar: see `StartClick::sends`.
                    StartClick::Launcher => button
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |bar, _, _, _| {
                                if click.sends() {
                                    bar.send(click.method(), json!({}));
                                }
                            }),
                        )
                        .into_any_element(),
                }
            }
            Module::SystemMenu(options) => {
                let options = options.clone();
                let key = id.clone();
                let layout = self.layout.clone();
                let probe_key = key.clone();
                let (buttons, inks) = (self.theme.icons.buttons, self.theme.icon_inks);
                let face = buttons.system_menu_face();
                self.glyph_button(id, ChipKind::SystemMenu, face, scale)
                    .relative()
                    .child(probe(&layout, move |layout, bounds| {
                        layout.items.insert(probe_key.clone(), bounds);
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |bar, event: &gpui::MouseDownEvent, window, cx| {
                            if crate::popup::is_open_from("system-menu") {
                                return;
                            }
                            // Anchored on the button, not on the pointer, like `requestPopup`.
                            let anchor = bar.button_anchor(&key, event.position.x, window, cx);
                            let commands = crate::popup::link(bar.surface.clone());
                            let options = options.clone();
                            cx.defer(move |cx| {
                                crate::system_menu::open(
                                    cx,
                                    "system-menu".into(),
                                    &options,
                                    buttons,
                                    inks,
                                    anchor,
                                    commands,
                                )
                            });
                        }),
                    )
                    .into_any_element()
            }
            Module::ActiveWindow {
                show_icon,
                controls,
                max_length,
                ellipsis,
                monitor_exclusive,
            } => {
                let window = active_window(
                    self.values.get(loof_ipc::dock::TOPIC_WINDOWS),
                    *monitor_exclusive,
                )?;
                let side = (ACTIVE_WINDOW_ICON * scale).round().max(1.) as u32;
                let icon = if *show_icon {
                    let contrast = self.contrast_of(&window.app_key);
                    window
                        .icon
                        .as_deref()
                        .and_then(|url| self.icon_image(url, side, IconUse::Window, contrast))
                } else {
                    None
                };
                let color = crate::dock_theme::color(self.theme.text);
                let hover = crate::dock_theme::color(self.theme.common.hover);
                let target = window.id;
                let buttons = controls.iter().map(|&control| {
                    let method = ACTIVE_WINDOW_CONTROLS
                        .iter()
                        .find(|(known, _)| *known == control)
                        .map_or(loof_ipc::dock::method::CLOSE, |(_, method)| *method);
                    div()
                        .id(SharedString::from(format!("active-window-{control}")))
                        .flex_none()
                        .size(px(22.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(self.theme.control_radius))
                        .when(!crate::pick::active(), |element| {
                            element.hover(move |style| style.bg(hover))
                        })
                        .child(window_control_glyph(control, window.maximized, color))
                        .on_click(cx.listener(move |bar, _, _, _| {
                            bar.send(method, json!({ "id": target }))
                        }))
                });
                div()
                    .id(SharedString::from(id))
                    .min_w_0()
                    .max_w(px(ACTIVE_WINDOW_MAX_WIDTH))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px_1()
                    .text_size(px(small_text(
                        self.theme.text_sizes.of(ChipKind::ActiveWindow),
                    )))
                    .text_color(color)
                    .children(
                        icon.map(|icon| {
                            self.windy(img(icon).flex_none().size(px(ACTIVE_WINDOW_ICON)))
                        }),
                    )
                    .child(div().min_w_0().truncate().child(shorten(
                        &window.title,
                        *max_length,
                        ellipsis,
                    )))
                    .when(!controls.is_empty(), |module| {
                        module.child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(2.))
                                .children(buttons),
                        )
                    })
                    .into_any_element()
            }
            Module::Applications(options) => return self.applications(id, *options, scale, cx),
            Module::Extra(kind, options) => {
                return self.extra_module(*kind, options, id, scale, cx);
            }
            Module::Unsupported(_) => return None,
        })
    }

    /// `applications` module: one icon per application, the focused one highlighted; those that do
    /// not fit go into the menu of the overflow button.
    fn applications(
        &mut self,
        id: String,
        options: crate::bar_applications::Options,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        use crate::bar_applications::{list, visible};
        let mut groups = list(
            self.recency.groups(&self.windows, options.all),
            &self.pins,
            options.show,
        );
        for group in &mut groups {
            group.contrast = self.contrast_of(&group.key);
        }
        let fit = self.fits.get(&id).copied().unwrap_or(usize::MAX);
        let shown = visible(groups.len(), options.max_visible, fit);
        let wanted = visible(groups.len(), options.max_visible, usize::MAX);
        self.frame_fits.push((id.clone(), shown, wanted));
        let icon = self.theme.applications.icon;
        let side = (icon * scale).round().max(1.) as u32;
        let fg = crate::dock_theme::color(self.theme.text);
        let now = Instant::now();
        let idle = self.theme.applications.idle_opacity;
        // The fade of the icon of a pinned application without a window: nothing is computed
        // while the Theme leaves it at 1.
        let dim = |bar: &Self, group: &crate::bar_applications::Group| {
            if idle >= 1. {
                return 1.;
            }
            crate::icon_idle::opacity(
                idle,
                crate::icon_idle::Presence {
                    application: true,
                    pinned: group.pinned,
                    window: !group.ids.is_empty(),
                    // A window the scope of the list leaves out is on another screen.
                    window_elsewhere: bar.windows.iter().any(|window| window.app_key == group.key),
                    launching: bar.lit.is_lit(&group.key, now),
                },
            )
        };
        let mut items = Vec::with_capacity(shown);
        for group in groups.iter().take(shown) {
            let image = group
                .icon
                .as_deref()
                .and_then(|url| self.application_image(url, side, group.contrast));
            let preview = options
                .preview
                .then_some((options.layout, options.thumbnails));
            let faded = dim(self, group);
            items.push(self.application(
                &id,
                group,
                image,
                preview,
                options.allows_pin(),
                fg,
                faded,
                cx,
            ));
        }
        let hidden: Vec<crate::bar_applications::Group> = groups[shown..].to_vec();
        let cells: Vec<OverflowCell> = hidden
            .iter()
            .map(|group| OverflowCell {
                title: group.title.clone(),
                click: group.grid_click(),
                focused: group.focused.is_some(),
                dim: dim(self, group),
                // What lights it up when a click launches it.
                launch: (idle < 1. && group.grid_click().0 == loof_ipc::dock::method::LAUNCH)
                    .then(|| group.key.clone()),
                // The same treatment and choice as in the Bar itself, redrawn for the ground
                // of the Flyout the grid lies on.
                image: group
                    .icon
                    .as_deref()
                    .and_then(|url| self.flyout_image(url, side, group.contrast)),
            })
            .collect();
        let hover = crate::dock_theme::color(self.theme.common.hover);
        let overflow = (!hidden.is_empty()).then(|| {
            let owner = format!("bar-applications:{}:{id}", self.surface);
            let key = format!("{id}-overflow");
            let probe_key = key.clone();
            div()
                .id(SharedString::from(format!("{id}-overflow")))
                .relative()
                .child(probe(&self.layout, move |layout, bounds| {
                    layout.items.insert(probe_key.clone(), bounds);
                }))
                .flex_none()
                .size(px(icon + 8.))
                .p(px(4.))
                .rounded(px(self.theme.control_radius))
                .when(!crate::pick::active(), |element| {
                    element.hover(move |style| style.bg(hover))
                })
                .child(img(crate::glyphs::overflow(self.theme.muted, icon, scale)).size(px(icon)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |bar, event: &gpui::MouseDownEvent, window, cx| {
                        if crate::popup::is_open_from(&owner) {
                            return;
                        }
                        let anchor = bar.button_anchor(&key, event.position.x, window, cx);
                        let commands = crate::popup::link(bar.surface.clone());
                        let (owner, cells) = (owner.clone(), cells.clone());
                        let (icon, gap) = (bar.theme.applications.icon, bar.theme.applications.gap);
                        let this = cx.entity().downgrade();
                        cx.defer(move |cx| {
                            open_overflow(cx, owner, anchor, cells, icon, gap, commands, this)
                        });
                    }),
                )
        });
        if items.is_empty() && overflow.is_none() {
            return None;
        }
        Some(
            div()
                .id(SharedString::from(id))
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(self.theme.applications.gap))
                .children(items)
                .children(overflow)
                .into_any_element(),
        )
    }

    /// An application: click to focus it or to minimize the focused one (launch it if it is pinned
    /// without a window), middle click to close its main window, right click for its menu,
    /// thumbnails on hover.
    #[allow(clippy::too_many_arguments)]
    fn application(
        &self,
        module: &str,
        group: &crate::bar_applications::Group,
        image: Option<Arc<gpui::Image>>,
        // Previews on hover, in their layout, with or without live thumbnails.
        preview: Option<(crate::preview::Layout, bool)>,
        // The menu offers to pin (not in a list of open applications only).
        allow_pin: bool,
        fg: gpui::Rgba,
        // Opacity of the whole item while the application is idle (1 otherwise); it lights up on
        // hover.
        dim: f32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        use loof_ipc::dock::method;
        let icon = self.theme.applications.icon;
        let key = group.key.clone();
        let launch_key = key.clone();
        let focused = group.focused;
        let primary = group.primary;
        let ids = group.ids.clone();
        // Without a window, nothing to hover: no thumbnails.
        let preview = preview.filter(|_| !ids.is_empty());
        let entry = group.entry();
        let click = crate::dock::click_commands(&entry);
        let layout = self.layout.clone();
        let probe_key = key.clone();
        let icon_key = key.clone();
        let probe_ids = ids.clone();
        let hover = crate::dock_theme::color(self.theme.common.hover);
        let title = group.title.clone();
        let preview_image = image.clone();
        div()
            .id(SharedString::from(format!("{module}-{key}")))
            .relative()
            .flex_none()
            .size(px(icon + 8.))
            .p(px(4.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(self.theme.control_radius))
            .text_color(if focused.is_some() {
                fg
            } else {
                crate::dock_theme::color(self.theme.muted)
            })
            .when(focused.is_some(), |item| item.bg(hover))
            .when(!crate::pick::active(), |element| {
                element.hover(move |style| style.bg(hover))
            })
            .child(probe(&layout, move |layout, bounds| {
                layout.items.insert(probe_key.clone(), bounds);
                if !probe_ids.is_empty() {
                    layout.apps.push((probe_ids.clone(), bounds));
                }
            }))
            .child(match image {
                // Only the icon fades: the chip behind it, on hover, is the usual one. The
                // wind leans it.
                Some(image) => self.windy(
                    img(image)
                        .size(px(icon))
                        .when(dim < 1., |image| image.opacity(dim)),
                ),
                None => div()
                    .text_size(px(11.))
                    .font_weight(FontWeight::BOLD)
                    .when(dim < 1., |letter| letter.opacity(dim))
                    .child(group.title.trim().chars().next().unwrap_or('?').to_string())
                    .into_any_element(),
            })
            .on_click(cx.listener(move |bar, _, window, cx| {
                crate::preview::hide();
                bar.hover += 1;
                // The icon lights up as soon as it is clicked to launch, not when its window shows.
                if bar.theme.applications.idle_opacity < 1.
                    && click.iter().any(|(name, _)| *name == method::LAUNCH)
                {
                    bar.light(&launch_key, cx);
                }
                // The windows fly into the item, or out of it.
                let origin = window.bounds().origin;
                let icon = bar.layout.borrow().items.get(&icon_key).map(|item| {
                    crate::dock::icon_on_screen(
                        (
                            f32::from(origin.x + item.left()),
                            f32::from(origin.y + item.top()),
                        ),
                        (
                            f32::from(origin.x + item.right()),
                            f32::from(origin.y + item.bottom()),
                        ),
                        window.scale_factor(),
                    )
                });
                for (method, params) in crate::dock::from_icon(click.clone(), icon) {
                    bar.send(method, params);
                }
            }))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |bar, _, _, _| {
                    crate::preview::hide();
                    bar.hover += 1;
                    // A pinned application without a window has nothing to close.
                    if let Some(primary) = primary {
                        bar.send(method::CLOSE, json!({ "id": primary }));
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |bar, event: &gpui::MouseDownEvent, window, cx| {
                    // The item has its own menu: the band behind it offers Carve. The
                    // module's menu is the Customize key's.
                    cx.stop_propagation();
                    crate::preview::hide();
                    bar.hover += 1;
                    bar.application_menu(entry.clone(), allow_pin, event.position, window, cx);
                }),
            )
            .when_some(preview, |item, (layout, thumbnails)| {
                item.on_hover(cx.listener(move |bar, hovered: &bool, window, cx| {
                    let application = Hovered {
                        key: key.clone(),
                        title: title.clone(),
                        image: preview_image.clone(),
                        ids: ids.clone(),
                        layout,
                        thumbnails,
                    };
                    bar.application_hovered(application, *hovered, window, cx)
                }))
            })
            .into_any_element()
    }

    /// Previews of the windows of a hovered application, below a Bar at the top, above otherwise.
    fn application_hovered(
        &mut self,
        application: Hovered,
        hovered: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.hover += 1;
        // Pick holds the previews back, as it does the hover fills.
        if !hovered || crate::pick::active() {
            crate::preview::schedule_hide();
            return;
        }
        let generation = self.hover;
        let delay = if crate::preview::is_shown() {
            std::time::Duration::ZERO
        } else {
            crate::preview::DELAY
        };
        let origin = window.bounds().origin;
        let scale = window.scale_factor();
        let look = self.theme.previews;
        let surface = self.surface.to_string();
        let top = self.top;
        cx.spawn(async move |bar, cx| {
            gpui::Timer::after(delay).await;
            let bounds = bar
                .update(cx, |bar, _| {
                    (bar.hover == generation && crate::preview::may_show())
                        .then(|| bar.layout.borrow().items.get(&application.key).copied())
                        .flatten()
                })
                .ok()
                .flatten();
            if let Some(bounds) = bounds {
                let physical = |value: gpui::Pixels| (f32::from(value) * scale).round() as i32;
                let anchor = crate::preview::Anchor {
                    along: physical(origin.x + bounds.center().x),
                    icon_edge: if top {
                        physical(origin.y + bounds.bottom())
                    } else {
                        physical(origin.y + bounds.top())
                    },
                    edge: if top {
                        crate::args::Edge::Top
                    } else {
                        crate::args::Edge::Bottom
                    },
                };
                let request = crate::preview::Request {
                    surface,
                    title: application.title,
                    icon: application.image,
                    windows: application.ids,
                    anchor,
                    layout: application.layout,
                    thumbnails: application.thumbnails,
                    look,
                };
                let _ = cx.update(|cx| crate::preview::show(cx, request));
            }
        })
        .detach();
    }

    /// Menu of a Bar application: jump list tasks, new instance, pinning ("Pin to status bar" /
    /// "Unpin from status bar", except in a list of open applications only), then close. Pinning
    /// goes through the popup's link, to the Bar.
    fn application_menu(
        &mut self,
        entry: crate::dock::Entry,
        allow_pin: bool,
        position: gpui::Point<gpui::Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let owner = format!("bar-application:{}:{}", self.surface, entry.key);
        if crate::popup::is_open_from(&owner) {
            return;
        }
        let anchor = window.bounds().origin + position;
        let screen = window
            .display(cx)
            .map(|display| display.bounds())
            .unwrap_or_else(|| window.bounds());
        let (command, reply) = Command::request(
            loof_ipc::dock::method::JUMPLIST,
            json!({ "app_key": entry.key }),
        );
        let commands = crate::popup::link(self.surface.clone());
        let _ = commands.send(command);
        // The previews of its `Icon` line are drawn for what the Bar's icons lie on.
        let icon = self.preview_ground().map(|ground| crate::dock::IconMenu {
            icons: self.icons_dir().to_path_buf(),
            ground,
        });
        cx.spawn(async move |_, cx| {
            let deadline = std::time::Instant::now() + crate::dock::JUMPLIST_WAIT;
            let jumplist = loop {
                match reply.try_recv() {
                    Ok(result) => break result.ok(),
                    Err(std::sync::mpsc::TryRecvError::Empty)
                        if std::time::Instant::now() < deadline =>
                    {
                        Timer::after(Duration::from_millis(16)).await;
                    }
                    Err(_) => break None,
                }
            };
            let context = crate::dock::MenuContext {
                allow_pin,
                icon,
                ..Default::default()
            };
            let entries = crate::dock::menu_entries_on(
                crate::dock::PinHome::StatusBar,
                &entry,
                jumplist.as_ref(),
                &context,
            );
            let _ = cx.update(|cx| {
                // Tests only: the menu is recorded, not opened (no popup window on the desktop).
                #[cfg(test)]
                if crate::carve_menu::spy::intercept(&owner, &entries) {
                    return;
                }
                // Above the anchor, or below it for want of room: either edge of a Status bar.
                let side = crate::args::Edge::Bottom;
                crate::popup::open_menu(cx, owner, anchor, side, screen, entries, commands)
            });
        })
        .detach();
    }

    /// Adjusts the application fold from the bounds of the previous frame.
    fn refit_applications(&mut self, window: &mut Window) {
        let frame = std::mem::take(&mut self.frame_fits);
        let [bar, left, center, right] = self.layout.borrow().zones;
        let (Some(bar), Some(left), Some(center), Some(right)) = (bar, left, center, right) else {
            return;
        };
        let collides = left.right() > center.left()
            || center.right() > right.left()
            || left.left() < bar.left()
            || right.right() > bar.right();
        let slack = f32::from((center.left() - left.right()).min(right.left() - center.right()));
        let item = self.theme.applications.icon + 8. + self.theme.applications.gap;
        let mut changed = false;
        for (id, shown, wanted) in frame {
            let fit = self.fits.get(&id).copied().unwrap_or(usize::MAX);
            let next = crate::bar_applications::refit(fit, shown, wanted, collides, slack, item);
            if next != fit && (next < wanted || fit < wanted) {
                self.fits.insert(id, next);
                changed = true;
            }
        }
        self.refitted = changed;
        if changed {
            window.request_animation_frame();
        }
    }

    /// Measurements of the notification area: `--tray-*` tokens and `.tray-toggle` of `bar.css`.
    fn tray_metrics(&self) -> crate::systray::Metrics {
        let tray = self.theme.tray;
        crate::systray::Metrics {
            size: tray.size,
            icon: tray.icon,
            gap: tray.gap,
            radius: self.theme.control_radius,
            hover: self.theme.common.hover,
            outline: None,
            chevron_min: 16.,
            chevron_height: tray.size,
            rule_height: 14.,
            muted: self.theme.muted,
            hairline: crate::dock_theme::ink(
                self.theme.text,
                loof_style::Rgba::new(1., 1., 1., 1.),
                0.14,
            ),
            side: if self.top {
                crate::args::Edge::Top
            } else {
                crate::args::Edge::Bottom
            },
            window_edge: true,
            raised: false,
            peak: 1.,
            indicator: crate::dock_theme::faded(self.theme.text, 0.55),
            motion: self.theme.drag,
            // Its icons and chevron lean like the Bar's others.
            wind: self.wind_now,
        }
    }

    /// Anchor of the popup that opens from the `key` button: [`Self::tip_anchor`], and the popup
    /// splashes the liquid a little there.
    fn button_anchor(
        &self,
        key: &str,
        x: gpui::Pixels,
        window: &Window,
        cx: &gpui::App,
    ) -> crate::popup::Anchor {
        if let Some(liquid) = self.liquid.borrow_mut().as_mut() {
            let middle = f32::from(window.viewport_size().height) / 2.;
            let at = self
                .layout
                .borrow()
                .items
                .get(key)
                .map_or((f32::from(x), middle), |button| {
                    let center = button.center();
                    (f32::from(center.x), f32::from(center.y))
                });
            liquid.splash(at);
        }
        self.tip_anchor(key, x, window, cx)
    }

    /// Anchor of the `key` button read at paint time, against the edge of the Bar; the pointer `x`
    /// stands in for the button before the first paint. A tooltip opens there without touching the
    /// liquid.
    fn tip_anchor(
        &self,
        key: &str,
        x: gpui::Pixels,
        window: &Window,
        cx: &gpui::App,
    ) -> crate::popup::Anchor {
        let (edge, _) = self.anchor(x, window, cx);
        let origin = window.bounds().origin.x;
        let span = self
            .layout
            .borrow()
            .items
            .get(key)
            .map_or((edge.x, edge.x), |button| {
                (origin + button.left(), origin + button.right())
            });
        crate::popup::Anchor::in_window(span, edge.y, window, cx)
    }
    /// Anchor of a popup opened from the Bar at the pointer: bottom edge of a Bar at the top, top
    /// edge of a Bar at the bottom; and the screen that bounds it.
    fn anchor(
        &self,
        x: gpui::Pixels,
        window: &Window,
        cx: &gpui::App,
    ) -> (gpui::Point<gpui::Pixels>, gpui::Bounds<gpui::Pixels>) {
        let bounds = window.bounds();
        let y = if self.top {
            bounds.origin.y + bounds.size.height
        } else {
            bounds.origin.y
        };
        let screen = window
            .display(cx)
            .map(|display| display.bounds())
            .unwrap_or(bounds);
        (gpui::point(bounds.origin.x + x, y), screen)
    }
}

/// Whether the sides that have a width do not share one color: the border is then painted side by
/// side rather than with the single color of [`thickest_border`].
fn mixed_border(theme: &crate::bar_theme::Theme) -> bool {
    let mut colors = theme
        .border_width
        .iter()
        .zip(theme.border_color)
        .filter(|(width, _)| **width > 0.)
        .map(|(_, color)| color);
    colors
        .next()
        .is_some_and(|first| colors.any(|color| color != first))
}

/// Border color retained for the band: that of the thickest side, for lack of a per-side border in
/// GPUI; zero-width sides do not count.
fn thickest_border(theme: &crate::bar_theme::Theme) -> loof_style::Rgba {
    theme
        .border_width
        .iter()
        .zip(theme.border_color)
        .filter(|(width, _)| **width > 0.)
        .max_by(|(left, _), (right, _)| left.total_cmp(right))
        .map(|(_, color)| color)
        .unwrap_or(theme.border_color[2])
}

/// What a span shows at `now`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SpanStep {
    /// The thickness the plate is painted at: the span's, never beyond the window.
    height: f32,
    running: bool,
    /// Over, and the window is at its final size: the plate fills the window again.
    settled: bool,
}

fn span_step(span: &crate::tween::Span, window_height: f32, now: Instant) -> SpanStep {
    let running = span.running(now);
    SpanStep {
        height: span.value(now).min(window_height),
        running,
        settled: !running && (window_height - span.to()).abs() < 0.5,
    }
}

/// Where the plate starts in a window of `window_height`, painted `painted` thick against the
/// Bar's edge: the window's top for a Bar at the top, `painted` above its bottom otherwise.
fn plate_origin(top: bool, window_height: f32, painted: f32) -> f32 {
    if top { 0. } else { window_height - painted }
}

/// Common height of the chips: the usable height of the band (without margins, borders or
/// paddings) minus the inset `modules.common.chip.size.inset` at the top and the bottom. The inset
/// is the base's alone, so every chip has this height whatever its type.
fn pill_height(theme: &crate::bar_theme::Theme, window_height: f32) -> f32 {
    (usable_height(theme, window_height) - 2. * theme.pill.inset).max(0.)
}

/// Usable height of the band: the window minus margins, borders and top and bottom paddings.
fn usable_height(theme: &crate::bar_theme::Theme, window_height: f32) -> f32 {
    (window_height
        - theme.margin[0]
        - theme.margin[2]
        - theme.border_width[0]
        - theme.border_width[2]
        - theme.padding[0]
        - theme.padding[2])
        .max(0.)
}

/// Regions of the glass in islands, in physical pixels: one per painted chip, corners capped at
/// half the height (a chip radius is 999 px as a pill), at the radius of the chip of its module.
fn island_regions(layout: &Layout, scale: f32) -> Vec<crate::material_geometry::GlassGeometry> {
    layout
        .pills
        .values()
        .take(loof_shell_native::material_surface::MAX_REGIONS)
        .map(|pill| {
            let bounds = pill.bounds;
            let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            let radius = pill.radius.clamp(0., width.min(height) / 2.) * scale;
            crate::material_geometry::GlassGeometry {
                left: f32::from(bounds.left()) * scale,
                top: f32::from(bounds.top()) * scale,
                right: f32::from(bounds.right()) * scale,
                bottom: f32::from(bounds.bottom()) * scale,
                radius_top_left: radius,
                radius_top_right: radius,
                radius_bottom_right: radius,
                radius_bottom_left: radius,
            }
        })
        .collect()
}

/// Probe of a zone (`slot` 1 to 3), which reads its painted bounds. `glass`: the zone carries a
/// glass of its own, which catches up at another frame when the zone moves or changes width.
fn zone_probe(layout: &Rc<RefCell<Layout>>, slot: usize, glass: bool) -> impl IntoElement {
    let layout = layout.clone();
    gpui::canvas(
        move |bounds, window, _| {
            let moved = layout.borrow_mut().zones[slot].replace(bounds) != Some(bounds);
            if moved && glass {
                window.request_animation_frame();
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .left_0()
    .top_0()
    .size_full()
}

/// The glass regions of a Bar whose zones each have their background, in physical pixels: one
/// per zone that draws something (`filled`: start, center, end), at its painted bounds, with the
/// radii of the frame (top left, top right, bottom right, bottom left) kept inside the capsule.
fn zone_regions(
    layout: &Layout,
    filled: [bool; 3],
    radius: [f32; 4],
    scale: f32,
) -> Vec<crate::material_geometry::GlassGeometry> {
    (0..3)
        .filter(|zone| filled[*zone])
        .filter_map(|zone| layout.zones[zone + 1])
        .map(|bounds| {
            let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            let corner = |radius: f32| radius.clamp(0., width.min(height) / 2.) * scale;
            crate::material_geometry::GlassGeometry {
                left: f32::from(bounds.left()) * scale,
                top: f32::from(bounds.top()) * scale,
                right: f32::from(bounds.right()) * scale,
                bottom: f32::from(bounds.bottom()) * scale,
                radius_top_left: corner(radius[0]),
                radius_top_right: corner(radius[1]),
                radius_bottom_right: corner(radius[2]),
                radius_bottom_left: corner(radius[3]),
            }
        })
        .collect()
}

/// Probe of a pill for the glass as islands: a pill that moves or changes width asks for another
/// frame, where the glass catches up with it.
fn pill_probe(layout: &Rc<RefCell<Layout>>, key: (usize, usize), radius: f32) -> impl IntoElement {
    let layout = layout.clone();
    gpui::canvas(
        move |bounds, window, _| {
            let pill = PillBounds { bounds, radius };
            if layout.borrow_mut().pills.insert(key, pill) != Some(pill) {
                window.request_animation_frame();
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .left_0()
    .top_0()
    .size_full()
}

/// Shape of a Module made of a single control: the hover lights this shape up, never a
/// second rectangle around or inside what is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Control {
    pub height: f32,
    pub radius: f32,
    /// Right, left.
    pub padding: [f32; 2],
    pub hover: loof_style::Rgba,
}

impl Control {
    /// Outside a chip: the control is its own shape, with the corners and the padding of
    /// `bar.modules.common`.
    fn own(height: f32, common: &crate::dock_theme::Common) -> Self {
        Self {
            height,
            radius: common.radius.clamp(0., height / 2.),
            padding: common.padding,
            hover: common.hover,
        }
    }

    /// In a chip of `height`: the whole inside of the chip, under its outline, with its corners
    /// and its padding, so the chip itself lights up under the hand.
    fn filling(pill: &crate::bar_theme::Pill, height: f32, hover: loof_style::Rgba) -> Self {
        let height = (height - 2. * pill.border_width).max(0.);
        Self {
            height,
            radius: (pill.radius - pill.border_width).clamp(0., height / 2.),
            padding: pill.padding,
            hover,
        }
    }

    pub fn apply<E: Styled + InteractiveElement>(self, control: E) -> E {
        let hover = crate::dock_theme::color(self.hover);
        let control = control
            .h(px(self.height))
            .pr(px(self.padding[0]))
            .pl(px(self.padding[1]))
            .rounded(px(self.radius));
        // Pick holds the hover fills still: the outline is the only thing that answers the pointer.
        if crate::pick::active() {
            control
        } else {
            control.hover(move |style| style.bg(hover))
        }
    }
}

/// The text of Brand and of Active window: one pixel under their type's text size, the 12 px
/// they always drew under the band's 13.
fn small_text(size: f32) -> f32 {
    (size - 1.).max(1.)
}

/// Probe of the natural width of a Module (by `uid`): where it opens from, or closes to.
fn natural_probe(layout: &Rc<RefCell<Layout>>, uid: u64) -> gpui::AnyElement {
    probe(layout, move |layout, bounds| {
        layout.natural.insert(uid, f32::from(bounds.size.width));
        let center = bounds.center();
        layout
            .centers
            .insert(uid, (f32::from(center.x), f32::from(center.y)));
    })
    .into_any_element()
}

/// A Module that opens or closes: its place is `room` of its natural width, and what it
/// draws keeps its own width, centred in it, posed on the fade, scale and rise of `pose`. The
/// margin takes back the gap the row adds beside it (see [`module_presence::margins`]).
fn presence_slot(
    element: gpui::AnyElement,
    pose: module_presence::Pose,
    natural: f32,
    gap: f32,
    has_prev: bool,
    has_next: bool,
) -> gpui::AnyElement {
    let (room, left, right) = module_presence::margins(pose.room, gap, has_prev, has_next);
    let posed = crate::entrance::posed(
        element,
        loof_style::entrance::ItemPose {
            opacity: pose.opacity,
            scale: pose.scale,
            rise: 0.,
        },
        true,
    );
    div()
        .flex_none()
        .w(px(room * natural))
        .when(left != 0., |slot| slot.ml(px(left)))
        .when(right != 0., |slot| slot.mr(px(right)))
        .flex()
        .items_center()
        .justify_center()
        .child(posed)
        .into_any_element()
}

/// What a chip lies on and how it paints its background and its border.
struct ChipGround {
    /// The glass, drawn over the content, lays the colour of the chip.
    laid: bool,
    /// The outline the chip paints while its liquid moves.
    liquid: Option<Rc<RefCell<crate::liquid_skin::Paint>>>,
}

/// `filled`: the Module is a single control that takes the whole inside of the chip, padding
/// included (`Control::filling`). `text_size`: the size of the Module's type, when it is not the
/// band's. `ground`: what the chip lies on, see [`ChipGround`].
fn pill(
    style: &crate::bar_theme::Pill,
    height: f32,
    module: gpui::AnyElement,
    probes: Vec<gpui::AnyElement>,
    filled: bool,
    text_size: Option<f32>,
    ground: ChipGround,
) -> gpui::AnyElement {
    let ChipGround { laid, liquid } = ground;
    let color = crate::dock_theme::color;
    let padding = if filled { [0.; 2] } else { style.padding };
    let flowing = liquid.is_some();
    div()
        .relative()
        .children(probes)
        .flex()
        .items_center()
        .h(px(height))
        .pr(px(padding[0]))
        .pl(px(padding[1]))
        .rounded(px(style.radius))
        // `laid`: the glass over the content lays this colour itself.
        .when(!laid && !flowing, |pill| pill.bg(color(style.background)))
        .border(px(style.border_width))
        .border_color(if flowing {
            gpui::rgba(0)
        } else {
            color(style.border_color)
        })
        // While its liquid moves, the chip paints its background and its border along its
        // outline. Its glass, and so its outline, is the box inside its border.
        .when_some(liquid, |pill, paint| {
            let radius = style.radius.clamp(0., height / 2.);
            pill.child(crate::liquid_skin::skin_around(
                paint,
                [radius; 4],
                [0.; 4],
                [0., style.border_width],
                (!laid).then(|| color(style.background)),
                color(style.border_color),
            ))
        })
        .text_color(color(style.text))
        .when_some(text_size, |pill, size| pill.text_size(px(size)))
        // Outside the chip only: a translucent chip is not darkened by its shadow.
        .when(style.shadow.color.a > 0., |pill| {
            pill.loof_outer_shadow().shadow(vec![gpui::BoxShadow {
                color: color(style.shadow.color).into(),
                offset: gpui::point(px(style.shadow.x), px(style.shadow.y)),
                blur_radius: px(style.shadow.blur),
                spread_radius: px(style.shadow.spread),
            }])
        })
        .child(module)
        .into_any_element()
}

/// Pins `app` among the visible icons, or removes it (`togglePin` of the former web host's Bar).
pub fn toggle_pin(pinned: &[String], app: &str) -> Vec<String> {
    if pinned.iter().any(|entry| entry == app) {
        pinned
            .iter()
            .filter(|entry| *entry != app)
            .cloned()
            .collect()
    } else {
        pinned.iter().cloned().chain([app.to_owned()]).collect()
    }
}

const NOTIFICATION_ICON: f32 = 20.;
const NOTIFICATIONS_WIDTH: f32 = 360.;
const NOTIFICATION_ROW: f32 = 64.;
const NOTIFICATIONS_HEADER: f32 = 40.;
/// Inset for access not granted: prompt on two lines and button to the Windows page.
const NOTIFICATIONS_ACCESS: f32 = 104.;
const NOTIFICATIONS_MAX_HEIGHT: f32 = 480.;

/// Access and notifications of the last published state; an unreadable state means "nothing, access
/// unknown".
pub fn notifications(
    value: Option<&Value>,
) -> (
    loof_ipc::notifications::AccessStatus,
    Vec<loof_ipc::notifications::NotificationItem>,
) {
    use loof_ipc::notifications::{AccessStatus, NotificationsEvent};
    match value.map(NotificationsEvent::from_payload) {
        Some(Ok(NotificationsEvent::Snapshot { access, items })) => (access, items),
        _ => (AccessStatus::Unspecified, Vec::new()),
    }
}

/// Height of the panel: header, one row per notification (or one status row), bounded.
pub fn notifications_height(count: usize) -> f32 {
    (NOTIFICATIONS_HEADER + count.max(1) as f32 * NOTIFICATION_ROW + 12.)
        .min(NOTIFICATIONS_MAX_HEIGHT)
}

/// The controls the keyboard walks in the notifications panel, from the rows `(id, opens its
/// application)` newest first: "Clear all" (or "Open Settings" without access), then per
/// notification its row, when it opens something, and its ×.
fn notification_targets(granted: bool, rows: impl Iterator<Item = (u32, bool)>) -> Vec<Target> {
    let rows: Vec<(u32, bool)> = rows.collect();
    let mut targets = Vec::new();
    if !granted {
        targets.push(Target::Settings);
    } else if !rows.is_empty() {
        targets.push(Target::Clear);
    }
    for (id, launchable) in rows {
        if launchable {
            targets.push(Target::Open(id));
        }
        targets.push(Target::Dismiss(id));
    }
    targets
}

#[derive(Clone)]
struct NotificationRow {
    item: loof_ipc::notifications::NotificationItem,
    image: Option<Arc<gpui::Image>>,
}

/// Notification panel, like the `notifications` view: most recent on top, dismissal per
/// notification or global, activation of launchable applications.
struct NotificationsPanel {
    id: u64,
    /// Surface of the panel: its frame and its inner inset.
    kind: crate::popup_theme::Kind,
    access: loof_ipc::notifications::AccessStatus,
    rows: Vec<NotificationRow>,
    commands: Sender<Command>,
    dismissed: Dismissed,
    /// The Bar whose chip must follow dismissals without waiting for the core.
    owner: gpui::WeakEntity<Bar>,
    focus: gpui::FocusHandle,
    /// The view took the window's focus (once, at its first frame).
    claimed: bool,
    /// Keyboard focus: an index into [`NotificationsPanel::targets`].
    nav: crate::popup::nav::Nav,
    /// The list scrolls: the focused notification is brought into view.
    scroll: gpui::ScrollHandle,
}

/// What the keyboard can reach in the panel, in the order Tab walks it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    /// "Clear all".
    Clear,
    /// "Open Settings", when the access is not granted.
    Settings,
    /// A notification that opens its application.
    Open(u32),
    /// The × of a notification.
    Dismiss(u32),
}

impl NotificationsPanel {
    fn send(&self, method: &'static str, params: Value) {
        let _ = self.commands.send(Command::notify(method, params));
    }

    /// The reachable controls: the header button, then each notification, newest first, its row (if
    /// it opens something) and its ×.
    fn targets(&self) -> Vec<Target> {
        notification_targets(
            self.access == loof_ipc::notifications::AccessStatus::Granted,
            self.rows
                .iter()
                .rev()
                .map(|row| (row.item.id, row.item.launchable)),
        )
    }

    fn key_down(&mut self, event: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        let Some(key) = crate::popup::nav::Key::from_stroke(&event.keystroke) else {
            return;
        };
        let targets = self.targets();
        let focusable = vec![true; targets.len()];
        match self.nav.press(key, &focusable, event.is_held) {
            crate::popup::nav::Press::Ignored => return,
            crate::popup::nav::Press::Moved => {
                // The list scrolls: bring the notification into view.
                let at = self.nav.current().and_then(|at| targets.get(at)).copied();
                if let Some(Target::Open(id) | Target::Dismiss(id)) = at
                    && let Some(position) = self.rows.iter().rev().position(|row| row.item.id == id)
                {
                    self.scroll.scroll_to_item(position);
                }
                cx.notify();
            }
            crate::popup::nav::Press::Activate(at) => match targets.get(at).copied() {
                Some(Target::Clear) => self.clear(cx),
                Some(Target::Settings) => {
                    self.send(loof_ipc::system::method::NOTIFICATIONS_SETTINGS, json!({}));
                    crate::popup::close_later(self.id);
                }
                Some(Target::Open(id)) => {
                    self.send(
                        loof_ipc::notifications::method::ACTIVATE,
                        json!({ "id": id }),
                    );
                    crate::popup::close_later(self.id);
                }
                Some(Target::Dismiss(id)) => self.dismiss(id, cx),
                None => {}
            },
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Hides `ids` in the panel and the chip, before the core's confirmation.
    fn hide(&mut self, ids: &[u32], cx: &mut gpui::App) {
        self.dismissed.borrow_mut().extend(ids.iter().copied());
        self.rows.retain(|row| !ids.contains(&row.item.id));
        let _ = self.owner.update(cx, |_, cx| cx.notify());
        // A key dismissal leaves the focus on the next control, a click leaves none.
        let focusable = vec![true; self.targets().len()];
        self.nav.rows_changed(&focusable);
        if self.rows.is_empty() {
            crate::popup::close_later(self.id);
        }
    }

    fn dismiss(&mut self, id: u32, cx: &mut gpui::App) {
        self.send(
            loof_ipc::notifications::method::DISMISS,
            json!({ "id": id }),
        );
        self.hide(&[id], cx);
    }

    fn clear(&mut self, cx: &mut gpui::App) {
        self.send(loof_ipc::notifications::method::CLEAR, json!({}));
        let ids: Vec<u32> = self.rows.iter().map(|row| row.item.id).collect();
        self.hide(&ids, cx);
    }
}

impl Render for NotificationsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use loof_ipc::notifications::{AccessStatus, method};
        crate::popup::claim_focus(window, &self.focus, &mut self.claimed);
        let granted = self.access == AccessStatus::Granted;
        // The text of the panel: the Theme's strong text at the alpha of each line, not a
        // white written for a dark surface.
        let strong = crate::popup_theme::current().strong;
        let ink = |alpha: u8| {
            crate::dock_theme::color(crate::dock_theme::faded(strong, f32::from(alpha) / 255.))
        };
        // How a control is drawn: the hover, or the highlight and ring of the keyboard focus.
        let targets = self.targets();
        let look = |target: Target| match targets.iter().position(|at| *at == target) {
            Some(at) => self.nav.look(at),
            None => crate::popup::nav::Look::Hoverable,
        };
        // `.notification-item`: the item fill of the surface; every row, card and button takes
        // the Theme's corners and the hover over that fill.
        let surface = *crate::popup_theme::current().surface(self.kind);
        let item = crate::dock_theme::color(surface.item);
        let hover = crate::popup::item_hover(surface.item);
        let radius = crate::popup_theme::radius();
        let header = div()
            .flex_none()
            .h(px(NOTIFICATIONS_HEADER - 6.))
            .px_2()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .font_weight(FontWeight::BOLD)
                    .child("Notifications")
                    .child(
                        div()
                            .text_color(ink(0x99))
                            .child(self.rows.len().to_string()),
                    ),
            )
            .when(granted && !self.rows.is_empty(), |header| {
                header.child(
                    crate::popup::highlight(
                        div()
                            .id("notifications-clear")
                            .px_2()
                            .rounded(px(radius))
                            .text_size(px(12.))
                            .child("Clear all"),
                        look(Target::Clear),
                        hover,
                        radius,
                    )
                    .on_click(cx.listener(|panel, _, _, cx| panel.clear(cx))),
                )
            });
        // Access not granted: the prompt wraps and leads to the Windows page of the setting.
        let access = (!granted).then(|| {
            div()
                .flex_none()
                .min_h(px(NOTIFICATIONS_ACCESS))
                .w_full()
                .px_2()
                .flex()
                .flex_col()
                .items_start()
                .justify_center()
                .gap_2()
                .text_color(ink(0xb3))
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .child("Allow gloof to read notifications in Windows Settings."),
                )
                .child(
                    crate::popup::highlight(
                        div()
                            .id("notifications-access")
                            .flex_none()
                            .px_3()
                            .py_1()
                            .rounded(px(radius))
                            .text_size(px(12.))
                            .text_color(ink(0xff))
                            .bg(item)
                            .child("Open Settings"),
                        look(Target::Settings),
                        hover,
                        radius,
                    )
                    .on_click(cx.listener(|panel, _, _, _| {
                        panel.send(loof_ipc::system::method::NOTIFICATIONS_SETTINGS, json!({}));
                        crate::popup::close_later(panel.id);
                    })),
                )
        });
        let status = (granted && self.rows.is_empty()).then_some("No notifications");
        // Hover on an openable notification: the Theme's primary color at 15%, plus the frozen
        // Gloof orchid.
        let launch_hover = {
            let primary = crate::popup_theme::current().primary;
            crate::dock_theme::color(loof_style::Rgba::new(
                primary.r,
                primary.g,
                primary.b,
                primary.a * 0.15,
            ))
        };
        let rows = self.rows.iter().rev().cloned().map(|row| {
            let id = row.item.id;
            let launchable = row.item.launchable;
            let app = if row.item.app_name.is_empty() {
                row.item.app.clone()
            } else {
                row.item.app_name.clone()
            };
            let card = div()
                .id(("notification", id as usize))
                .bg(item)
                .flex_none()
                .min_h(px(NOTIFICATION_ROW))
                .px_2()
                .py_2()
                .flex()
                .items_center()
                .gap_2()
                .rounded(px(radius))
                .overflow_hidden();
            // Only a notification that opens its application answers to the hand or the keyboard.
            let card = if launchable {
                crate::popup::highlight(card, look(Target::Open(id)), launch_hover, radius)
            } else {
                card
            };
            card.children(
                row.image
                    .map(|image| img(image).size(px(NOTIFICATION_ICON))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(ink(0x99))
                            .truncate()
                            .child(app),
                    )
                    .when(!row.item.title.is_empty(), |copy| {
                        copy.child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .truncate()
                                .child(row.item.title.clone()),
                        )
                    })
                    .when(!row.item.body.is_empty(), |copy| {
                        copy.child(
                            div()
                                .text_size(px(12.))
                                .text_color(ink(0xcc))
                                .truncate()
                                .child(row.item.body.clone()),
                        )
                    }),
            )
            .child(
                crate::popup::highlight(
                    div()
                        .id(("notification-dismiss", id as usize))
                        .size(px(24.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(radius))
                        .child("×"),
                    look(Target::Dismiss(id)),
                    hover,
                    radius,
                )
                .on_click(cx.listener(move |panel, _, _, cx| {
                    cx.stop_propagation();
                    panel.dismiss(id, cx);
                    cx.notify();
                })),
            )
            .when(launchable, |row| {
                row.on_click(cx.listener(move |panel, _, _, _| {
                    panel.send(method::ACTIVATE, json!({ "id": id }));
                    crate::popup::close_later(panel.id);
                }))
            })
        });
        // `.popup-shell` of the surface: 20 px inset in Panel or Overlay, tight in Flyout.
        let inset = if self.kind == crate::popup_theme::Kind::Flyout {
            6.
        } else {
            20.
        };
        crate::popup::frame(self.kind)
            .p(px(inset))
            .font_weight(FontWeight::MEDIUM)
            .id("notifications")
            .track_focus(&self.focus)
            .on_key_down(
                cx.listener(|panel, event: &gpui::KeyDownEvent, _, cx| panel.key_down(event, cx)),
            )
            // The pointer takes the highlight back from the keyboard.
            .on_mouse_move(cx.listener(|panel, _: &gpui::MouseMoveEvent, _, cx| {
                if panel.nav.current().is_some() {
                    panel.nav.clear();
                    cx.notify();
                }
            }))
            .child(header)
            .children(access)
            .children(status.map(|status| {
                div()
                    .flex_none()
                    .min_h(px(NOTIFICATION_ROW))
                    .w_full()
                    .px_2()
                    .flex()
                    .items_center()
                    .text_color(ink(0xb3))
                    .child(div().w_full().child(status))
            }))
            .child(
                div()
                    .id("notifications-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .children(rows),
            )
    }
}

/// Content of the notification panel, before it opens.
struct PanelParts {
    access: loof_ipc::notifications::AccessStatus,
    rows: Vec<NotificationRow>,
    commands: Sender<Command>,
    dismissed: Dismissed,
    owner: gpui::WeakEntity<Bar>,
}

/// Opens the notification panel in its surface: Flyout at its height, Panel with the Theme's
/// dimensions, or full-screen Overlay, aligned on the bell like `notifications_request`.
fn open_notifications(
    cx: &mut gpui::App,
    owner: String,
    anchor: crate::popup::Anchor,
    kind: crate::popup_theme::Kind,
    align: crate::popup::Align,
    parts: PanelParts,
) {
    use crate::popup_theme::Kind;
    let theme = crate::popup_theme::current();
    let bounds = match kind {
        Kind::Flyout => {
            let height = if parts.access == loof_ipc::notifications::AccessStatus::Granted {
                notifications_height(parts.rows.len())
            } else {
                NOTIFICATIONS_HEADER + NOTIFICATIONS_ACCESS + 12.
            };
            anchor.place(
                align,
                gpui::size(px(NOTIFICATIONS_WIDTH), px(height)),
                theme.flyout_anchor_gap,
                theme.flyout_screen_margin,
            )
        }
        Kind::Panel => anchor.place(
            align,
            gpui::size(px(theme.panel_width), px(theme.panel_height)),
            theme.panel_anchor_gap,
            theme.panel_screen_margin,
        ),
        Kind::Overlay => anchor.screen,
    };
    let trigger = Some(anchor.trigger());
    crate::popup::open_popup(cx, owner, kind, bounds, trigger, move |id, cx| {
        NotificationsPanel {
            id,
            kind,
            access: parts.access,
            rows: parts.rows,
            commands: parts.commands,
            dismissed: parts.dismissed,
            owner: parts.owner,
            focus: cx.focus_handle(),
            claimed: false,
            nav: crate::popup::nav::Nav::default(),
            scroll: gpui::ScrollHandle::new(),
        }
    });
}

/// A hidden application of the `applications` module, as the overflow grid displays it.
#[derive(Clone)]
struct OverflowCell {
    title: String,
    /// What a click sends: focus the main window, or launch a pinned application without a window.
    click: (&'static str, serde_json::Value),
    focused: bool,
    image: Option<Arc<gpui::Image>>,
    /// Opacity of the icon while the application is idle (1 otherwise).
    dim: f32,
    /// Key of the application a click launches while it fades: the Bar lights its icon up.
    launch: Option<String>,
}

/// Side of a grid cell (`--bar-applications-icon-size + 18px`) and the maximum width.
fn overflow_cell(icon: f32) -> f32 {
    icon + 18.
}
const OVERFLOW_MAX_WIDTH: f32 = 420.;
const OVERFLOW_PADDING: f32 = 20.;

/// Columns and rows of the overflow grid within its maximum width.
pub fn overflow_grid(count: usize, cell: f32, gap: f32) -> (usize, usize) {
    let fit = (((OVERFLOW_MAX_WIDTH - 2. * OVERFLOW_PADDING + gap) / (cell + gap)).floor()
        as usize)
        .max(1);
    let columns = count.clamp(1, fit);
    (columns, count.div_ceil(columns).max(1))
}

/// Grid of the hidden applications (`applications_overflow`), in a Flyout aligned on the end of the
/// button, at 6 px.
#[allow(clippy::too_many_arguments)]
fn open_overflow(
    cx: &mut gpui::App,
    owner: String,
    anchor: crate::popup::Anchor,
    cells: Vec<OverflowCell>,
    icon: f32,
    gap: f32,
    commands: Sender<Command>,
    bar: gpui::WeakEntity<Bar>,
) {
    let cell = overflow_cell(icon);
    let (columns, rows) = overflow_grid(cells.len(), cell, gap);
    let span = |count: usize| count as f32 * cell + count.saturating_sub(1) as f32 * gap;
    let size = gpui::size(
        px((span(columns) + 2. * OVERFLOW_PADDING).max(180.)),
        px(span(rows) + 2. * OVERFLOW_PADDING),
    );
    let margin = crate::popup_theme::current().flyout_screen_margin;
    let bounds = anchor.place(crate::popup::Align::End, size, 6., margin);
    let kind = crate::popup_theme::Kind::Flyout;
    let trigger = Some(anchor.trigger());
    crate::popup::open_popup(cx, owner, kind, bounds, trigger, move |id, cx| Overflow {
        id,
        cells,
        icon,
        gap,
        columns,
        commands,
        bar,
        focus: cx.focus_handle(),
        claimed: false,
        nav: crate::popup::nav::Nav::default(),
    });
}

struct Overflow {
    id: u64,
    cells: Vec<OverflowCell>,
    icon: f32,
    gap: f32,
    /// Columns of the grid, which the arrows follow.
    columns: usize,
    commands: Sender<Command>,
    /// The Bar the grid opened from, whose icons a launch lights up.
    bar: gpui::WeakEntity<Bar>,
    focus: gpui::FocusHandle,
    /// The view took the window's focus (once, at its first frame).
    claimed: bool,
    /// Keyboard focus: an index into `cells`.
    nav: crate::popup::nav::Nav,
}

impl Overflow {
    /// What a click on a cell does: its command, then the Flyout closes.
    fn activate(&self, index: usize, cx: &mut Context<Self>) {
        if let Some(cell) = self.cells.get(index) {
            let (method, params) = cell.click.clone();
            let _ = self.commands.send(Command::notify(method, params));
            // As a click on the icon in the Bar: it lights up before its window shows.
            if let Some(key) = &cell.launch {
                let _ = self.bar.update(cx, |bar, cx| bar.light(key, cx));
            }
        }
        crate::popup::close_later(self.id);
    }

    fn key_down(&mut self, event: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        use crate::popup::nav::{Key, Press};
        let Some(key) = Key::from_stroke(&event.keystroke) else {
            return;
        };
        let focusable = vec![true; self.cells.len()];
        match self
            .nav
            .press_grid(key, &focusable, self.columns, event.is_held)
        {
            Press::Ignored => return,
            Press::Moved => {}
            Press::Activate(index) => self.activate(index, cx),
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for Overflow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::popup::claim_focus(window, &self.focus, &mut self.claimed);
        let theme = crate::popup_theme::current();
        let color = crate::dock_theme::color;
        let item = theme.flyout.item;
        // `color-mix(item 86%, primary)` of the hovered or focused cells.
        let lerp = |a: f32, b: f32| a + (b - a) * 0.14;
        let hot = color(loof_style::Rgba::new(
            lerp(item.r, theme.primary.r),
            lerp(item.g, theme.primary.g),
            lerp(item.b, theme.primary.b),
            item.a,
        ));
        let cell = overflow_cell(self.icon);
        let cells = self
            .cells
            .iter()
            .cloned()
            .enumerate()
            .map(|(index, entry)| {
                let group = format!("overflow-application-{index}");
                let dim = entry.dim;
                let base = div()
                    .id(("overflow-application", index))
                    .group(group.clone())
                    .flex_none()
                    .size(px(cell))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(theme.radius))
                    .bg(if entry.focused { hot } else { color(item) });
                // The hover, or the highlight and ring of the keyboard focus.
                crate::popup::highlight(base, self.nav.look(index), hot, theme.radius)
                    .child(match entry.image {
                        Some(image) => img(image)
                            .size(px(self.icon))
                            .when(dim < 1., |image| image.opacity(dim))
                            .into_any_element(),
                        None => div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::BOLD)
                            .when(dim < 1., |letter| letter.opacity(dim))
                            .child(entry.title.trim().chars().next().unwrap_or('?').to_string())
                            .into_any_element(),
                    })
                    .on_click(cx.listener(move |overflow, _, _, cx| overflow.activate(index, cx)))
            });
        crate::popup::frame(crate::popup_theme::Kind::Flyout)
            .id("applications-overflow")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|overflow, event: &gpui::KeyDownEvent, _, cx| {
                overflow.key_down(event, cx)
            }))
            // The pointer takes the highlight back from the keyboard.
            .on_mouse_move(cx.listener(|overflow, _: &gpui::MouseMoveEvent, _, cx| {
                if overflow.nav.current().is_some() {
                    overflow.nav.clear();
                    cx.notify();
                }
            }))
            .p(px(OVERFLOW_PADDING))
            .flex_row()
            .flex_wrap()
            .content_start()
            .gap(px(self.gap))
            .children(cells)
    }
}

impl Render for Bar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _span = crate::frame_trace::span("render bar");
        // The applications this frame paints, gathered by their probes.
        self.layout.borrow_mut().apps.clear();
        // The Gloofy frames the last frame replaced leave the atlas, and the covers forgotten leave
        // GPUI.
        self.gloofy_frames.release(window, cx);
        crate::image_release::drain(window, cx);
        // Its tooltips and the Flyout icons it prepares wear the Flyout's ink.
        crate::popup_theme::draw_on(crate::popup_theme::Kind::Flyout);
        // Before anything reads the Theme: a style change in flight shows its value of this frame.
        let styling = self.refresh_style(Instant::now());
        self.fading = self.material_fade(Instant::now());
        // Modules that come or go: the ones that are gone are dropped, the others move.
        let moving = self.settle_presence(Instant::now());
        // The thickness the plate is painted at: the window's, except while a change of it plays.
        let window_height = f32::from(window.viewport_size().height);
        let spanning = self.step_span(window_height, Instant::now(), cx);
        let painted = self.painted.unwrap_or(window_height);
        self.usable_height = usable_height(&self.theme, painted);
        self.pill_height = self.theme.any_chip().then(|| self.pill_height(painted));
        // The entrance of this frame: the band slides and fades in, then each Module comes
        // in turn, in reading order across the three zones.
        let play = self.entrance_play();
        let entering = Instant::now();
        let plate = play.plate(entering);
        // The band slides toward its edge when it hides, on top of its entrance.
        let hiding = self.slide.running(entering);
        let shift = self.plate_offset(plate) + self.hide_offset(entering, painted);
        // Hidden, or on its way out: the band takes no pointer, and the window lets it through.
        let hidden = self.hide.hidden;
        self.extent = painted * window.scale_factor();
        // The liquid of the capsules, before the material reads their outlines. Still while
        // the Bar comes in, slides, hides or is covered.
        let still =
            hidden || hiding || self.covered || self.entrance.cloaked || play.running(entering);
        self.reduced_motion = crate::materials::reduced_motion();
        // The wind of this frame, on the clock the glass reads: a gust leans the icons as it
        // crosses the band under them, and stirs its liquid.
        self.wind_now = self.wind(entering, window);
        if self.wind_now.blows() {
            self.schedule_wind_wake(cx);
        }
        let flowing = self.step_liquid(window, plate, still, entering);
        self.sync_material(window, plate);
        self.refit_applications(window);
        let scale = window.scale_factor();
        let slots = self.shown.clone();
        // The entrance of the shell owns the pose of the Modules: no other one is added to it.
        let holds = self.entrance.cloaked || play.running(entering);
        let gap = self.theme.gap;
        // Pills of this frame: those of a module that has disappeared no longer carry glass.
        let mut pills = std::collections::BTreeSet::new();
        let islands = self.islands();
        // The glass over the content lays the colour of the chips that share the common one.
        let over_chips = islands && self.glass_over();
        let common_chip = self.theme.pill.background;
        let surface = self.surface.as_str().to_owned();
        // The outline a chip paints while its liquid moves: only an island is a capsule.
        let liquid = self.liquid.clone();
        let liquid_paint = move |(zone, rank): (usize, usize)| {
            liquid
                .borrow()
                .as_ref()
                .filter(|_| islands)
                .and_then(|liquid| liquid.paint(crate::bar_liquid::Key::Pill(zone, rank)))
        };
        // One count across the zones, like `entrance_play`.
        let mut order = 0;
        let mut build = |zone: usize, slots: Vec<Slot>, cx: &mut Context<Self>| {
            let mut built = Vec::new();
            let mut place = 0;
            for slot in slots {
                let Slot {
                    uid,
                    module,
                    presence,
                    live,
                } = slot;
                let at_rest = live && presence.present() && !presence.running(entering);
                // A Module on its way out is not drawn while the shell's entrance plays.
                if !live && (holds || presence.gone(entering)) {
                    continue;
                }
                let natural = self.layout.borrow().natural.get(&uid).copied();
                // A Module that comes in opens from nothing while it is measured; one that goes
                // and was never measured has nothing to close from.
                if !live && natural.is_none() {
                    continue;
                }
                let index = live.then(|| {
                    place += 1;
                    place - 1
                });
                let kind = module.chip_kind();
                let pose = (live && module.enters()).then(|| {
                    order += 1;
                    play.item(entering, order - 1, module.entrance_kind())
                });
                // A place is `bar-{zone}-{index}`; a Module that is going has none.
                let id = match index {
                    Some(index) => format!("bar-{zone}-{index}"),
                    None => format!("bar-g{uid}"),
                };
                let Some(element) = self.module(id, &module, scale, cx) else {
                    continue;
                };
                // Only the content comes in: the chip, and its glass, go with the band.
                let element = match pose {
                    Some(pose) => crate::entrance::posed(element, pose, false),
                    None => element,
                };
                // The chip of the module's type; none for Spacer and Separator.
                let chipped = kind.is_some_and(|kind| self.theme.chip(kind).enabled);
                let node = match kind {
                    Some(kind) if !chipped => {
                        format!("modules.{}", crate::pick::type_of(kind))
                    }
                    _ => crate::pick::module_node(&module, crate::pick::Object::Bar),
                };
                let measure = natural_probe(&self.layout, uid);
                // The text size of the module's type, when it is not the band's: the
                // default Bar keeps the elements it always had.
                let text_size = kind
                    .map(|kind| self.theme.text_sizes.of(kind))
                    .filter(|size| *size != self.theme.text_sizes.common);
                let segment = crate::carve_menu::module_segment(&module);
                let element = match kind.map(|kind| self.theme.chip(kind)) {
                    Some(style) if style.enabled => {
                        let key = match index {
                            Some(index) => (zone, index),
                            None => (zone, usize::MAX - 2 - uid as usize),
                        };
                        pills.insert(key);
                        let mut probes = vec![measure];
                        probes.extend(
                            islands
                                .then(|| pill_probe(&self.layout, key, style.radius))
                                .map(IntoElement::into_any_element),
                        );
                        pill(
                            style,
                            self.pill_height.unwrap_or(0.),
                            element,
                            probes,
                            module.fills_chip(),
                            text_size,
                            ChipGround {
                                laid: over_chips && style.background == common_chip,
                                liquid: liquid_paint(key),
                            },
                        )
                    }
                    // Its width is measured all the same, for the day it goes. Without a chip, a
                    // box that only carries the size, laid out like the inside of a chip.
                    _ => {
                        let element = match text_size {
                            Some(size) => div()
                                .flex()
                                .items_center()
                                .min_w_0()
                                .text_size(px(size))
                                .child(element)
                                .into_any_element(),
                            None => element,
                        };
                        div()
                            .relative()
                            .flex()
                            .items_center()
                            .child(measure)
                            .child(element)
                            .into_any_element()
                    }
                };
                let element = match index {
                    Some(index) => {
                        let element = crate::pick::marked(element, &surface, || {
                            crate::pick::Spot::new(node, Some(format!("{zone}:{index}")))
                        });
                        // Its menu (`Customize Clock`) on a right-click with the Customize
                        // key, before any part of it that takes the right button for itself.
                        match segment {
                            Some(segment) => crate::carve_menu::RightClick::new(
                                element,
                                cx.listener(
                                    move |bar, event: &gpui::MouseDownEvent, window, cx| {
                                        bar.module_menu(
                                            segment,
                                            zone,
                                            index,
                                            event.position,
                                            window,
                                            cx,
                                        )
                                    },
                                ),
                            )
                            .into_any_element(),
                            None => element,
                        }
                    }
                    // A Module that is going cannot be touched: an overlay takes the pointer.
                    None => div()
                        .relative()
                        .flex()
                        .child(element)
                        .child(div().absolute().top_0().left_0().size_full().occlude())
                        .into_any_element(),
                };
                let anim = (!at_rest && !holds).then(|| {
                    let pose = module_presence::pose(presence.levels(entering));
                    (pose, natural.unwrap_or(0.))
                });
                built.push((element, anim));
            }
            built
        };
        let (left, center, right) = (
            build(0, slots[0].clone(), cx),
            build(1, slots[1].clone(), cx),
            build(2, slots[2].clone(), cx),
        );
        // At the very end of the right zone, after the systray: the update item.
        let update = self.update_element(scale, cx);
        let trailing = update.is_some();
        // The Modules that open or close take their place in the row, now that their neighbours
        // are known.
        let settle =
            |zone: usize, built: Vec<(gpui::AnyElement, Option<(module_presence::Pose, f32)>)>| {
                let count = built.len();
                built
                    .into_iter()
                    .enumerate()
                    .map(|(at, (element, anim))| match anim {
                        Some((pose, natural)) => presence_slot(
                            element,
                            pose,
                            natural,
                            gap,
                            at > 0,
                            at + 1 < count || (zone == 2 && trailing),
                        ),
                        None => element,
                    })
                    .collect::<Vec<_>>()
            };
        let (left, center, mut right) = (settle(0, left), settle(1, center), settle(2, right));
        if let Some(element) = update {
            const UPDATE_PILL: (usize, usize) = (2, usize::MAX);
            // The update element is not a module type: it follows the common base.
            right.push(match self.theme.pill.enabled {
                true => {
                    pills.insert(UPDATE_PILL);
                    let probe = islands
                        .then(|| pill_probe(&self.layout, UPDATE_PILL, self.theme.pill.radius))
                        .map(IntoElement::into_any_element);
                    pill(
                        &self.theme.pill,
                        self.pill_height.unwrap_or(0.),
                        element,
                        probe.into_iter().collect(),
                        true,
                        None,
                        ChipGround {
                            laid: over_chips,
                            liquid: liquid_paint(UPDATE_PILL),
                        },
                    )
                }
                false => element,
            });
        }
        self.layout
            .borrow_mut()
            .pills
            .retain(|key, _| islands && pills.contains(key));
        // After the modules: a Gloofy that has just appeared wakes up from this frame.
        let now = Instant::now();
        let tray = self.tray.animating(now);
        let gloofy = self.gloofy.values().any(|state| state.animating(now));
        if crate::frame_trace::FrameTrace::enabled() {
            let label = format!("bar {}", self.surface);
            let refitted = self.refitted;
            let covered = self.covered;
            self.frame_trace.record(
                &label,
                now,
                &[
                    ("applications fallback", refitted),
                    ("systray", tray),
                    ("gloofy", gloofy),
                    ("covered", covered),
                ],
            );
        }
        let pulsing = self
            .update
            .as_ref()
            .is_some_and(|state| self.update_glow(state).is_some());
        if tray
            || gloofy
            || pulsing
            || styling
            || moving
            || spanning
            || hiding
            || flowing
            || play.running(now)
        {
            window.request_animation_frame();
        }
        let theme = self.theme.clone();
        let color = crate::dock_theme::color;
        let layout = self.layout.clone();
        // A background per zone: each zone that draws something is a capsule of its own,
        // and what lies between them is the desktop's.
        let fit = self.fits_content();
        let filled = [!left.is_empty(), !center.is_empty(), !right.is_empty()];
        if std::mem::replace(&mut self.filled, filled) != filled && fit {
            // The glass of a zone that fills or empties follows at the next frame.
            window.request_animation_frame();
        }
        let candidate = self.candidate;
        let glass_over = self.glass_over();
        // The frame of the Bar: around the band, or around each zone.
        let mixed = mixed_border(&theme) && !candidate;
        // While its liquid moves, a capsule paints its background and its border along its
        // outline: the band, or each zone.
        let paints: [Option<Rc<RefCell<crate::liquid_skin::Paint>>>; 4] = {
            use crate::bar_liquid::Key;
            let liquid = self.liquid.borrow();
            [Key::Band, Key::Zone(0), Key::Zone(1), Key::Zone(2)]
                .map(|key| liquid.as_ref().and_then(|liquid| liquid.paint(key)))
        };
        let framed = |plain: gpui::Div, slot: usize| {
            let paint = paints[slot].clone();
            let flowing = paint.is_some();
            plain
                .pt(px(theme.padding[0]))
                .pr(px(theme.padding[1]))
                .pb(px(theme.padding[2]))
                .pl(px(theme.padding[3]))
                .rounded_tl(px(theme.radius[0]))
                .rounded_tr(px(theme.radius[1]))
                .rounded_br(px(theme.radius[2]))
                .rounded_bl(px(theme.radius[3]))
                // With the glass over the content, the glass lays this colour itself.
                .when(!glass_over && !flowing, |frame| {
                    frame.bg(color(theme.background))
                })
                .border_t(px(theme.border_width[0]))
                .border_r(px(theme.border_width[1]))
                .border_b(px(theme.border_width[2]))
                .border_l(px(theme.border_width[3]))
                // GPUI has only one border color: that of the thickest side. Where the sides differ,
                // the frame keeps their widths and a canvas paints each side.
                .border_color(if mixed || flowing {
                    gpui::rgba(0)
                } else {
                    color(thickest_border(&theme))
                })
                .when(mixed && !flowing, |frame| {
                    frame.child(crate::bar_border::frame(
                        slot,
                        theme.radius,
                        theme.border_width,
                        theme.border_color.map(color),
                        self.border_paths.clone(),
                    ))
                })
                // A border whose sides differ is painted whole in the thickest side's colour
                // while the liquid moves.
                .when_some(paint, |frame, paint| {
                    let fill = (!glass_over).then(|| color(theme.background));
                    let stroke = color(thickest_border(&theme));
                    frame.child(if slot == 0 {
                        // The band's glass is its border box.
                        crate::liquid_skin::skin(
                            paint,
                            theme.radius,
                            theme.border_width,
                            fill,
                            stroke,
                        )
                    } else {
                        // A zone's glass is the box inside its border.
                        let width = theme.border_width.into_iter().fold(0., f32::max);
                        crate::liquid_skin::skin_around(
                            paint,
                            theme.radius,
                            [0.; 4],
                            [0., width],
                            fill,
                            stroke,
                        )
                    })
                })
                // Candidate session: blue identity border, whatever the Theme.
                .when(candidate, |frame| {
                    frame.border_1().border_color(rgb(0x2f7cf6))
                })
        };
        let decoration = || {
            crate::glass::decoration(
                theme.glass.for_material(theme.material),
                crate::glass::inner_radii(theme.radius, theme.border_width),
            )
        };
        // Each zone reads its bounds: the `applications` module folds when they collide.
        let zone = |slot: usize, modules: Vec<gpui::AnyElement>| {
            let capsule = fit && !modules.is_empty();
            // Pick: the zone, as the drop target of a placement.
            let target = crate::pick::Spot::new(
                ["bar.start", "bar.center", "bar.end"][slot - 1],
                Some(self.surface.as_str().to_owned()),
            )
            .target();
            let plain = div().relative().flex().items_center().gap(px(theme.gap));
            let plain = if capsule {
                framed(plain.h_full(), slot)
                    // The capsule takes the pointer, as the band does when it spans the edge; not
                    // one that hides.
                    .when(!hidden, |zone| zone.occlude())
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|bar, event: &gpui::MouseDownEvent, window, cx| {
                            bar.carve_menu(event.position, &event.modifiers, window, cx)
                        }),
                    )
                    .child(decoration())
            } else {
                plain
            };
            plain
                .child(zone_probe(&layout, slot, capsule))
                .children(crate::pick::probe(self.surface.as_str(), target))
                .children(modules)
        };
        // Margins of the frame: the window covers the whole band, the painted band is inset within
        // it.
        div()
            // At rest the band fills the window. While its thickness animates, it is as thick as
            // the plate is painted, against the Bar's edge, inside the window that holds the larger
            // end.
            .when_some(self.painted, |root, painted| {
                let root = root.absolute().left_0().right_0().h(px(painted));
                if self.top {
                    root.top_0()
                } else {
                    root.bottom_0()
                }
            })
            .when(self.painted.is_none(), |root| root.size_full())
            .pt(px(theme.margin[0]))
            .pr(px(theme.margin[1]))
            .pb(px(theme.margin[2]))
            .pl(px(theme.margin[3]))
            .child(
                // The frame is the band's, unless each zone has its own.
                (if fit { div() } else { framed(div(), 0) })
                    .id("bar")
                    // The whole band receives the mouse: the Bar is opaque from edge to edge. Not
                    // one that hides, nor one whose zones each have their background:
                    // what is under its place takes the pointer.
                    .when(!hidden && !fit, |bar| bar.occlude())
                    // What shows between the items offers Carve; an item stops the click before it
                    // gets here.
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|bar, event: &gpui::MouseDownEvent, window, cx| {
                            bar.carve_menu(event.position, &event.modifiers, window, cx)
                        }),
                    )
                    .relative()
                    // The plate of the entrance: slid toward the Bar's edge, faded.
                    .when(shift != 0., |bar| bar.top(px(shift)))
                    .when(plate.opacity < 1., |bar| bar.opacity(plate.opacity))
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_color(color(theme.text))
                    // All modules' text size; a type with its own sets it on its module.
                    .text_size(px(theme.text_sizes.common))
                    // The Status bar, as an object for Carve's entry sweep.
                    .child(crate::carve_sweep::track(
                        self.surface.as_str(),
                        "bar",
                        crate::carve_sweep::Kind::Bar,
                        theme.radius,
                        color(theme.accent),
                    ))
                    .children(crate::pick::probe(
                        self.surface.as_str(),
                        crate::pick::Spot::new("bar", Some(self.surface.as_str().to_owned()))
                            .framed(
                                "bar.frame",
                                theme.border_width.iter().copied().fold(3., f32::max),
                                "bar.background",
                            )
                            .rounded(theme.radius[0]),
                    ))
                    .when(!fit, |bar| bar.child(decoration()))
                    .child(probe(&layout, |layout, bounds| {
                        layout.zones[0] = Some(bounds)
                    }))
                    .child(icons_publisher(&layout, self.commands.clone()))
                    .child(crate::bar_liquid::listener(self.liquid.clone()))
                    .child(zone(1, left))
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .top_0()
                            .bottom_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(zone(2, center)),
                    )
                    .child(zone(3, right)),
            )
    }
}

/// The topics of measures that move on their own once a second or slower: their redraw waits
/// for the next second. What a gesture changes (volume, media, microphone, brightness, layout) or
/// what must show at once (notifications, the timer, windows) is drawn when it comes.
pub fn is_ambient(topic: &str) -> bool {
    matches!(
        topic,
        "cpu"
            | "ram"
            | "disk"
            | "bat"
            | loof_ipc::net::TOPIC
            | loof_ipc::gpu::TOPIC
            | loof_ipc::weather::TOPIC
    )
}

/// Milliseconds from `now_ms` (since the epoch) to the next whole second, plus the 20 ms the clock
/// waits too: both redraws then fall in the same frame.
fn until_next_second(now_ms: u64) -> u64 {
    1_000 - now_ms % 1_000 + 20
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The border is painted side by side only when the sides that have a width differ.
    #[test]
    fn the_border_is_mixed_only_where_the_colors_of_the_sides_with_a_width_differ() {
        let mut theme = crate::bar_theme::Theme::default();
        let (red, blue) = (
            loof_style::Rgba::new(1., 0., 0., 1.),
            loof_style::Rgba::new(0., 0., 1., 1.),
        );
        theme.border_width = [2., 4., 0., 6.];
        theme.border_color = [red, red, blue, red];
        assert!(!mixed_border(&theme), "the blue side has no width");
        theme.border_width[2] = 1.;
        assert!(mixed_border(&theme));
        theme.border_width = [0.; 4];
        assert!(!mixed_border(&theme));
    }

    /// At its entrance a pictogram scales up; a Module that shows text, even beside a
    /// pictogram, only fades in and rises.
    #[test]
    fn a_module_that_shows_text_never_scales_at_its_entrance() {
        use loof_style::entrance::ItemKind::{Icon, Text};
        let kind = |declaration: Value| Module::parse(&declaration).entrance_kind();
        assert_eq!(kind(json!({ "type": "datetime" })), Text);
        assert_eq!(
            kind(json!({ "type": "label", "options": { "text": "Hi" } })),
            Text
        );
        assert_eq!(kind(json!({ "type": "active_window" })), Text);
        assert_eq!(
            kind(json!({ "type": "brand", "options": { "text": "" } })),
            Icon
        );
        assert_eq!(
            kind(json!({ "type": "brand", "options": { "text": "gloof" } })),
            Text
        );
        assert_eq!(kind(json!({ "type": "start" })), Icon);
        assert_eq!(kind(json!({ "type": "systray" })), Icon);
        let cpu = |leading: &str, display: &str| {
            kind(
                json!({ "type": "cpu", "options": { "leading": leading, "value_display": display } }),
            )
        };
        assert_eq!(cpu("icon", "radial_gauge"), Icon);
        assert_eq!(cpu("icon", "percentage"), Text);
        assert_eq!(cpu("label", "radial_gauge"), Text);
        assert!(!Module::parse(&json!({ "type": "spacer" })).enters());
        assert!(Module::parse(&json!({ "type": "separator" })).enters());
    }

    #[test]
    fn measures_wait_for_the_second_and_gestures_do_not() {
        for topic in ["cpu", "ram", "disk", "bat", "net", "gpu", "weather"] {
            assert!(is_ambient(topic), "{topic}");
        }
        for topic in [
            "vol",
            "media",
            "mic",
            "brightness",
            "language",
            "datetime",
            "notifications",
            "windows",
            "systray",
            "privacy",
            "bluetooth",
        ] {
            assert!(!is_ambient(topic), "{topic}");
        }
    }

    /// What the core writes on two Bars when Liquid is given every Dock and the Bar `bar-top`
    /// alone (`liquid_reaches_the_bar_it_is_given_and_no_other` in `loof-core`, which keeps this
    /// file in step).
    const CORE_BARS: &str =
        include_str!("../../loof-core/tests/fixtures/effects-golden/gloof-liquid-bars.json");

    /// The style the host builds for `bar` out of what the core wrote on it.
    fn bar_style(bar: &str) -> loof_style::Style {
        let written: std::collections::BTreeMap<
            String,
            std::collections::BTreeMap<String, String>,
        > = serde_json::from_str(CORE_BARS).expect("the core's fixture");
        let layer = loof_style::Layer {
            origin: loof_style::Origin::Effect,
            declarations: written[bar]
                .iter()
                .map(|(name, raw)| loof_style::Declaration {
                    name: name.clone(),
                    raw: raw.clone(),
                })
                .collect(),
        };
        let tokens = loof_style::bar::tokens();
        let style =
            loof_style::resolve(tokens, &[loof_style::derive::registry_layer(tokens), layer]);
        assert!(style.issues.is_empty(), "{:#?}", style.issues);
        style
    }

    /// The values the Effect writes on the Bar it is given reach that Bar's own style and its
    /// liquid, with the Docks' parameters; the other Bar keeps no liquid at all.
    #[test]
    fn the_bar_given_liquid_reads_it_and_the_other_bar_does_not() {
        let new_bar = |name: &str| {
            let (commands, _receiver) = std::sync::mpsc::channel();
            crate::bar::Bar::new(
                loof_ipc::SurfaceId::new_public(name).expect("surface id"),
                crate::theme_captures::icons(),
                commands,
                false,
            )
        };
        let mut top = new_bar("bar-top");
        let mut bottom = new_bar("bar-bottom");
        top.set_style(&bar_style("bar-top"), true);
        bottom.set_style(&bar_style("bar-bottom"), true);
        let given = top.theme.liquid.expect("the Bar given Liquid reads it");
        assert_eq!(given.character, loof_style::DockLiquid::Honey);
        assert_eq!((given.amount, given.highlights), (2., 0.7));
        assert_eq!(
            given.physics,
            loof_style::fluid::SurfaceParams::from_controls(280., 600., 7., 50.)
        );
        let liquid = crate::bar_liquid::settings(top.theme.liquid, false).expect("it moves");
        assert_eq!(
            (liquid.character, liquid.amount),
            (loof_style::DockLiquid::Honey, 2.)
        );
        assert_eq!(bottom.theme.liquid, None, "the other Bar has no liquid");
        assert_eq!(
            crate::bar_liquid::settings(bottom.theme.liquid, false),
            None
        );
        // Without the Effect at all, the registry's own defaults: no liquid either.
        assert_eq!(crate::bar_theme::Theme::default().liquid, None);
    }

    /// The Media Module forgets the cover of an earlier track, at every side it was drawn,
    /// and GPUI lets it go too; the next track of the same album (the same pixels under another
    /// address) and the icon of the application stay.
    #[test]
    fn the_media_module_forgets_earlier_covers_in_gpui_too() {
        let icons = std::env::temp_dir().join(format!("loof-bar-covers-{}", std::process::id()));
        std::fs::create_dir_all(&icons).expect("icons folder");
        let png = |shade: u8| {
            let pixels: Vec<u8> = (0..16 * 16).flat_map(|_| [shade, 90, 160, 255]).collect();
            crate::dock::encode_rgba(&pixels, 16, 16).expect("a png")
        };
        for (track, shade) in [(1, 1), (2, 2), (3, 2)] {
            std::fs::write(icons.join(format!("media-cover-{track}.png")), png(shade))
                .expect("a cover");
        }
        std::fs::write(icons.join("app-music.png"), png(7)).expect("an icon");
        let (commands, _receiver) = std::sync::mpsc::channel();
        let mut bar = Bar::new(
            loof_ipc::SurfaceId::new_public("bar").expect("surface id"),
            icons,
            commands,
            false,
        );
        let cover = |track: u32| format!("https://loof.icons/media-cover-{track}.png");
        let icon = bar
            .media_image("https://loof.icons/app-music.png", 24)
            .expect("the icon");
        // The chip and the Flyout draw the cover at two sides.
        let chip = bar.media_image(&cover(1), 24).expect("a cover");
        let large = bar.media_image(&cover(1), 300).expect("a cover");
        assert!(crate::image_release::queued().is_empty());
        bar.media_image(&cover(2), 24).expect("a cover");
        let mut queued = crate::image_release::queued();
        queued.sort_unstable();
        let mut expected = vec![chip.id(), large.id()];
        expected.sort_unstable();
        assert_eq!(queued, expected);
        bar.media_image(&cover(3), 24).expect("a cover");
        assert_eq!(crate::image_release::queued().len(), 2, "the same album");
        assert!(!crate::image_release::queued().contains(&icon.id()));
        assert_eq!(bar.loaded.len(), 2, "the icon and the cover shown");
    }

    /// Two applications can share one icon file: each keeps the contrast chosen for it, in the
    /// band and in a Flyout, and the tray never takes it.
    #[test]
    fn two_applications_sharing_a_file_keep_their_own_contrast() {
        use crate::icon_filter::Ground;
        use loof_style::Rgba;
        let (commands, _receiver) = std::sync::mpsc::channel();
        let mut bar = Bar::new(
            loof_ipc::SurfaceId::new_public("bar").expect("surface id"),
            crate::theme_captures::icons(),
            commands,
            false,
        );
        // The switch is off; the band is light.
        bar.icon_ground = Some(Ground {
            background: Rgba::new(0.91, 0.86, 0.82, 1.),
            text: Rgba::new(0.25, 0.21, 0.19, 1.),
        });
        let url = crate::theme_captures::icon("white");
        let mut band = |contrast| bar.application_image(&url, 32, contrast).expect("an image");
        let auto = band(IconContrast::Auto);
        let inverted = band(IconContrast::Inverted);
        let original = band(IconContrast::Original);
        assert_eq!(auto.bytes(), original.bytes());
        assert_ne!(auto.bytes(), inverted.bytes());
        let plain = bar.tray_image(&url, 32).expect("the tray's image");
        assert_eq!(plain.bytes(), original.bytes(), "the tray takes no choice");
        // The grid of the Flyout is its own entry, drawn for the popup's ground.
        let flyout = bar
            .flyout_image(&url, 32, IconContrast::Inverted)
            .expect("an image");
        let popup = crate::popup_theme::icon_ground();
        let for_popup = crate::dock::load_icon(
            &bar.icons,
            &url,
            32,
            crate::icon_filter::IconFilter::for_choice(None, IconContrast::Inverted, popup)
                .as_ref(),
        )
        .unwrap();
        assert_eq!(flyout.bytes(), for_popup.bytes());
        // Band (3), tray (1), Flyout (1): one entry per file, place and choice.
        assert_eq!(bar.loaded.len(), 5);
        // A choice that arrives with a snapshot reaches the application's group.
        bar.icon_contrast
            .insert("k".to_owned(), IconContrast::Original);
        assert_eq!(bar.contrast_of("k"), IconContrast::Original);
        assert_eq!(bar.contrast_of("other"), IconContrast::Auto);
    }

    #[test]
    fn the_measures_redraw_with_the_clock() {
        assert_eq!(until_next_second(5_000), 1_020);
        assert_eq!(until_next_second(5_250), 770);
        assert_eq!(until_next_second(5_999), 21);
    }

    #[test]
    fn the_keyboard_walks_clear_all_then_each_notification_newest_first() {
        use Target::*;
        // Notifications newest first: 9 opens its application, 4 does not.
        let rows = || [(9, true), (4, false)].into_iter();
        assert_eq!(
            notification_targets(true, rows()),
            [Clear, Open(9), Dismiss(9), Dismiss(4)]
        );
        // Nothing to clear without notifications; without access, only the way to the Settings.
        assert!(notification_targets(true, std::iter::empty()).is_empty());
        assert_eq!(notification_targets(false, std::iter::empty()), [Settings]);
    }

    #[test]
    fn pills_share_the_usable_band_height_minus_their_inset() {
        let mut theme = crate::bar_theme::Theme::default();
        // 39 px band with a 2 px bottom border, 4 px margin: 29 px.
        assert_eq!(pill_height(&theme, 39.), 29.);
        theme.pill.inset = 8.;
        theme.margin[0] = 3.;
        assert_eq!(pill_height(&theme, 39.), 18.);
        theme.pill.inset = 30.;
        assert_eq!(pill_height(&theme, 39.), 0.);
    }

    #[test]
    fn a_single_control_lights_up_the_whole_inside_of_its_chip() {
        let theme = crate::bar_theme::Theme::default();
        let mut pill = theme.pill.clone();
        (pill.border_width, pill.padding) = (1., [10., 12.]);
        // A pill: under the 1 px outline, 28 px high, corners at half the height.
        let control = Control::filling(&pill, 30., theme.common.hover);
        assert_eq!(control.height, 28.);
        assert_eq!(control.radius, 14.);
        assert_eq!(control.padding, [10., 12.]);
        // Square corners of a chip: those of its inside, never the 8 px of a control alone.
        pill.radius = 4.;
        assert_eq!(Control::filling(&pill, 30., theme.common.hover).radius, 3.);
        pill.radius = 0.;
        assert_eq!(Control::filling(&pill, 30., theme.common.hover).radius, 0.);
    }

    #[test]
    fn outside_a_chip_a_control_takes_the_common_module_shape() {
        let mut common = crate::dock_theme::Common::default();
        (common.radius, common.padding) = (6., [4., 12.]);
        let control = Control::own(28., &common);
        assert_eq!((control.radius, control.padding), (6., [4., 12.]));
        // A pill radius stops at half the height.
        common.radius = 999.;
        assert_eq!(Control::own(28., &common).radius, 14.);
    }

    #[test]
    fn only_a_single_control_fills_its_chip() {
        use crate::calendar::{Click, Options};
        let clock = |click| Module::DateTime {
            blocks: Vec::new(),
            calendar: Options {
                click,
                ..Options::default()
            },
            timer: Default::default(),
        };
        assert!(clock(Click::Tool).fills_chip());
        assert!(!clock(Click::Nothing).fills_chip());
        assert!(Module::Battery.fills_chip());
        assert!(!Module::Label("gloof".into()).fills_chip());
        let tray = crate::systray::Options::parse(&Value::Null);
        assert!(!Module::Systray(tray).fills_chip());
    }

    /// A module of each type of the registry, as a declaration of the config: its chip, then
    /// whether it answers a click.
    fn declared(kind: ChipKind, options: Value) -> Module {
        let name = match kind {
            ChipKind::Applications => "applications",
            ChipKind::Tray => "systray",
            ChipKind::Start => "start",
            ChipKind::SystemMenu => "system_menu",
            ChipKind::DateTime => "datetime",
            ChipKind::Brand => "brand",
            ChipKind::Label => "label",
            ChipKind::ActiveWindow => "active_window",
            ChipKind::Notifications => "notifications",
            ChipKind::Cpu => "cpu",
            ChipKind::Ram => "ram",
            ChipKind::Disk => "disk",
            ChipKind::Net => "net",
            ChipKind::Bat => "bat",
            ChipKind::Vol => "vol",
            ChipKind::Media => "media",
            ChipKind::WindowsUpdate => "windows_update",
            ChipKind::Privacy => "privacy",
            ChipKind::Language => "language",
            ChipKind::Mic => "mic",
            ChipKind::Gpu => "gpu",
            ChipKind::Bluetooth => "bluetooth",
            ChipKind::Brightness => "brightness",
            ChipKind::Weather => "weather",
        };
        let module = Module::parse(&json!({ "type": name, "options": options }));
        assert_eq!(module.chip_kind(), Some(kind), "{name}");
        module
    }

    #[test]
    fn a_module_lights_up_under_the_hand_exactly_when_a_click_answers() {
        // What each type does on a click, by default: a Flyout, a menu, an action or a link for
        // those that answer, nothing for the plain text.
        let answers = |kind| match kind {
            ChipKind::Label => false,
            // The title says what is in front; only the controls the config asks for answer.
            ChipKind::ActiveWindow => false,
            _ => true,
        };
        for kind in ChipKind::ALL {
            let module = declared(kind, Value::Null);
            let reaction = module.reaction();
            // A Bar Module says in its own file what it answers.
            if !matches!(module, Module::Extra(..)) {
                assert_eq!(reaction.clickable(), answers(kind), "{kind:?}");
            }
            assert_eq!(reaction.hovers(), reaction.clickable(), "{kind:?}");
            // A single control takes the whole inside of its chip, which is what lights up.
            assert_eq!(
                module.fills_chip(),
                reaction == Reaction::Control,
                "{kind:?}"
            );
        }
        // Spacer, Separator and a module not ported draw no chip and answer nothing.
        for module in [
            Module::Spacer(12.),
            Module::Separator,
            Module::Unsupported("gadget".into()),
        ] {
            assert_eq!(module.reaction(), Reaction::Inert);
            assert!(!module.reaction().hovers());
        }
    }

    /// Gloofy's left click opens Settings unless the option says otherwise; its right click
    /// does nothing by default, so the Carve menu of the band behind it stays reachable. The
    /// former `open_settings` is not read here any more: the core carries it to `left_click`.
    #[test]
    fn gloofy_reads_its_left_and_right_clicks() {
        let clicks =
            |options: Value| match Module::parse(&json!({ "type": "brand", "options": options })) {
                Module::Brand { left, right, .. } => (left, right),
                other => panic!("not Gloofy: {other:?}"),
            };
        use GloofyClick as G;
        assert_eq!(clicks(json!({})), (G::Settings, G::None));
        assert_eq!(clicks(json!({ "left_click": "none" })), (G::None, G::None));
        assert_eq!(
            clicks(json!({ "open_settings": false })),
            (G::Settings, G::None)
        );
        assert_eq!(
            clicks(json!({ "left_click": "carve", "right_click": "settings" })),
            (G::Carve, G::Settings)
        );
        assert_eq!(
            clicks(json!({ "left_click": "launcher", "right_click": "start_menu" })),
            (G::Launcher, G::StartMenu)
        );
        // Unknown values fall back to the defaults.
        assert_eq!(
            clicks(json!({ "left_click": "nope", "right_click": "nope" })),
            (G::Settings, G::None)
        );
        let method = |click: GloofyClick| click.request().map(|(method, _)| method);
        assert_eq!(method(G::None), None);
        assert_eq!(method(G::Settings), Some("system.open_settings"));
        assert_eq!(method(G::Carve), Some("system.open_settings"));
        assert_eq!(method(G::StartMenu), Some("system.start_menu"));
        assert_eq!(method(G::Launcher), Some("launcher.toggle"));
        assert_eq!(
            G::Settings.request().map(|(_, params)| params),
            Some(json!({}))
        );
        assert_eq!(
            G::Carve.request().map(|(_, params)| params),
            Some(json!({ "presentation": "carve" }))
        );
        assert!(G::Launcher.on_press() && !G::Settings.on_press() && !G::Carve.on_press());
    }

    #[test]
    fn the_options_of_a_module_decide_whether_it_answers() {
        use crate::calendar::Click;
        // Gloofy opens the Settings unless told not to: then it only winks.
        let brand = |options| declared(ChipKind::Brand, options);
        assert_eq!(brand(Value::Null).reaction(), Reaction::Control);
        let silent = brand(json!({ "left_click": "none" }));
        assert_eq!(silent.reaction(), Reaction::Inert);
        assert!(!silent.fills_chip());
        // A right click alone makes it a control too.
        assert_eq!(
            brand(json!({ "left_click": "none", "right_click": "carve" })).reaction(),
            Reaction::Control
        );
        // The clock answers with a Flyout or the Windows settings, not with `none`.
        let clock = |click| Module::DateTime {
            blocks: Vec::new(),
            calendar: crate::calendar::Options {
                click,
                ..crate::calendar::Options::default()
            },
            timer: Default::default(),
        };
        assert_eq!(clock(Click::Flyout).reaction(), Reaction::Control);
        assert_eq!(clock(Click::Tool).reaction(), Reaction::Control);
        assert_eq!(clock(Click::Nothing).reaction(), Reaction::Inert);
        // The foreground window: its controls answer, its title does not.
        let window = |controls| declared(ChipKind::ActiveWindow, json!({ "controls": controls }));
        assert_eq!(window(json!([])).reaction(), Reaction::Inert);
        assert_eq!(window(json!(["close"])).reaction(), Reaction::Parts);
        // Several controls, each with its own hover: the tray and the applications.
        assert_eq!(
            declared(ChipKind::Tray, Value::Null).reaction(),
            Reaction::Parts
        );
        assert_eq!(
            declared(ChipKind::Applications, Value::Null).reaction(),
            Reaction::Parts
        );
    }

    #[test]
    fn island_regions_follow_each_pill_in_physical_pixels() {
        let mut layout = Layout::default();
        let bounds = |x: f32, width: f32| {
            gpui::Bounds::new(gpui::point(px(x), px(6.)), gpui::size(px(width), px(24.)))
        };
        let pill = |bounds, radius| PillBounds { bounds, radius };
        layout.pills.insert((0, 0), pill(bounds(10., 60.), 999.));
        layout.pills.insert((2, 1), pill(bounds(300., 16.), 999.));
        let regions = island_regions(&layout, 1.5);
        assert_eq!(regions.len(), 2);
        assert_eq!((regions[0].left, regions[0].top), (15., 9.));
        assert_eq!((regions[0].right, regions[0].bottom), (105., 45.));
        // Pill shape: corners bounded to half the height, or to half the width of a narrow pill.
        assert_eq!(regions[0].radius_top_left, 18.);
        assert_eq!(regions[1].radius_bottom_right, 12.);
        // Each chip keeps the radius of its own module.
        layout.pills.insert((0, 0), pill(bounds(10., 60.), 4.));
        let regions = island_regions(&layout, 1.);
        assert_eq!(regions[0].radius_top_right, 4.);
        assert_eq!(regions[1].radius_top_right, 8., "the other keeps its pill");
    }

    #[test]
    fn active_window_options_follow_the_module_worker() {
        let module = Module::parse(&json!({ "type": "active_window", "options": {
            "controls": ["close", "bogus", "minimize", "close"],
            "max_length": 3, "ellipsis": "............", "show_icon": false,
            "monitor_exclusive": false,
        }}));
        assert_eq!(
            module,
            Module::ActiveWindow {
                show_icon: false,
                controls: vec!["close", "minimize"],
                max_length: 8,
                ellipsis: "........".into(),
                monitor_exclusive: false,
            }
        );
        let Module::ActiveWindow {
            show_icon,
            controls,
            max_length,
            ellipsis,
            monitor_exclusive,
        } = Module::parse(&json!({ "type": "active_window" }))
        else {
            panic!("active window module expected");
        };
        assert!(show_icon && monitor_exclusive && controls.is_empty());
        assert_eq!((max_length, ellipsis.as_str()), (80, "…"));
    }

    #[test]
    fn the_active_window_is_the_focused_one_on_this_monitor_unless_global() {
        let window = |id: i64, focused: bool, on_monitor: Option<bool>| {
            json!({ "id": id, "app_key": "a", "title": "Title", "minimized": false,
                    "focused": focused, "on_monitor": on_monitor })
        };
        let snapshot = json!({ "kind": "snapshot", "windows": [
            window(1, false, Some(true)),
            window(2, true, Some(false)),
        ]});
        assert_eq!(active_window(Some(&snapshot), true), None);
        assert_eq!(active_window(Some(&snapshot), false).map(|w| w.id), Some(2));
        assert_eq!(
            active_window(Some(&json!({ "kind": "removed", "id": 2 })), false),
            None
        );
        assert_eq!(active_window(None, false), None);
    }

    #[test]
    fn long_titles_are_cut_by_characters_then_ellipsis() {
        assert_eq!(shorten("Résumés", 8, "…"), "Résumés");
        assert_eq!(shorten("Résumés to read", 8, "…"), "Résumés …");
    }

    #[test]
    fn the_border_colour_follows_the_thickest_side() {
        let mut theme = crate::bar_theme::Theme {
            border_color: [
                loof_style::Rgba::new(1., 0., 0., 1.),
                loof_style::Rgba::new(0., 1., 0., 1.),
                loof_style::Rgba::new(0., 0., 1., 1.),
                loof_style::Rgba::new(1., 1., 0., 1.),
            ],
            border_width: [0., 0., 2., 0.],
            ..Default::default()
        };
        // Only the bottom carries a border.
        assert_eq!(thickest_border(&theme), theme.border_color[2]);
        theme.border_width = [4., 1., 2., 0.];
        assert_eq!(thickest_border(&theme), theme.border_color[0]);
        // No border: the bottom color, like the starting CSS.
        theme.border_width = [0.; 4];
        assert_eq!(thickest_border(&theme), theme.border_color[2]);
    }

    #[test]
    fn zones_follow_the_core_config() {
        let surface = json!({
            "start": [{ "type": "brand", "options": { "text": " Me ", "left_click": "none" } }],
            "center": [{ "type": "datetime", "options": {} }],
            "end": [
                { "type": "cpu", "options": { "leading": "icon", "value_display": "radial_gauge" } },
                { "type": "spacer", "options": { "width": 8 } },
                { "type": "toaster", "options": {} }
            ]
        });
        let [left, center, right] = zones(&surface);
        assert_eq!(
            left,
            [Module::Brand {
                text: "Me".into(),
                left: GloofyClick::None,
                right: GloofyClick::None,
                gloofy: crate::gloofy::Options::default(),
            }]
        );
        assert!(matches!(center[0], Module::DateTime { .. }));
        assert_eq!(
            right,
            [
                Module::Resource {
                    label: "CPU",
                    topic: "cpu",
                    gauge: Gauge {
                        icon: true,
                        display: ValueDisplay::Radial,
                        resource_monitor: false,
                        align: crate::popup::Align::End,
                    },
                },
                Module::Spacer(8.),
                Module::Unsupported("toaster".into())
            ]
        );
        assert_eq!(zones(&json!({})), [Vec::new(), Vec::new(), Vec::new()]);
    }

    /// A module in standby keeps its rank, draws nothing and subscribes to nothing; the next
    /// one is still named by its place in the declaration.
    #[test]
    fn a_module_in_standby_keeps_its_rank_and_draws_nothing() {
        let surface = json!({
            "end": [
                { "type": "cpu", "options": { "enabled": false } },
                { "type": "weather", "options": { "enabled": false } },
                { "type": "datetime", "options": { "enabled": false } },
                { "type": "bat", "options": { "enabled": true } },
                { "type": "brand", "options": { "text": "Me" } },
            ]
        });
        let [_, _, end] = zones(&surface);
        assert_eq!(end.len(), 5);
        assert_eq!(end[0], Module::Unsupported("standby".into()));
        assert_eq!(end[1], Module::Unsupported("standby".into()));
        assert_eq!(end[2], Module::Unsupported("standby".into()));
        assert_eq!(end[3], Module::Battery);
        assert!(matches!(end[4], Module::Brand { .. }));
        assert_eq!(end[0].chip_kind(), None);
        assert_eq!(end[0].reaction(), Reaction::Inert);
        // The same Module awake: it is the declaration that keeps it asleep, nothing else.
        assert!(!matches!(
            Module::parse(&json!({ "type": "cpu", "options": {} })),
            Module::Unsupported(_)
        ));
        assert_eq!(
            Module::parse(&json!({ "type": "spacer", "options": { "enabled": false } })),
            Module::Unsupported("standby".into())
        );
    }

    #[test]
    fn module_options_pick_glyphs_and_gauges_like_the_former_settings_bar() {
        let parse = |kind: &str, options: Value| {
            Module::parse(&json!({ "type": kind, "options": options }))
        };
        assert_eq!(
            parse(
                "vol",
                json!({ "leading": "icon", "value_display": "vertical_gauge" })
            ),
            Module::Volume(Gauge {
                icon: true,
                display: ValueDisplay::Vertical,
                resource_monitor: false,
                align: crate::popup::Align::End,
            })
        );
        assert_eq!(
            parse(
                "ram",
                json!({ "value_display": "bogus", "manager": "resource_monitor" })
            ),
            Module::Resource {
                label: "RAM",
                topic: "ram",
                gauge: Gauge {
                    icon: true,
                    display: ValueDisplay::Radial,
                    resource_monitor: true,
                    align: crate::popup::Align::End,
                },
            },
            "absent or unknown: the product defaults of the type"
        );
        assert_eq!(
            parse("net", json!({})),
            Module::Resource {
                label: "NET",
                topic: "net",
                gauge: Gauge {
                    icon: true,
                    display: ValueDisplay::Rate,
                    resource_monitor: false,
                    align: crate::popup::Align::End,
                },
            },
            "the live glyph and the rate"
        );
        assert_eq!(
            parse(
                "net",
                json!({ "value_display": "rate", "leading": "label" })
            ),
            Module::Resource {
                label: "NET",
                topic: "net",
                gauge: Gauge {
                    icon: false,
                    display: ValueDisplay::Rate,
                    resource_monitor: false,
                    align: crate::popup::Align::End,
                },
            }
        );
        assert_eq!(
            parse(
                "vol",
                json!({ "leading": "label", "value_display": "percentage" })
            ),
            Module::Volume(Gauge {
                icon: false,
                display: ValueDisplay::Percentage,
                resource_monitor: false,
                align: crate::popup::Align::End,
            })
        );
        // The history curve: CPU, RAM and NET have one; Disk and Volume keep their default.
        for kind in ["cpu", "ram", "net"] {
            let Module::Resource { gauge, .. } = parse(kind, json!({ "value_display": "graph" }))
            else {
                panic!("{kind} is a resource module");
            };
            assert_eq!(gauge.display, ValueDisplay::Graph, "{kind}");
        }
        assert_eq!(
            parse("disk", json!({ "value_display": "graph" })),
            Module::Resource {
                label: "DISK",
                topic: "disk",
                gauge: Gauge {
                    icon: true,
                    display: ValueDisplay::Radial,
                    resource_monitor: false,
                    align: crate::popup::Align::End,
                },
            }
        );
        assert_eq!(
            parse("vol", json!({ "value_display": "graph" })),
            Module::Volume(Gauge {
                icon: true,
                display: ValueDisplay::Vertical,
                resource_monitor: false,
                align: crate::popup::Align::End,
            })
        );
        // The config `design` is no longer read: the Theme's icon draws the button.
        assert_eq!(
            parse("start", json!({ "design": "gloofy" })),
            Module::Start {
                click: StartClick::StartMenu,
            }
        );
        // The click of the button is the Start menu unless the option says the Launcher.
        assert_eq!(
            parse("start", json!({ "click": "launcher" })),
            Module::Start {
                click: StartClick::Launcher,
            }
        );
        assert_eq!(
            parse("start", json!({ "click": "start_menu" })),
            parse("start", json!({}))
        );
        assert_eq!(
            parse("start", json!({ "click": "something else" })),
            parse("start", json!({}))
        );
        assert_eq!(StartClick::StartMenu.method(), "system.start_menu");
        assert_eq!(StartClick::Launcher.method(), "launcher.toggle");
        // With no Launcher open, a press on the button asks for it.
        assert!(StartClick::StartMenu.sends() && StartClick::Launcher.sends());
        assert_eq!(
            parse("systray", json!({ "chevron_position": "end" })),
            Module::Systray(crate::systray::Options {
                chevron_end: true,
                inline: true,
                collapsed: true,
                layout: crate::systray::Layout::default(),
                align: crate::popup::Align::End,
            })
        );
        assert_eq!(
            parse(
                "systray",
                json!({ "overflow_mode": "flyout", "collapsed": false })
            ),
            Module::Systray(crate::systray::Options {
                chevron_end: false,
                inline: false,
                collapsed: false,
                layout: crate::systray::Layout::default(),
                align: crate::popup::Align::End,
            })
        );
        let Module::Systray(tray) = parse("systray", json!({ "alignment": "center" })) else {
            panic!("systray is its own module");
        };
        assert_eq!(tray.align, crate::popup::Align::Center);
        // Nor does the system menu read it any more.
        assert_eq!(
            parse("system_menu", json!({ "design": "gloof_windows" })),
            parse("system_menu", json!({}))
        );
    }

    #[test]
    fn the_overflow_grid_wraps_within_its_width() {
        // 36 px cells 6 px apart within 420 - 40 px: nine columns at most.
        assert_eq!(overflow_grid(3, 36., 6.), (3, 1));
        assert_eq!(overflow_grid(20, 36., 6.), (9, 3));
        assert_eq!(overflow_grid(0, 36., 6.), (1, 1));
    }

    #[test]
    fn the_arrows_follow_the_columns_of_the_overflow_grid() {
        use crate::popup::nav::{Key, Nav, Press};
        // 20 cells in 9 columns: the last row holds two cells.
        let (columns, _) = overflow_grid(20, 36., 6.);
        let cells = [true; 20];
        let mut nav = Nav::default();
        // The first key only shows the focus.
        assert_eq!(
            nav.press_grid(Key::Below, &cells, columns, false),
            Press::Moved
        );
        assert_eq!(nav.current(), Some(0));
        assert_eq!(
            nav.press_grid(Key::Below, &cells, columns, false),
            Press::Moved
        );
        assert_eq!(nav.current(), Some(9));
        // The partial last row wraps the column of the cell 18.
        assert_eq!(
            nav.press_grid(Key::Below, &cells, columns, false),
            Press::Moved
        );
        assert_eq!(nav.current(), Some(18));
        assert_eq!(
            nav.press_grid(Key::Below, &cells, columns, false),
            Press::Moved
        );
        assert_eq!(nav.current(), Some(0));
        assert_eq!(
            nav.press_grid(Key::Forward, &cells, columns, false),
            Press::Moved
        );
        assert_eq!(nav.current(), Some(1));
        assert_eq!(
            nav.press_grid(Key::Activate, &cells, columns, false),
            Press::Activate(1)
        );
    }

    #[test]
    fn a_resource_or_volume_chip_hands_its_alignment_to_its_flyout() {
        let module = |kind: &str, options: Value| {
            Module::parse(&json!({ "type": kind, "options": options }))
        };
        for kind in ["cpu", "ram", "disk", "net", "vol"] {
            assert_eq!(
                module(kind, json!({ "alignment": "start" })).flyout_options(),
                json!({ "alignment": "start" }),
                "{kind}"
            );
            assert_eq!(
                module(kind, json!({})).flyout_options(),
                json!({ "alignment": "end" }),
                "{kind}"
            );
        }
        assert_eq!(module("label", json!({})).flyout_options(), Value::Null);
    }

    /// The sample of a kind comes from the module of the best rank (the clock's calendar, then
    /// the volume, the network…), the first one in the order of the zones among equals; a module in
    /// standby and one whose click opens a tool or nothing show none. The fullscreen notifications
    /// are the sample of the Overlay.
    #[test]
    fn a_sample_comes_from_the_module_of_the_best_rank() {
        use loof_ipc::pick::SampleKind;
        let module = |kind: &str, options: Value| {
            Module::parse(&json!({ "type": kind, "options": options }))
        };
        let zones = [
            vec![module("cpu", json!({})), module("label", json!({}))],
            vec![module("datetime", json!({ "click": "tool" }))],
            vec![
                module("vol", json!({})),
                module("notifications", json!({})),
                module("vol", json!({})),
            ],
        ];
        let none = std::collections::HashSet::new();
        assert_eq!(
            sample_spot_in(&zones, &none, SampleKind::Flyout).as_deref(),
            Some("bar-2-0"),
            "the volume before the CPU, the first volume of two; the clock opens a tool"
        );
        assert_eq!(
            sample_spot_in(&zones, &none, SampleKind::Panel).as_deref(),
            Some("bar-2-1")
        );
        assert_eq!(sample_spot_in(&zones, &none, SampleKind::Launcher), None);
        // A system menu set to open in an Overlay is the Overlay's sample.
        let menu = [
            vec![module("system_menu", json!({ "popup_surface": "overlay" }))],
            Vec::new(),
            Vec::new(),
        ];
        assert_eq!(
            sample_spot_in(&menu, &none, SampleKind::Overlay).as_deref(),
            Some("bar-0-0")
        );
        // Both volumes open Quick Settings instead: the CPU is left.
        let direct = std::collections::HashSet::from(["bar-2-0".to_owned(), "bar-2-2".to_owned()]);
        assert_eq!(
            sample_spot_in(&zones, &direct, SampleKind::Flyout).as_deref(),
            Some("bar-0-0")
        );
        let clock = [vec![module("datetime", json!({}))], Vec::new(), Vec::new()];
        assert_eq!(
            sample_spot_in(&clock, &none, SampleKind::Flyout).as_deref(),
            Some("bar-0-0")
        );
        for (kind, options) in [
            ("datetime", json!({ "click": "none" })),
            ("datetime", json!({ "enabled": false })),
            ("bat", json!({})),
        ] {
            assert_eq!(
                module(kind, options.clone()).sample(false),
                None,
                "{kind} {options}"
            );
        }
        assert_eq!(
            module("notifications", json!({ "popup_surface": "flyout" })).sample(false),
            Some((SampleKind::Flyout, 6))
        );
        assert_eq!(
            module("notifications", json!({ "popup_surface": "overlay" })).sample(false),
            Some((SampleKind::Overlay, 0))
        );
    }

    #[test]
    fn notifications_open_in_an_end_aligned_panel_unless_configured() {
        assert_eq!(
            Module::parse(&json!({ "type": "notifications" })),
            Module::Notifications {
                surface: crate::popup_theme::Kind::Panel,
                align: crate::popup::Align::End,
            }
        );
        assert_eq!(
            Module::parse(&json!({ "type": "notifications", "options": {
                "popup_surface": "flyout", "alignment": "center"
            } })),
            Module::Notifications {
                surface: crate::popup_theme::Kind::Flyout,
                align: crate::popup::Align::Center,
            }
        );
    }

    #[test]
    fn the_volume_wheel_steps_by_notch_and_carries_the_rest() {
        assert_eq!(wheel_steps(119.), (0, 119.));
        assert_eq!(wheel_steps(250.), (2, 10.));
        assert_eq!(wheel_steps(-130.), (-1, -10.));
        assert_eq!(wheel_steps(2_000.).0, 5);
    }

    #[test]
    fn notifications_read_the_snapshot_and_size_the_panel() {
        use loof_ipc::notifications::AccessStatus;
        let snapshot = json!({ "kind": "snapshot", "access": "granted", "items": [
            { "id": 3, "app": "teams", "launchable": true, "app_name": "Teams", "title": "Hello" }
        ] });
        let (access, items) = notifications(Some(&snapshot));
        assert_eq!(access, AccessStatus::Granted);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "Hello");
        assert_eq!(
            notifications(Some(&json!({ "kind": "other" }))),
            (AccessStatus::Unspecified, Vec::new())
        );
        assert_eq!(notifications(None).1.len(), 0);
        assert_eq!(notifications_height(0), 40. + 64. + 12.);
        assert_eq!(notifications_height(50), 480.);
    }

    #[test]
    fn dismissals_stay_hidden_until_the_core_drops_them() {
        let mut dismissed: std::collections::HashSet<u32> = [1, 2, 3].into();
        // The core republishes before having removed notification 2: it stays hidden.
        confirm_dismissed(&mut dismissed, &[2, 7]);
        assert_eq!(dismissed, [2].into());
        confirm_dismissed(&mut dismissed, &[7]);
        assert!(dismissed.is_empty());
    }

    #[test]
    fn alt_click_toggles_a_pin_at_the_end() {
        let pinned = vec!["discord".to_owned(), "steam".to_owned()];
        assert_eq!(toggle_pin(&pinned, "discord"), ["steam"]);
        assert_eq!(toggle_pin(&pinned, "obs"), ["discord", "steam", "obs"]);
    }

    #[test]
    fn resource_texts_match_the_former_settings_chips() {
        assert_eq!(
            resource_text("cpu", Some(&json!({ "pct": 12.4 }))),
            Some("12%".into())
        );
        assert_eq!(resource_text("cpu", None), Some("—%".into()));
        assert_eq!(
            resource_text("net", Some(&json!({ "pct": 3, "online": false }))),
            Some("offline".into())
        );
        assert_eq!(
            resource_text("bat", Some(&json!({ "present": false, "pct": null }))),
            None
        );
        assert_eq!(resource_text("bat", None), None);
        assert_eq!(
            resource_text(
                "bat",
                Some(&json!({ "present": true, "pct": 80, "ac": true }))
            ),
            Some("80% ⚡".into())
        );
        assert_eq!(
            resource_text("vol", Some(&json!({ "pct": 40, "muted": true }))),
            Some("muted".into())
        );
        assert_eq!(
            resource_text("vol", Some(&json!({ "pct": 40, "muted": false }))),
            Some("40%".into())
        );
    }

    /// A style that sets one length and one colour of the Bar.
    fn style_with(padding: f32, background: loof_style::Rgba) -> loof_style::Style {
        use loof_registry::ids;
        let resolved = |value| loof_style::Resolved {
            value,
            origin: loof_style::Origin::Theme,
        };
        let mut style = loof_style::Style::default();
        style.values.insert(
            ids::BAR_FRAME_PADDING_TOP.to_owned(),
            resolved(loof_style::Value::Length(padding)),
        );
        style.values.insert(
            ids::BAR_BACKGROUND_COLOR.to_owned(),
            resolved(loof_style::Value::Color(background)),
        );
        style
    }

    const BLUE: loof_style::Rgba = loof_style::Rgba::new(0., 0., 1., 1.);
    const RED: loof_style::Rgba = loof_style::Rgba::new(1., 0., 0., 1.);

    fn at(start: Instant, ms: u64) -> Instant {
        start + std::time::Duration::from_millis(ms)
    }

    fn quiet_bar() -> Bar {
        let (commands, _receiver) = std::sync::mpsc::channel();
        Bar::new(
            loof_ipc::SurfaceId::new_public("bar").expect("surface id"),
            crate::theme_captures::icons(),
            commands,
            false,
        )
    }

    fn labels(names: &[&str]) -> [Vec<Module>; 3] {
        [
            names
                .iter()
                .map(|name| Module::Label((*name).to_owned()))
                .collect(),
            Vec::new(),
            Vec::new(),
        ]
    }

    fn uid_of(bar: &Bar, name: &str) -> u64 {
        bar.shown[0]
            .iter()
            .find(|slot| slot.module == Module::Label(name.to_owned()))
            .map(|slot| slot.uid)
            .expect("a slot")
    }

    fn assert_live_is_declared(bar: &Bar) {
        for zone in 0..3 {
            let live: Vec<&Module> = bar.shown[zone]
                .iter()
                .filter(|slot| slot.live)
                .map(|slot| &slot.module)
                .collect();
            assert_eq!(live, bar.zones[zone].iter().collect::<Vec<_>>());
        }
    }

    /// A Bar that shows `names`, settled, and the instant after.
    fn bar_showing(names: &[&str]) -> (Bar, Instant) {
        let mut bar = quiet_bar();
        let start = Instant::now();
        bar.recompose(labels(names), true, start);
        (bar, start)
    }

    #[test]
    fn what_a_zone_displays_follows_what_is_declared() {
        let (mut bar, start) = bar_showing(&["a", "b", "c"]);
        let mut now = start;
        for declared in [
            vec!["a", "b", "c", "d"],
            vec!["a", "c", "d"],
            vec!["d", "c", "a"],
            vec!["d", "x", "a"],
            vec![],
        ] {
            now += Duration::from_millis(10);
            bar.recompose(labels(&declared), false, now);
            assert_eq!(bar.zones, labels(&declared));
            assert_live_is_declared(&bar);
        }
    }

    #[test]
    fn a_change_of_settings_is_neither_an_entrance_nor_an_exit() {
        let (mut bar, start) = bar_showing(&["a", "b", "c"]);
        let uid = uid_of(&bar, "b");
        bar.recompose(labels(&["a", "B", "c"]), false, start);
        assert_eq!(bar.shown[0].len(), 3);
        assert_eq!(uid_of(&bar, "B"), uid);
        assert!(!bar.settle_presence(start));
    }

    #[test]
    fn an_immediate_configuration_leaves_no_ghost_and_nothing_running() {
        let (mut bar, start) = bar_showing(&["a", "b", "c"]);
        bar.recompose(labels(&["a", "z"]), true, start);
        assert_eq!(bar.shown[0].len(), 2);
        assert!(bar.shown[0].iter().all(|slot| slot.live));
        assert!(!bar.settle_presence(start));
        assert_live_is_declared(&bar);
    }

    #[test]
    fn a_module_that_goes_is_drawn_until_its_presence_is_gone() {
        let (mut bar, start) = bar_showing(&["a", "b"]);
        let mut declared = labels(&["a"]);
        declared[0].push(Module::Separator);
        bar.recompose(declared, false, start);
        // `b` goes and a Separator comes: both are drawn, and both move.
        assert_eq!(bar.shown[0].len(), 3);
        assert!(bar.settle_presence(at(start, 100)));
        assert_eq!(bar.shown[0].len(), 3);
        assert!(!bar.settle_presence(at(start, 400)));
        assert_eq!(bar.shown[0].len(), 2, "no ghost is left");
        assert_live_is_declared(&bar);
    }

    #[test]
    fn a_module_that_comes_back_while_it_goes_keeps_its_slot_and_does_not_jump() {
        let (mut bar, start) = bar_showing(&["a", "b"]);
        let uid = uid_of(&bar, "b");
        bar.recompose(labels(&["a"]), false, start);
        let slot = |bar: &Bar| bar.shown[0].iter().find(|slot| slot.uid == uid).cloned();
        let mid = at(start, 120);
        let before = slot(&bar).expect("still drawn").presence.levels(mid);
        assert!(!slot(&bar).is_some_and(|slot| slot.live));
        bar.recompose(labels(&["a", "b"]), false, mid);
        let after = slot(&bar).expect("kept");
        assert!(after.live);
        assert_eq!(after.presence.levels(mid), before);
        assert_eq!(uid_of(&bar, "b"), uid);
        assert_live_is_declared(&bar);
        // And it settles back where it was.
        assert!(!bar.settle_presence(at(mid, 400)));
        assert_eq!(bar.shown[0].len(), 2);
    }

    #[test]
    fn the_fold_of_a_module_follows_it_when_a_neighbour_goes() {
        let (mut bar, start) = bar_showing(&["x", "a", "b"]);
        bar.fits.insert("bar-0-2".to_owned(), 3);
        bar.fits.insert("bar-0-0".to_owned(), 7);
        bar.recompose(labels(&["a", "b"]), false, start);
        assert_eq!(bar.fits.get("bar-0-1"), Some(&3));
        assert_eq!(
            bar.fits.len(),
            1,
            "the fold of the one that left is dropped"
        );
        // A change of settings drops it: the options may no longer fit it.
        bar.recompose(labels(&["a", "B"]), false, start);
        assert!(bar.fits.is_empty());
    }

    /// A Bar at rest on a first style, and the instant a second one arrives.
    fn bar_with_a_second_style() -> (
        Bar,
        Instant,
        crate::bar_theme::Theme,
        crate::bar_theme::Theme,
    ) {
        let mut bar = quiet_bar();
        let (first, second) = (style_with(4., BLUE), style_with(12., RED));
        let start = Instant::now();
        bar.set_style_at(&first, true, start);
        assert!(!bar.styling, "the first style lands at once");
        bar.set_style_at(&second, false, start);
        (
            bar,
            start,
            crate::bar_theme::Theme::from_style(&first),
            crate::bar_theme::Theme::from_style(&second),
        )
    }

    #[test]
    fn a_thickness_change_stays_between_its_ends_and_lands_on_the_target() {
        for (from, to) in [(32., 42.), (42., 32.)] {
            let mut bar = quiet_bar();
            let start = Instant::now();
            assert_eq!(
                bar.begin_span(from, to, false, start),
                Some(42.),
                "the window holds the larger end"
            );
            let span = bar.span.expect("a span");
            assert_eq!(span.value(start), from);
            for ms in (0..=420).step_by(5) {
                let value = span.value(at(start, ms));
                assert!(
                    (32.0..=42.0).contains(&value),
                    "{value} at {ms} ms never leaves the two ends"
                );
            }
            assert_eq!(span.value(at(start, 340)), to, "exactly the target");
            assert_eq!(span.value(at(start, 900)), to);
            assert!(span.running(at(start, 100)) && !span.running(at(start, 340)));
        }
    }

    #[test]
    fn a_thickness_change_in_flight_restarts_from_what_is_displayed() {
        let mut bar = quiet_bar();
        let start = Instant::now();
        bar.begin_span(32., 42., false, start);
        let displayed = bar.span.unwrap().value(at(start, 120));
        assert!(displayed > 32. && displayed < 42.);
        // The configuration still says 32 as its old end: the displayed value is the start.
        let held = bar.begin_span(32., 36., false, at(start, 120));
        assert_eq!(
            bar.span.unwrap().value(at(start, 120)),
            displayed,
            "no jump"
        );
        assert_eq!(held, Some(displayed.max(36.)));
        assert_eq!(bar.span.unwrap().value(at(start, 900)), 36.);
    }

    #[test]
    fn an_instant_thickness_change_plays_nothing() {
        let mut bar = quiet_bar();
        let start = Instant::now();
        bar.begin_span(32., 42., false, start);
        // A live edit, the first configuration, reduced motion, or another edge: all `instant`.
        assert_eq!(bar.begin_span(42., 36., true, at(start, 50)), None);
        assert!(bar.span.is_none() && bar.painted.is_none());
        // Already there: nothing to play.
        assert_eq!(bar.begin_span(36., 36., false, at(start, 60)), None);
        // The entrance of the shell owns the pose.
        bar.entrance.cloaked = true;
        assert_eq!(bar.begin_span(32., 42., false, at(start, 70)), None);
        assert!(bar.span.is_none());
    }

    #[test]
    fn a_thickness_change_shares_the_clock_of_a_style_change_of_the_same_save() {
        // The style arrives first, the thickness a few ms later.
        let (mut bar, start, _, _) = bar_with_a_second_style();
        bar.begin_span(32., 42., false, at(start, 8));
        assert_eq!(bar.span.unwrap().start(), start);
        // The thickness arrives first, the style a few ms later.
        let mut bar = quiet_bar();
        let (first, second) = (style_with(4., BLUE), style_with(12., RED));
        bar.set_style_at(&first, true, start);
        bar.begin_span(32., 42., false, start);
        bar.set_style_at(&second, false, at(start, 8));
        assert_eq!(bar.style.started_at(), start);
        // Far apart: each has its own.
        let mut bar = quiet_bar();
        bar.set_style_at(&first, true, start);
        bar.set_style_at(&second, false, start);
        bar.begin_span(32., 42., false, at(start, 120));
        assert_eq!(bar.span.unwrap().start(), at(start, 120));
    }

    #[test]
    fn the_band_reads_the_painted_thickness_while_it_changes() {
        let (bar, ..) = bar_with_a_second_style();
        let theme = &bar.theme;
        // Mid-course: 37 of a band that goes from 32 to 42.
        assert!((usable_height(theme, 37.) - (usable_height(theme, 42.) - 5.)).abs() < 1e-4);
        assert!((pill_height(theme, 37.) - (pill_height(theme, 42.) - 5.)).abs() < 1e-4);
        // At rest nothing is painted apart from the window: the same values.
        assert_eq!(bar.painted, None);
        // The plate stays against the Bar's edge.
        assert_eq!(plate_origin(true, 42., 37.), 0.);
        assert_eq!(plate_origin(false, 42., 37.), 5.);
        assert_eq!(plate_origin(false, 42., 42.), 0.);
    }

    #[test]
    fn the_plate_never_outgrows_its_window_and_fills_it_again_once_settled() {
        let start = Instant::now();
        let grow = crate::tween::Span::new(32., 42., start);
        // The window has not grown yet: the plate is clipped to it, not painted beyond.
        assert_eq!(span_step(&grow, 32., at(start, 200)).height, 32.);
        let shrink = crate::tween::Span::new(42., 32., start);
        let step = span_step(&shrink, 42., at(start, 100));
        assert!(step.running && !step.settled && step.height < 42. && step.height > 32.);
        // Over, the window not yet back at its size: the plate stays at the target.
        let step = span_step(&shrink, 42., at(start, 400));
        assert_eq!(
            (step.height, step.running, step.settled),
            (32., false, false)
        );
        // The window is at its final size: the plate fills it, as at rest.
        assert!(span_step(&shrink, 32., at(start, 450)).settled);
        assert!(span_step(&grow, 42., at(start, 400)).settled);
    }

    /// A Bar that hides slides toward its own edge until nothing of it is on screen, and is
    /// where it was while it is out.
    #[test]
    fn a_bar_that_hides_leaves_the_screen_by_its_own_edge() {
        let now = Instant::now();
        let mut bar = quiet_bar();
        assert_eq!(bar.hide_offset(now, 44.), 0.);
        bar.slide = crate::tween::Transition::at_rest(1.);
        assert!(bar.top);
        assert!(bar.hide_offset(now, 44.) <= -44., "past the top edge");
        bar.top = false;
        assert!(bar.hide_offset(now, 44.) >= 44., "past the bottom edge");
        // Halfway, half of the travel: the band is still partly on screen.
        assert_eq!(hide_travel(0.5, 44.), (44. + HIDE_PAST) / 2.);
    }

    /// The declaration the core pushes carries the auto-hide of a Bar as it does a Dock's.
    #[test]
    fn the_auto_hide_of_a_declaration_is_read_for_a_bar() {
        use crate::dock::AutoHide;
        assert_eq!(AutoHide::declared(&json!({ "edge": "top" })), None);
        assert_eq!(
            AutoHide::declared(&json!({ "auto_hide": false })),
            Some(None)
        );
        assert_eq!(
            AutoHide::declared(&json!({ "auto_hide": true, "auto_hide_delay": 300 })),
            Some(Some(AutoHide {
                delay_ms: 300,
                wake_px: 4,
                wake_delay_ms: 50,
            }))
        );
    }

    /// With a background per zone, the glass follows each zone that draws something, and an
    /// empty zone carries none.
    #[test]
    fn the_glass_of_a_bar_that_fits_its_content_follows_each_filled_zone() {
        let bounds = |x: f32, width: f32| gpui::Bounds {
            origin: gpui::point(px(x), px(4.)),
            size: gpui::size(px(width), px(36.)),
        };
        let layout = Layout {
            zones: [
                Some(bounds(0., 1_920.)),
                Some(bounds(8., 200.)),
                Some(bounds(900., 0.)),
                Some(bounds(1_600., 312.)),
            ],
            ..Default::default()
        };
        let regions = zone_regions(&layout, [true, false, true], [12., 12., 40., 40.], 1.5);
        assert_eq!(regions.len(), 2, "the empty center carries no glass");
        assert_eq!((regions[0].left, regions[0].right), (12., 312.));
        assert_eq!((regions[0].top, regions[0].bottom), (6., 60.));
        assert_eq!((regions[1].left, regions[1].right), (2_400., 2_868.));
        // A radius never exceeds half the capsule.
        assert_eq!(regions[0].radius_top_left, 18.);
        assert_eq!(regions[0].radius_bottom_right, 27.);
    }

    #[test]
    fn a_bar_at_rest_paints_the_window() {
        let bar = quiet_bar();
        assert!(bar.span.is_none() && bar.painted.is_none());
    }

    #[test]
    fn a_bar_blends_a_style_change_then_lands_exactly_on_the_target() {
        let (mut bar, start, from, to) = bar_with_a_second_style();
        assert_eq!(bar.theme, from, "nothing moved at the instant it arrives");
        assert!(bar.refresh_style(at(start, 120)), "frames while it blends");
        assert!(bar.theme.padding[0] > from.padding[0] && bar.theme.padding[0] < to.padding[0]);
        let shown = bar.theme.background;
        assert!(shown.r > from.background.r && shown.r < to.background.r);
        assert!(shown.b < from.background.b && shown.b > to.background.b);
        assert!(!bar.refresh_style(at(start, 340)), "no frame at rest");
        assert_eq!(bar.theme, to);
        assert!(!bar.styling);
        assert!(!bar.refresh_style(at(start, 400)));
    }

    #[test]
    fn an_immediate_style_lands_at_once_on_a_bar_even_in_flight() {
        let (mut bar, start, _, to) = bar_with_a_second_style();
        bar.refresh_style(at(start, 120));
        // The same target again, but immediate: what was in flight toward it is over.
        bar.set_style_at(&style_with(12., RED), true, at(start, 120));
        assert_eq!(bar.theme, to);
        assert!(!bar.styling);
        bar.set_style_at(&style_with(30., BLUE), true, at(start, 130));
        assert_eq!(bar.theme.padding[0], 30.);
    }

    #[test]
    fn a_style_in_flight_on_a_bar_never_jumps_when_another_arrives() {
        let (mut bar, start, _, _) = bar_with_a_second_style();
        bar.refresh_style(at(start, 120));
        let before = bar.theme.clone();
        let green = loof_style::Rgba::new(0., 1., 0., 1.);
        bar.set_style_at(&style_with(8., green), false, at(start, 120));
        assert_eq!(bar.theme, before);
        assert!(bar.styling);
        bar.refresh_style(at(start, 120 + 340));
        assert_eq!(bar.theme.padding[0], 8.);
    }

    #[test]
    fn a_style_change_lands_at_once_while_the_bar_is_still_cloaked() {
        let mut bar = quiet_bar();
        bar.set_entrance(crate::entrance::Scene {
            cloaked: true,
            clock: None,
        });
        bar.set_style_at(&style_with(9., BLUE), false, Instant::now());
        assert_eq!(bar.theme.padding[0], 9.);
        assert!(!bar.styling);
    }
}

#[cfg(test)]
#[path = "bar_over.rs"]
mod over_proof;

#[cfg(test)]
#[path = "bar_liquid_proof.rs"]
mod liquid_proof;
