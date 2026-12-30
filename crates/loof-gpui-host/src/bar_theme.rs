//! Appearance of the GPUI Bar taken from the typed style resolved by the core (L3 registry), like
//! `dock_theme` for the Dock: the renderer reads no CSS and each missing token keeps
//! the starting Gloof value.

use loof_style::artwork::GloofIcon;
use loof_style::{IconKey, IconPack, Rgba, Shadow, Style, bar};

use crate::dock_theme::faded;
use crate::tween::{self, Blend, Mix};

/// Icon pack of each module whose glyph a pack can draw, resolved once per `ToUi::Style`
/// from `modules.<type>.icon.pack`, each of which inherits `icons.pack`; and the free icon a module
/// draws in place of every glyph of its pack (`modules.<type>.icon`). The same keys for a module in
/// a Bar or in a Dock: each reads what its slice holds, and a module a Dock cannot hold keeps
/// gloof's there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IconPacks {
    pub free: FreeIcons,
    pub buttons: ButtonIcons,
    pub cpu: IconPack,
    pub ram: IconPack,
    pub disk: IconPack,
    pub net: IconPack,
    pub vol: IconPack,
    pub notifications: IconPack,
    /// The transport controls of Media.
    pub media: IconPack,
    /// The conditions of Weather.
    pub weather: IconPack,
}

/// The free icon of each module that has glyphs: one icon for every state of the module. Date &
/// time has no glyph of its own: its free icon is one before its text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FreeIcons {
    pub cpu: Option<IconKey>,
    pub ram: Option<IconKey>,
    pub disk: Option<IconKey>,
    pub net: Option<IconKey>,
    pub vol: Option<IconKey>,
    pub notifications: Option<IconKey>,
    pub datetime: Option<IconKey>,
}

/// The icons of the Start and System menu buttons and of the System menu's actions, read by the
/// Bar and by the Dock from `modules.start.icon`, `modules.system-menu.icon` (and its pack) and
/// `modules.system-menu.action-icon.<id>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ButtonIcons {
    /// The Start button's free icon: none is the Windows mark in the Theme colour. No pack draws it.
    pub start: Option<IconKey>,
    /// The System menu button's free icon: none is the `power` role of [`ButtonIcons::system_menu_pack`].
    pub system_menu: Option<IconKey>,
    /// The pack of the System menu: its button's `power` and its actions' `system.<id>` roles.
    pub system_menu_pack: IconPack,
    /// The free icon of each action of the System menu, in the order of [`ACTION_IDS`]: none is the
    /// action's role in the System menu's pack.
    pub actions: [Option<IconKey>; 5],
}

/// The size of the text of each module in a Bar (`modules.<type>.text-size`), resolved once
/// per style. Every type inherits `modules.common.text-size` through the registry, so a type that
/// sets nothing reads the common size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextSizes {
    /// `All modules` (`modules.common.text-size`): the size the Bar gives its whole band.
    pub common: f32,
    kinds: [f32; ChipKind::ALL.len()],
}

/// The size the Bar always drew its text at at first.
const TEXT_SIZE: f32 = 13.;

impl Default for TextSizes {
    fn default() -> Self {
        Self {
            common: TEXT_SIZE,
            kinds: [TEXT_SIZE; ChipKind::ALL.len()],
        }
    }
}

impl TextSizes {
    /// The module types that draw text: the `types` of `modules.common.text-size`. The others
    /// (Applications, Systray, Start, System menu, Notifications) draw icons, and keep the common
    /// size for whatever text they inherit.
    pub const KINDS: [ChipKind; 19] = [
        ChipKind::DateTime,
        ChipKind::Brand,
        ChipKind::Label,
        ChipKind::ActiveWindow,
        ChipKind::Cpu,
        ChipKind::Ram,
        ChipKind::Disk,
        ChipKind::Net,
        ChipKind::Bat,
        ChipKind::Vol,
        ChipKind::Media,
        ChipKind::WindowsUpdate,
        ChipKind::Privacy,
        ChipKind::Language,
        ChipKind::Mic,
        ChipKind::Gpu,
        ChipKind::Bluetooth,
        ChipKind::Brightness,
        ChipKind::Weather,
    ];

    pub fn read(read: &crate::style_reader::Reader) -> Self {
        // A size of zero draws nothing and collapses the line it sizes: the registry's minimum
        // guards the editor, this guards a hand-written Theme.
        let size = |id: &str, fallback: f32| read.length(id, fallback).max(1.);
        let common = size(loof_registry::ids::MODULES_COMMON_TEXT_SIZE, TEXT_SIZE);
        let mut sizes = Self {
            common,
            kinds: [common; ChipKind::ALL.len()],
        };
        for kind in Self::KINDS {
            sizes.kinds[kind as usize] =
                size(&format!("modules.{}.text-size", kind.registry_id()), common);
        }
        sizes
    }

    /// The size `kind` draws its text at.
    pub fn of(&self, kind: ChipKind) -> f32 {
        self.kinds[kind as usize]
    }
}

/// The colour each module paints its icon in (`modules.<type>.icon-color`), resolved once per
/// style. `None` is `auto`: the icon keeps the look it has (the ink of its place, and the Theme
/// primary for the drawings of gloof). A colour paints it whole, in every state of the module.
///
/// The Bar and the Dock both hold one: the registry's consumers are per parameter, and the type axis
/// copies them from `modules.common.icon-color`, so each reads the whole family. Only the Start and
/// System menu buttons are drawn by both.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct IconInks {
    /// `All modules` (`modules.common.icon-color`), the parent of every module's own.
    pub common: Option<Rgba>,
    kinds: [Option<Rgba>; ChipKind::ALL.len()],
}

impl IconInks {
    /// The module types whose glyph is one ink: the `types` of `modules.common.icon-color`. The
    /// others draw no icon of that kind (the Applications' own icons, the Media cover), or a
    /// semantic colour (Privacy's warning, the Windows update's restart, the Date & time ring). Of
    /// Media it is the playback controls, and of Date & time its icon. The Tray has none: its
    /// icons, gloof's included, are bitmaps that `Icon treatment` recolors.
    pub const KINDS: [ChipKind; 16] = [
        ChipKind::Start,
        ChipKind::SystemMenu,
        ChipKind::Notifications,
        ChipKind::Cpu,
        ChipKind::Ram,
        ChipKind::Disk,
        ChipKind::Net,
        ChipKind::Vol,
        ChipKind::Mic,
        ChipKind::Gpu,
        ChipKind::Bluetooth,
        ChipKind::Brightness,
        ChipKind::Weather,
        ChipKind::Language,
        ChipKind::Media,
        ChipKind::DateTime,
    ];

    pub fn read(read: &crate::style_reader::Reader) -> Self {
        let mut inks = Self {
            common: read.auto_color(loof_registry::ids::MODULES_COMMON_ICON_COLOR),
            ..Self::default()
        };
        for kind in Self::KINDS {
            inks.kinds[kind as usize] =
                read.auto_color(&format!("modules.{}.icon-color", kind.registry_id()));
        }
        inks
    }

    /// The colour `kind` paints its icon in; `None` is auto.
    pub fn of(&self, kind: ChipKind) -> Option<Rgba> {
        self.kinds[kind as usize]
    }

    /// The ink of a glyph of `kind`: the colour, or `auto`'s `ink` (what the glyph has today).
    pub fn ink(&self, kind: ChipKind, ink: Rgba) -> Rgba {
        self.of(kind).unwrap_or(ink)
    }

    /// The palette and the ink to draw an icon of `kind` with. A colour takes the ink of the
    /// monochrome icons and the Theme primary of the drawings of gloof; `auto` leaves both as they
    /// are. The Windows mark has no primary, so it keeps its blue either way.
    pub fn paint(
        &self,
        kind: ChipKind,
        palette: crate::glyphs::Palette,
        ink: Rgba,
    ) -> (crate::glyphs::Palette, Rgba) {
        match self.of(kind) {
            Some(color) => (
                crate::glyphs::Palette {
                    primary: color,
                    ..palette
                },
                color,
            ),
            None => (palette, ink),
        }
    }
}

/// The actions of the System menu, in the order of [`ButtonIcons::actions`].
pub const ACTION_IDS: [&str; 5] = ["lock", "sleep", "sign_out", "restart", "shutdown"];

impl Default for ButtonIcons {
    fn default() -> Self {
        Self {
            start: None,
            system_menu: None,
            system_menu_pack: IconPack::Gloof,
            actions: [None; 5],
        }
    }
}

/// What a Start or System menu button draws: the Face a style resolves to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Face {
    /// A drawing of gloof's own (`gloof:windows-colored`, the Gloof power…).
    Gloof(GloofIcon),
    /// A free icon of a catalogue.
    Icon(IconKey),
    /// The `power` role of a pack that has files (Lucide, Fluent, Phosphor).
    Pack(IconPack),
}

impl Face {
    fn of_icon(key: IconKey) -> Self {
        key.gloof_icon().map_or(Self::Icon(key), Self::Gloof)
    }

    /// The Gloofy tile, which a button draws at the size of its cell.
    pub fn is_tile(self) -> bool {
        self == Self::Gloof(GloofIcon::Gloofy)
    }

    /// The Windows mark, which a button draws smaller than its cell.
    pub fn is_mark(self) -> bool {
        matches!(
            self,
            Self::Gloof(GloofIcon::Windows | GloofIcon::WindowsColored)
        )
    }
}

impl ButtonIcons {
    /// The buttons of a Status bar: its own variation of each setting (`bar.modules.*`), which
    /// follows the module's until the Bars or this Bar set their own.
    pub fn read(read: &crate::style_reader::Reader, base: Self) -> Self {
        use loof_registry::ids;
        Self {
            start: read.icon_key(ids::BAR_MODULES_START_ICON),
            system_menu: read.icon_key(ids::BAR_MODULES_SYSTEM_MENU_ICON),
            system_menu_pack: read.icon_pack(
                ids::BAR_MODULES_SYSTEM_MENU_ICON_PACK,
                base.system_menu_pack,
            ),
            actions: [
                ids::BAR_MODULES_SYSTEM_MENU_ACTION_ICON_LOCK,
                ids::BAR_MODULES_SYSTEM_MENU_ACTION_ICON_SLEEP,
                ids::BAR_MODULES_SYSTEM_MENU_ACTION_ICON_SIGN_OUT,
                ids::BAR_MODULES_SYSTEM_MENU_ACTION_ICON_RESTART,
                ids::BAR_MODULES_SYSTEM_MENU_ACTION_ICON_SHUTDOWN,
            ]
            .map(|id| read.icon_key(id)),
        }
    }

    /// The buttons of a Dock: the same settings, in the Dock's variation (`dock.modules.*`).
    pub fn read_dock(read: &crate::style_reader::Reader, base: Self) -> Self {
        use loof_registry::ids;
        Self {
            start: read.icon_key(ids::DOCK_MODULES_START_ICON),
            system_menu: read.icon_key(ids::DOCK_MODULES_SYSTEM_MENU_ICON),
            system_menu_pack: read.icon_pack(
                ids::DOCK_MODULES_SYSTEM_MENU_ICON_PACK,
                base.system_menu_pack,
            ),
            actions: [
                ids::DOCK_MODULES_SYSTEM_MENU_ACTION_ICON_LOCK,
                ids::DOCK_MODULES_SYSTEM_MENU_ACTION_ICON_SLEEP,
                ids::DOCK_MODULES_SYSTEM_MENU_ACTION_ICON_SIGN_OUT,
                ids::DOCK_MODULES_SYSTEM_MENU_ACTION_ICON_RESTART,
                ids::DOCK_MODULES_SYSTEM_MENU_ACTION_ICON_SHUTDOWN,
            ]
            .map(|id| read.icon_key(id)),
        }
    }

    /// What the Start button draws: its free icon, else the Windows mark in the Theme colour.
    pub fn start_face(&self) -> Face {
        self.start
            .map_or(Face::Gloof(GloofIcon::WindowsColored), Face::of_icon)
    }

    /// What the System menu button draws: its free icon, else the `power` role of its pack (under
    /// gloof, the Gloof power).
    pub fn system_menu_face(&self) -> Face {
        match (self.system_menu, self.system_menu_pack) {
            (Some(key), _) => Face::of_icon(key),
            (None, IconPack::Gloof) => Face::Gloof(GloofIcon::GloofPower),
            (None, pack) => Face::Pack(pack),
        }
    }

    /// The free icon of the System menu action `id`, if the Theme sets one.
    pub fn action(&self, id: &str) -> Option<IconKey> {
        ACTION_IDS
            .iter()
            .position(|candidate| *candidate == id)
            .and_then(|at| self.actions[at])
    }
}

impl FreeIcons {
    /// The free icon of a resource module (`cpu`, `ram`, `disk`, `net`).
    pub fn of_topic(&self, topic: &str) -> Option<IconKey> {
        match topic {
            "cpu" => self.cpu,
            "ram" => self.ram,
            "disk" => self.disk,
            "net" => self.net,
            _ => None,
        }
    }
}

impl IconPacks {
    /// The packs and free icons `style` declares, `base`'s packs for what it does not: a Dock's slice
    /// holds only the keys of the modules a Dock can hold (no free icon is ever a default).
    pub fn read(read: &crate::style_reader::Reader, base: Self) -> Self {
        use loof_registry::ids;
        Self {
            free: FreeIcons {
                cpu: read.icon_key(ids::MODULES_CPU_ICON),
                ram: read.icon_key(ids::MODULES_RAM_ICON),
                disk: read.icon_key(ids::MODULES_DISK_ICON),
                net: read.icon_key(ids::MODULES_NET_ICON),
                vol: read.icon_key(ids::BAR_MODULES_VOL_ICON),
                notifications: read.icon_key(ids::MODULES_NOTIFICATIONS_ICON),
                datetime: read.icon_key(ids::BAR_MODULES_DATETIME_ICON),
            },
            buttons: ButtonIcons::read(read, base.buttons),
            cpu: read.icon_pack(ids::MODULES_CPU_ICON_PACK, base.cpu),
            ram: read.icon_pack(ids::MODULES_RAM_ICON_PACK, base.ram),
            disk: read.icon_pack(ids::MODULES_DISK_ICON_PACK, base.disk),
            net: read.icon_pack(ids::MODULES_NET_ICON_PACK, base.net),
            vol: read.icon_pack(ids::BAR_MODULES_VOL_ICON_PACK, base.vol),
            notifications: read.icon_pack(ids::MODULES_NOTIFICATIONS_ICON_PACK, base.notifications),
            media: read.icon_pack(ids::BAR_MODULES_MEDIA_ICON_PACK, base.media),
            weather: read.icon_pack(ids::BAR_MODULES_WEATHER_ICON_PACK, base.weather),
        }
    }

    /// The keys of the modules a Dock holds (Volume, Media, Weather, Date & time) and of its Start and
    /// System menu buttons, and only those: a Dock reads nothing outside its slice; the others
    /// keep `base`'s.
    pub fn read_dock(read: &crate::style_reader::Reader, base: Self) -> Self {
        use loof_registry::ids;
        Self {
            free: FreeIcons {
                vol: read.icon_key(ids::DOCK_MODULES_VOL_ICON),
                datetime: read.icon_key(ids::DOCK_MODULES_DATETIME_ICON),
                ..base.free
            },
            buttons: ButtonIcons::read_dock(read, base.buttons),
            vol: read.icon_pack(ids::DOCK_MODULES_VOL_ICON_PACK, base.vol),
            media: read.icon_pack(ids::DOCK_MODULES_MEDIA_ICON_PACK, base.media),
            weather: read.icon_pack(ids::DOCK_MODULES_WEATHER_ICON_PACK, base.weather),
            ..base
        }
    }

    /// The pack of a resource module (`cpu`, `ram`, `disk`, `net`), gloof's for any other topic.
    pub fn of_topic(&self, topic: &str) -> IconPack {
        match topic {
            "cpu" => self.cpu,
            "ram" => self.ram,
            "disk" => self.disk,
            "net" => self.net,
            _ => IconPack::Gloof,
        }
    }
}

/// The chip of a module (the `chip` part of `modules.<type>`): the material the Bar puts
/// around a non-structural module.
#[derive(Clone, Debug, PartialEq)]
pub struct Pill {
    /// Chip on (`modules.<type>.chip.enabled`).
    pub enabled: bool,
    pub background: Rgba,
    pub text: Rgba,
    pub border_color: Rgba,
    pub border_width: f32,
    pub radius: f32,
    /// Right, left: the height comes from the band.
    pub padding: [f32; 2],
    /// Margin between the chip and the top or bottom of the usable band height: the one of the
    /// common base (`modules.common.chip.size.inset`) for every chip, so that they stay aligned.
    pub inset: f32,
    pub shadow: Shadow,
}

/// The module types that have a chip (`modules.<type>.chip.*`): the 24 of the `types` list of the
/// registry's common base. `Separator` and `Spacer` have none (structural).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChipKind {
    Applications,
    Tray,
    Start,
    SystemMenu,
    DateTime,
    Brand,
    Label,
    ActiveWindow,
    Notifications,
    Cpu,
    Ram,
    Disk,
    Net,
    Bat,
    Vol,
    Media,
    WindowsUpdate,
    Privacy,
    Language,
    Mic,
    Gpu,
    Bluetooth,
    Brightness,
    Weather,
}

impl ChipKind {
    pub const ALL: [ChipKind; 24] = [
        Self::Applications,
        Self::Tray,
        Self::Start,
        Self::SystemMenu,
        Self::DateTime,
        Self::Brand,
        Self::Label,
        Self::ActiveWindow,
        Self::Notifications,
        Self::Cpu,
        Self::Ram,
        Self::Disk,
        Self::Net,
        Self::Bat,
        Self::Vol,
        Self::Media,
        Self::WindowsUpdate,
        Self::Privacy,
        Self::Language,
        Self::Mic,
        Self::Gpu,
        Self::Bluetooth,
        Self::Brightness,
        Self::Weather,
    ];

    /// The chip of a resource module by its topic (`cpu`, `ram`, `disk`, `net`, `bat`, `vol`, and
    /// the topic of each Bar Module, its config type): a gauge and its control follow
    /// the chip of their own type.
    pub fn of_resource(topic: &str) -> Self {
        match topic {
            "cpu" => Self::Cpu,
            "ram" => Self::Ram,
            "disk" => Self::Disk,
            "bat" => Self::Bat,
            "vol" => Self::Vol,
            "media" => Self::Media,
            "windows_update" => Self::WindowsUpdate,
            "privacy" => Self::Privacy,
            "language" => Self::Language,
            "mic" => Self::Mic,
            "gpu" => Self::Gpu,
            "bluetooth" => Self::Bluetooth,
            "brightness" => Self::Brightness,
            "weather" => Self::Weather,
            _ => Self::Net,
        }
    }

    /// The segment of the type in the registry (`modules.<segment>.chip.*`), not its config key
    /// (`systray`, `system_menu`, `active_window`).
    pub const fn registry_id(self) -> &'static str {
        match self {
            Self::Applications => "applications",
            Self::Tray => "tray",
            Self::Start => "start",
            Self::SystemMenu => "system-menu",
            Self::DateTime => "datetime",
            Self::Brand => "brand",
            Self::Label => "label",
            Self::ActiveWindow => "active-window",
            Self::Notifications => "notifications",
            Self::Cpu => "cpu",
            Self::Ram => "ram",
            Self::Disk => "disk",
            Self::Net => "net",
            Self::Bat => "bat",
            Self::Vol => "vol",
            Self::Media => "media",
            Self::WindowsUpdate => "windows-update",
            Self::Privacy => "privacy",
            Self::Language => "language",
            Self::Mic => "mic",
            Self::Gpu => "gpu",
            Self::Bluetooth => "bluetooth",
            Self::Brightness => "brightness",
            Self::Weather => "weather",
        }
    }
}

/// Notification area (systray).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tray {
    pub gap: f32,
    pub size: f32,
    pub icon: f32,
}

/// The battery glyph of the Bluetooth chip (`modules.bluetooth.chip.battery`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BluetoothBattery {
    /// Width of the glyph.
    pub size: f32,
    pub color: Rgba,
}

/// The ring and the remaining time that the Date & time chip adds while something counts
/// (`modules.datetime.chip.ring.*` and `modules.datetime.chip.remaining.*`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimerChip {
    /// Side of the ring.
    pub size: f32,
    pub track: Rgba,
    pub progress: Rgba,
    /// The ring during the break of a Pomodoro.
    pub rest: Rgba,
    pub remaining: Rgba,
}

/// `applications` module of the Bar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Applications {
    pub icon: f32,
    pub gap: f32,
    /// Opacity of the icon of a pinned application that has no window (1 changes nothing).
    pub idle_opacity: f32,
}

/// The Media Module's own parts (`modules.media.chip.*`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MediaChip {
    /// Side of the cover or of the application's icon.
    pub cover_size: f32,
    pub cover_radius: f32,
    /// Widest the text may be.
    pub title_max_width: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub background: Rgba,
    pub material: loof_style::Material,
    pub blur_radius: f32,
    /// How deep the content sits in the Glass drawn over it, 0 (on its surface) to 1 (fully in
    /// it), and how much of the Glass's saturation and light floor it takes.
    pub content_depth: f32,
    pub content_tone: f32,
    /// Veil of the Acrylic and Thin system materials.
    pub veil: loof_shell_native::material_surface::SystemVeil,
    /// Top, right, bottom, left.
    pub margin: [f32; 4],
    pub padding: [f32; 4],
    pub border_width: [f32; 4],
    pub border_color: [Rgba; 4],
    /// Top-left, top-right, bottom-right, bottom-left.
    pub radius: [f32; 4],
    pub text: Rgba,
    pub muted: Rgba,
    /// Module label (`NET`, `CPU`): the Band's text at 60%, derived once here.
    pub label: Rgba,
    /// Corners, padding and hover of the Modules made of a single control.
    pub common: crate::dock_theme::Common,
    /// The window previews of the Applications Module.
    pub previews: crate::dock_theme::Previews,
    pub accent: Rgba,
    /// Notification count chip (`--theme-notif`) and its text (`--on-notif`).
    pub badge: Rgba,
    pub badge_text: Rgba,
    /// Radius of the small buttons: Start, applications, overflow (`--radius-sm`).
    pub control_radius: f32,
    pub gap: f32,
    /// The chip of the common base (`modules.common.chip.*`): the one of the update element, which
    /// is not a module type, and the source of the common height.
    pub pill: Pill,
    /// The chip of each module type, in the order of [`ChipKind::ALL`], resolved once per style
    /// (never per frame). Without an override, each one is the base's.
    pub chips: [Pill; 24],
    /// Band glass under the chips only (`bar.background.islands`), as islands.
    pub glass_islands: bool,
    /// How far the background stretches (`bar.frame.extent`): along the whole edge, or around
    /// the modules of each zone, each with its own background, like the capsules of a Dock.
    pub extent: loof_style::DockExtent,
    pub tray: Tray,
    /// Effect gloof-systray-organic-drag.
    pub drag: Option<crate::systray::DragMotion>,
    /// The Effect Liquid, when it is applied to this Bar: the Bar reads its own
    /// `bar.motion.liquid.*`, which the Effect writes from the very parameters of the Docks.
    pub liquid: Option<crate::dock_theme::LiquidSettings>,
    pub applications: Applications,
    pub icons: IconPacks,
    /// The colour each module paints its icon in.
    pub icon_inks: IconInks,
    /// The size of the band's text and of each module's.
    pub text_sizes: TextSizes,
    /// Space between the icon of Date & time and its text (`modules.datetime.icon.gap`).
    pub datetime_icon_gap: f32,
    /// The battery glyph of the Bluetooth chip.
    pub bluetooth_battery: BluetoothBattery,
    /// What the Date & time chip adds while something counts.
    pub timer_chip: TimerChip,
    /// Glass grain of the band.
    pub glass: crate::glass::Glass,
    /// Line of the Separator module, with the same tokens as that of the Dock.
    pub separator: crate::dock_theme::Separator,
    /// The chip of the Media Module.
    pub media: MediaChip,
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

/// Opacity of the Band's text for a module label.
const LABEL_OPACITY: f32 = 0.6;

/// The liquid of this Bar, or `None` while the Effect Liquid is not applied to it: then the
/// Bar keeps its shape and its liquid costs nothing.
pub fn liquid(style: &loof_style::Style) -> Option<crate::dock_theme::LiquidSettings> {
    use loof_registry::ids::{
        BAR_MOTION_LIQUID_AMOUNT, BAR_MOTION_LIQUID_CHARACTER, BAR_MOTION_LIQUID_DAMPING,
        BAR_MOTION_LIQUID_ENABLED, BAR_MOTION_LIQUID_HIGHLIGHTS, BAR_MOTION_LIQUID_STIFFNESS,
        BAR_MOTION_LIQUID_VISCOSITY, BAR_MOTION_LIQUID_WAKE_STRENGTH, BAR_MOTION_LIQUID_WAKE_WIDTH,
        BAR_MOTION_LIQUID_WAVE_SPEED,
    };
    crate::dock_theme::liquid_of(
        style,
        &crate::dock_theme::LiquidIds {
            enabled: BAR_MOTION_LIQUID_ENABLED,
            character: BAR_MOTION_LIQUID_CHARACTER,
            amount: BAR_MOTION_LIQUID_AMOUNT,
            stiffness: BAR_MOTION_LIQUID_STIFFNESS,
            wave_speed: BAR_MOTION_LIQUID_WAVE_SPEED,
            damping: BAR_MOTION_LIQUID_DAMPING,
            viscosity: BAR_MOTION_LIQUID_VISCOSITY,
            highlights: BAR_MOTION_LIQUID_HIGHLIGHTS,
            wake: Some((
                BAR_MOTION_LIQUID_WAKE_STRENGTH,
                BAR_MOTION_LIQUID_WAKE_WIDTH,
            )),
        },
    )
}

impl Default for Theme {
    /// Defaults resolved from the registry defaults alone, before the first
    /// `ToUi::Style` — `bar::defaults()` cannot miss a token of the slice (see the test
    /// `every_declared_bar_id_is_read` in the `tests` module).
    fn default() -> Self {
        Self::from_style(&bar::defaults())
    }
}

impl Theme {
    /// The chip of the type `kind`.
    pub fn chip(&self, kind: ChipKind) -> &Pill {
        &self.chips[kind as usize]
    }

    /// At least one chip is on: the Bar then computes the common chip height.
    pub fn any_chip(&self) -> bool {
        self.pill.enabled || self.chips.iter().any(|chip| chip.enabled)
    }

    /// Hard-coded fallback, last resort if a registry default failed to evaluate (never observed:
    /// `registry_layer_resolves_without_issues` guarantees it on the `loof-style` side) — it is the
    /// base used *inside* `from_style`, never `Self::default()` itself: no circularity.
    fn hardcoded_fallback() -> Self {
        Self {
            background: rgba(0x14161cd9),
            material: loof_style::Material::Off,
            blur_radius: 1.5,
            content_depth: 0.5,
            content_tone: 1.,
            veil: loof_shell_native::material_surface::SystemVeil::default(),
            margin: [0.; 4],
            padding: [0., 14., 0., 14.],
            border_width: [0., 0., 2., 0.],
            border_color: [PRIMARY; 4],
            radius: [0.; 4],
            text: rgba(0xeceef2ff),
            muted: rgba(0x8a8f98ff),
            label: faded(rgba(0xeceef2ff), LABEL_OPACITY),
            common: crate::dock_theme::Common::default(),
            previews: crate::dock_theme::Previews::default(),
            accent: PRIMARY,
            badge: rgba(0xe8b34bff),
            badge_text: rgba(0x08090aff),
            control_radius: 5.,
            gap: 14.,
            glass_islands: false,
            extent: loof_style::DockExtent::Fill,
            chips: std::array::from_fn(|_| Self::hardcoded_pill()),
            pill: Self::hardcoded_pill(),
            tray: Tray {
                gap: 6.,
                size: 20.,
                icon: 16.,
            },
            drag: None,
            liquid: None,
            applications: Applications {
                icon: 18.,
                gap: 6.,
                idle_opacity: 1.,
            },
            icons: IconPacks::default(),
            icon_inks: IconInks::default(),
            text_sizes: TextSizes::default(),
            datetime_icon_gap: 6.,
            bluetooth_battery: BluetoothBattery {
                size: 15.,
                color: rgba(0xc9cdd8ff),
            },
            timer_chip: TimerChip {
                size: 14.,
                track: faded(rgba(0xeceef2ff), 0.22),
                progress: rgba(0xc9cdd8ff),
                rest: rgba(0x47c78aff),
                remaining: rgba(0xc9cdd8ff),
            },
            glass: crate::glass::Glass::default(),
            separator: crate::dock_theme::Separator::default(),
            media: MediaChip {
                cover_size: 20.,
                cover_radius: 4.,
                title_max_width: 200.,
            },
        }
    }

    /// Hard-coded fallback of a chip.
    fn hardcoded_pill() -> Pill {
        Pill {
            enabled: false,
            background: rgba(0x1b1d24d1),
            text: rgba(0xc9cdd8ff),
            border_color: rgba(0xffffff1f),
            border_width: 1.,
            radius: 999.,
            padding: [10., 10.],
            inset: 4.,
            shadow: Shadow {
                x: 0.,
                y: 4.,
                blur: 16.,
                spread: 0.,
                color: rgba(0x0000003d),
            },
        }
    }

    pub fn from_style(style: &Style) -> Self {
        let base = Self::hardcoded_fallback();
        let read = crate::style_reader::Reader::new(style);
        let text = read.color(loof_registry::ids::BAR_COMPOSED_TEXT, base.text);
        // The common base first: the common height (`size.inset`) and the update element.
        let inset = read
            .length(
                loof_registry::ids::MODULES_COMMON_CHIP_SIZE_INSET,
                base.pill.inset,
            )
            .max(0.);
        let pill = read_pill(&read, "modules.common.chip", &base.pill, inset);
        Self {
            // `--bar-background`: the tint, its alpha is the transparency.
            background: read.color(loof_registry::ids::BAR_BACKGROUND_COLOR, base.background),
            material: read.material(loof_registry::ids::BAR_BACKGROUND_MATERIAL, base.material),
            blur_radius: read.length(
                loof_registry::ids::BAR_BACKGROUND_BLUR_RADIUS,
                base.blur_radius,
            ),
            content_depth: read
                .number(
                    loof_registry::ids::BAR_BACKGROUND_CONTENT_DEPTH,
                    base.content_depth,
                )
                .clamp(0., 1.),
            content_tone: read
                .number(
                    loof_registry::ids::BAR_BACKGROUND_CONTENT_TONE,
                    base.content_tone,
                )
                .clamp(0., 1.),
            veil: read.veil(loof_style::bar::veil(), base.veil),
            margin: [
                read.length(loof_registry::ids::BAR_FRAME_MARGIN_TOP, base.margin[0]),
                read.length(loof_registry::ids::BAR_FRAME_MARGIN_RIGHT, base.margin[1]),
                read.length(loof_registry::ids::BAR_FRAME_MARGIN_BOTTOM, base.margin[2]),
                read.length(loof_registry::ids::BAR_FRAME_MARGIN_LEFT, base.margin[3]),
            ],
            padding: [
                read.length(loof_registry::ids::BAR_FRAME_PADDING_TOP, base.padding[0]),
                read.length(loof_registry::ids::BAR_FRAME_PADDING_RIGHT, base.padding[1]),
                read.length(
                    loof_registry::ids::BAR_FRAME_PADDING_BOTTOM,
                    base.padding[2],
                ),
                read.length(loof_registry::ids::BAR_FRAME_PADDING_LEFT, base.padding[3]),
            ],
            border_width: [
                read.length(
                    loof_registry::ids::BAR_FRAME_BORDER_WIDTH_TOP,
                    base.border_width[0],
                ),
                read.length(
                    loof_registry::ids::BAR_FRAME_BORDER_WIDTH_RIGHT,
                    base.border_width[1],
                ),
                read.length(
                    loof_registry::ids::BAR_FRAME_BORDER_WIDTH_BOTTOM,
                    base.border_width[2],
                ),
                read.length(
                    loof_registry::ids::BAR_FRAME_BORDER_WIDTH_LEFT,
                    base.border_width[3],
                ),
            ],
            border_color: [
                read.color(
                    loof_registry::ids::BAR_FRAME_BORDER_COLOR_TOP,
                    base.border_color[0],
                ),
                read.color(
                    loof_registry::ids::BAR_FRAME_BORDER_COLOR_RIGHT,
                    base.border_color[1],
                ),
                read.color(
                    loof_registry::ids::BAR_FRAME_BORDER_COLOR_BOTTOM,
                    base.border_color[2],
                ),
                read.color(
                    loof_registry::ids::BAR_FRAME_BORDER_COLOR_LEFT,
                    base.border_color[3],
                ),
            ],
            radius: [
                read.length(
                    loof_registry::ids::BAR_FRAME_RADIUS_TOP_LEFT,
                    base.radius[0],
                ),
                read.length(
                    loof_registry::ids::BAR_FRAME_RADIUS_TOP_RIGHT,
                    base.radius[1],
                ),
                read.length(
                    loof_registry::ids::BAR_FRAME_RADIUS_BOTTOM_RIGHT,
                    base.radius[2],
                ),
                read.length(
                    loof_registry::ids::BAR_FRAME_RADIUS_BOTTOM_LEFT,
                    base.radius[3],
                ),
            ],
            text,
            muted: read.color(loof_registry::ids::BAR_COMPOSED_MUTED_TEXT, base.muted),
            label: faded(text, LABEL_OPACITY),
            common: crate::dock_theme::Common::from_style(style, "bar"),
            previews: crate::dock_theme::Previews::from_style(style),
            accent: read.color(loof_registry::ids::BAR_COMPOSED_ACCENT, base.accent),
            badge: read.color(
                loof_registry::ids::PALETTE_SEMANTIC_NOTIFICATION,
                base.badge,
            ),
            badge_text: read.color(
                loof_registry::ids::PALETTE_SEMANTIC_ON_NOTIFICATION,
                base.badge_text,
            ),
            control_radius: read.length(loof_registry::ids::SHAPE_RADIUS_SM, base.control_radius),
            gap: read.length(loof_registry::ids::BAR_LAYOUT_GAP, base.gap),
            glass_islands: read.number(loof_registry::ids::BAR_BACKGROUND_ISLANDS, 0.) >= 0.5,
            extent: read.dock_extent(loof_registry::ids::BAR_FRAME_EXTENT, base.extent),
            pill: pill.clone(),
            chips: std::array::from_fn(|index| {
                read_pill(
                    &read,
                    &format!("modules.{}.chip", ChipKind::ALL[index].registry_id()),
                    &base.pill,
                    pill.inset,
                )
            }),
            tray: Tray {
                gap: read.length(loof_registry::ids::BAR_MODULES_TRAY_GAP, base.tray.gap),
                size: read.length(loof_registry::ids::BAR_MODULES_TRAY_SIZE, base.tray.size),
                icon: read.length(
                    loof_registry::ids::BAR_MODULES_TRAY_ICON_SIZE,
                    base.tray.icon,
                ),
            },
            drag: crate::systray::DragMotion::from_style(style),
            liquid: liquid(style),
            applications: Applications {
                icon: read.length(
                    loof_registry::ids::BAR_MODULES_APPLICATIONS_ICON_SIZE,
                    base.applications.icon,
                ),
                gap: read.length(
                    loof_registry::ids::BAR_MODULES_APPLICATIONS_GAP,
                    base.applications.gap,
                ),
                idle_opacity: crate::icon_idle::clamp(read.number(
                    loof_registry::ids::BAR_MODULES_APPLICATIONS_ICONS_IDLE_OPACITY,
                    base.applications.idle_opacity,
                )),
            },
            icons: IconPacks::read(&read, base.icons),
            icon_inks: IconInks::read(&read),
            text_sizes: TextSizes::read(&read),
            datetime_icon_gap: read.length(
                loof_registry::ids::BAR_MODULES_DATETIME_ICON_GAP,
                base.datetime_icon_gap,
            ),
            bluetooth_battery: BluetoothBattery {
                size: read.length(
                    loof_registry::ids::MODULES_BLUETOOTH_CHIP_BATTERY_SIZE,
                    base.bluetooth_battery.size,
                ),
                color: read.color(
                    loof_registry::ids::MODULES_BLUETOOTH_CHIP_BATTERY_TEXT_COLOR,
                    base.bluetooth_battery.color,
                ),
            },
            timer_chip: TimerChip {
                size: read.length(
                    loof_registry::ids::MODULES_DATETIME_CHIP_RING_SIZE,
                    base.timer_chip.size,
                ),
                track: read.color(
                    loof_registry::ids::MODULES_DATETIME_CHIP_RING_BACKGROUND_COLOR,
                    base.timer_chip.track,
                ),
                progress: read.color(
                    loof_registry::ids::MODULES_DATETIME_CHIP_RING_TEXT_COLOR,
                    base.timer_chip.progress,
                ),
                rest: read.color(
                    loof_registry::ids::MODULES_DATETIME_CHIP_RING_REST_TEXT_COLOR,
                    base.timer_chip.rest,
                ),
                remaining: read.color(
                    loof_registry::ids::MODULES_DATETIME_CHIP_REMAINING_TEXT_COLOR,
                    base.timer_chip.remaining,
                ),
            },
            glass: crate::glass::Glass::from_style(style, bar::glass()),
            separator: crate::dock_theme::Separator::from_style(style, "bar"),
            media: MediaChip {
                cover_size: read
                    .length(
                        loof_registry::ids::MODULES_MEDIA_CHIP_COVER_SIZE,
                        base.media.cover_size,
                    )
                    .max(0.),
                cover_radius: read
                    .length(
                        loof_registry::ids::MODULES_MEDIA_CHIP_COVER_RADIUS,
                        base.media.cover_radius,
                    )
                    .max(0.),
                title_max_width: read
                    .length(
                        loof_registry::ids::MODULES_MEDIA_CHIP_TITLE_MAX_WIDTH,
                        base.media.title_max_width,
                    )
                    .max(0.),
            },
        }
    }
}

/// The chip whose tokens are `<prefix>.*` (`modules.common.chip` or `modules.cpu.chip`): eleven
/// reads of the resolved style, the inheritance of the base by the type being already done by the
/// registry (`modules.cpu.chip.x` defaults to `{modules.common.chip.x}`). `inset` is the base's,
/// shared by every chip. The colours carry their own alpha: the chip has no opacity.
fn read_pill(
    read: &crate::style_reader::Reader,
    prefix: &str,
    fallback: &Pill,
    inset: f32,
) -> Pill {
    let id = |suffix: &str| format!("{prefix}.{suffix}");
    Pill {
        enabled: read.number(&id("enabled"), 0.) >= 0.5,
        background: read.color(&id("background.color"), fallback.background),
        text: read.color(&id("text.color"), fallback.text),
        border_color: read.color(&id("border.color"), fallback.border_color),
        border_width: read.length(&id("border.width"), fallback.border_width),
        radius: read.length(&id("radius"), fallback.radius),
        padding: [
            read.length(&id("padding.right"), fallback.padding[0]),
            read.length(&id("padding.left"), fallback.padding[1]),
        ],
        inset,
        shadow: Shadow {
            x: 0.,
            y: read.length(&id("shadow.y"), fallback.shadow.y),
            blur: read.length(&id("shadow.blur"), fallback.shadow.blur),
            spread: 0.,
            color: read.color(&id("shadow.color"), fallback.shadow.color),
        },
    }
}

// ---- Blend --------------------------------------------------------------------------------
//
// Same rule as the Dock's (`dock_theme`): each impl destructures the whole struct, without `..`.

impl Blend for IconInks {
    fn blend(&self, to: &Self, mix: Mix) -> Self {
        let Self { common, kinds } = self;
        Self {
            // `None` is `auto`: an ink that appears or disappears is picked, two inks blend.
            common: common.blend(&to.common, mix),
            kinds: std::array::from_fn(|i| kinds[i].blend(&to.kinds[i], mix)),
        }
    }
}

impl Blend for Pill {
    fn blend(&self, to: &Self, mix: Mix) -> Self {
        let Self {
            enabled,
            background,
            text,
            border_color,
            border_width,
            radius,
            padding,
            inset,
            shadow,
        } = self;
        Self {
            enabled: tween::pick(enabled, &to.enabled, mix),
            background: tween::color(*background, to.background, mix),
            text: tween::color(*text, to.text, mix),
            border_color: tween::color(*border_color, to.border_color, mix),
            border_width: tween::length(*border_width, to.border_width, mix),
            radius: tween::length(*radius, to.radius, mix),
            padding: tween::lengths(padding, &to.padding, mix),
            // Inside the band, not against the screen edge.
            inset: tween::length(*inset, to.inset, mix),
            shadow: shadow.blend(&to.shadow, mix),
        }
    }
}

impl Blend for Tray {
    fn blend(&self, to: &Self, mix: Mix) -> Self {
        let Self { gap, size, icon } = self;
        Self {
            gap: tween::length(*gap, to.gap, mix),
            size: tween::length(*size, to.size, mix),
            icon: tween::length(*icon, to.icon, mix),
        }
    }
}

impl Blend for BluetoothBattery {
    fn blend(&self, to: &Self, mix: Mix) -> Self {
        let Self { size, color } = self;
        Self {
            size: tween::length(*size, to.size, mix),
            color: tween::color(*color, to.color, mix),
        }
    }
}

impl Blend for TimerChip {
    fn blend(&self, to: &Self, mix: Mix) -> Self {
        let Self {
            size,
            track,
            progress,
            rest,
            remaining,
        } = self;
        Self {
            size: tween::length(*size, to.size, mix),
            track: tween::color(*track, to.track, mix),
            progress: tween::color(*progress, to.progress, mix),
            rest: tween::color(*rest, to.rest, mix),
            remaining: tween::color(*remaining, to.remaining, mix),
        }
    }
}

impl Blend for Applications {
    fn blend(&self, to: &Self, mix: Mix) -> Self {
        let Self {
            icon,
            gap,
            idle_opacity,
        } = self;
        Self {
            icon: tween::length(*icon, to.icon, mix),
            gap: tween::length(*gap, to.gap, mix),
            idle_opacity: tween::unit(*idle_opacity, to.idle_opacity, mix),
        }
    }
}

impl Blend for TextSizes {
    fn blend(&self, to: &Self, mix: Mix) -> Self {
        let Self { common, kinds } = self;
        Self {
            common: tween::length(*common, to.common, mix),
            kinds: std::array::from_fn(|i| tween::length(kinds[i], to.kinds[i], mix)),
        }
    }
}

impl Blend for MediaChip {
    fn blend(&self, to: &Self, mix: Mix) -> Self {
        let Self {
            cover_size,
            cover_radius,
            title_max_width,
        } = self;
        Self {
            cover_size: tween::length(*cover_size, to.cover_size, mix),
            cover_radius: tween::length(*cover_radius, to.cover_radius, mix),
            title_max_width: tween::length(*title_max_width, to.title_max_width, mix),
        }
    }
}

impl Blend for Theme {
    fn blend(&self, to: &Self, mix: Mix) -> Self {
        let Self {
            background,
            material,
            blur_radius,
            content_depth,
            content_tone,
            veil,
            margin,
            padding,
            border_width,
            border_color,
            radius,
            text,
            muted,
            label,
            common,
            previews,
            accent,
            badge,
            badge_text,
            control_radius,
            gap,
            pill,
            chips,
            glass_islands,
            extent,
            tray,
            drag,
            liquid,
            applications,
            icons,
            icon_inks,
            text_sizes,
            datetime_icon_gap,
            bluetooth_battery,
            timer_chip,
            glass,
            separator,
            media,
        } = self;
        Self {
            background: tween::color(*background, to.background, mix),
            material: tween::pick(material, &to.material, mix),
            blur_radius: tween::length(*blur_radius, to.blur_radius, mix),
            content_depth: tween::unit(*content_depth, to.content_depth, mix),
            content_tone: tween::unit(*content_tone, to.content_tone, mix),
            veil: veil.blend(&to.veil, mix),
            // Gap between the band and the screen edge or the reserved band: no overshoot.
            margin: std::array::from_fn(|i| tween::bounded(margin[i], to.margin[i], mix)),
            padding: tween::lengths(padding, &to.padding, mix),
            border_width: tween::lengths(border_width, &to.border_width, mix),
            border_color: std::array::from_fn(|i| {
                tween::color(border_color[i], to.border_color[i], mix)
            }),
            radius: tween::lengths(radius, &to.radius, mix),
            text: tween::color(*text, to.text, mix),
            muted: tween::color(*muted, to.muted, mix),
            label: tween::color(*label, to.label, mix),
            common: common.blend(&to.common, mix),
            previews: previews.blend(&to.previews, mix),
            accent: tween::color(*accent, to.accent, mix),
            badge: tween::color(*badge, to.badge, mix),
            badge_text: tween::color(*badge_text, to.badge_text, mix),
            control_radius: tween::length(*control_radius, to.control_radius, mix),
            gap: tween::length(*gap, to.gap, mix),
            pill: pill.blend(&to.pill, mix),
            chips: std::array::from_fn(|i| chips[i].blend(&to.chips[i], mix)),
            glass_islands: tween::pick(glass_islands, &to.glass_islands, mix),
            // A layout, not a size: the zones take their own background at once.
            extent: tween::pick(extent, &to.extent, mix),
            tray: tray.blend(&to.tray, mix),
            // An Effect's parameters: not painted, picked.
            drag: tween::pick(drag, &to.drag, mix),
            liquid: tween::pick(liquid, &to.liquid, mix),
            applications: applications.blend(&to.applications, mix),
            icons: tween::pick(icons, &to.icons, mix),
            icon_inks: icon_inks.blend(&to.icon_inks, mix),
            text_sizes: text_sizes.blend(&to.text_sizes, mix),
            datetime_icon_gap: tween::length(*datetime_icon_gap, to.datetime_icon_gap, mix),
            bluetooth_battery: bluetooth_battery.blend(&to.bluetooth_battery, mix),
            timer_chip: timer_chip.blend(&to.timer_chip, mix),
            glass: glass.blend(&to.glass, mix),
            separator: separator.blend(&to.separator, mix),
            media: media.blend(&to.media, mix),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glyphs;
    use loof_style::{Declaration, Layer, Origin, resolve};

    fn style(declarations: &[(&str, &str)]) -> Style {
        resolve(
            bar::tokens(),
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

    /// 1 by default, the common key reaches the Bar, and the Bar's own key wins over it.
    #[test]
    fn the_idle_opacity_of_the_bar_follows_the_common_key_unless_the_theme_overrides_it() {
        let read = |declarations: &[(&str, &str)]| {
            Theme::from_style(&themed(declarations))
                .applications
                .idle_opacity
        };
        assert_eq!(read(&[]), 1., "the default leaves the icons as they are");
        assert_eq!(
            read(&[("modules.applications.icons.idle-opacity", "0.4")]),
            0.4
        );
        assert_eq!(
            read(&[
                ("modules.applications.icons.idle-opacity", "0.4"),
                ("bar.modules.applications.icons.idle-opacity", "0.7"),
            ]),
            0.7
        );
    }

    #[test]
    fn the_bar_reads_the_icon_pack_of_each_module() {
        // Nothing declared: gloof's own glyphs everywhere, which is the rendering before packs existed.
        let none = Theme::from_style(&style(&[]));
        assert_eq!(none.icons, Theme::default().icons);
        for topic in ["cpu", "ram", "disk", "net", "vol", "notifications", "bat"] {
            assert_eq!(none.icons.of_topic(topic), IconPack::Gloof, "{topic}");
        }
        assert_eq!(none.icons.vol, IconPack::Gloof);
        assert_eq!(none.icons.notifications, IconPack::Gloof);
        let theme = Theme::from_style(&style(&[
            ("modules.cpu.icon.pack", "lucide"),
            ("modules.ram.icon.pack", "fluent"),
            ("modules.disk.icon.pack", "phosphor"),
            ("modules.net.icon.pack", "lucide"),
            ("bar.modules.vol.icon.pack", "fluent"),
            ("modules.notifications.icon.pack", "phosphor"),
        ]));
        assert_eq!(theme.icons.of_topic("cpu"), IconPack::Lucide);
        assert_eq!(theme.icons.of_topic("ram"), IconPack::Fluent);
        assert_eq!(theme.icons.of_topic("disk"), IconPack::Phosphor);
        assert_eq!(theme.icons.net, IconPack::Lucide);
        assert_eq!(theme.icons.vol, IconPack::Fluent);
        assert_eq!(theme.icons.notifications, IconPack::Phosphor);
        // The foundation moves every module that does not choose its own.
        let foundation = Theme::from_style(&crate::theme_captures::style(
            bar::tokens(),
            &[
                ("icons.pack", "lucide"),
                ("modules.net.icon.pack", "phosphor"),
                // The module's own setting reaches the Bar's variation, which follows it.
                ("modules.vol.icon.pack", "fluent"),
            ]
            .map(|(id, value)| (id.to_owned(), value.to_owned()))
            .into(),
        ));
        assert_eq!(foundation.icons.cpu, IconPack::Lucide);
        assert_eq!(foundation.icons.net, IconPack::Phosphor);
        assert_eq!(foundation.icons.vol, IconPack::Fluent);
        // A topic with no pack module stays gloof's.
        assert_eq!(theme.icons.of_topic("bat"), IconPack::Gloof);
    }

    #[test]
    fn a_default_style_draws_the_gloof_glyphs_byte_for_byte() {
        // Packs must not move a pixel of the default Bar: the style nothing sets resolves to
        // the gloof pack, and the gloof pack hands back the artwork the glyphs always drew.
        use crate::glyphs::{self, NetGlyph, Speaker};
        let icons = Theme::from_style(&style(&[])).icons;
        let color = Rgba::new(0.8, 0.8, 0.8, 1.);
        let (side, scale) = (15., 2.);
        let (hex, opacity) = (format!("#{:06x}", color.to_u32() >> 8), color.a);
        let drawn = |body: String| {
            let document = glyphs::svg_document(&body, "0 0 24 24", side, side, scale);
            glyphs::image(document).bytes().to_vec()
        };
        let bytes = |image: std::sync::Arc<gpui::Image>| image.bytes().to_vec();
        for topic in ["cpu", "ram", "disk", "net"] {
            let pack = icons.of_topic(topic);
            assert_eq!(pack, IconPack::Gloof, "{topic}");
            let artwork = loof_style::artwork::resource_svg(topic, &hex, opacity).unwrap();
            let image = glyphs::resource(topic, pack, color, side, scale).unwrap();
            assert_eq!(bytes(image), drawn(artwork), "{topic}");
        }
        for muted in [false, true] {
            let artwork = loof_style::artwork::volume_svg(muted, &hex, opacity);
            let image = glyphs::volume(Speaker::of(muted, Some(64)), icons.vol, color, side, scale);
            assert_eq!(bytes(image), drawn(artwork), "muted {muted}");
        }
        // A low volume has no drawing of its own in gloof: it is the speaker with its waves.
        let full = glyphs::volume(Speaker::Full, icons.vol, color, side, scale);
        let low = glyphs::volume(Speaker::of(false, Some(10)), icons.vol, color, side, scale);
        assert_eq!(bytes(full), bytes(low));
        // The bell, unread or not, and the idle network glyph, are the same on the default style.
        for unread in [false, true] {
            let image = glyphs::bell(unread, icons.notifications, color, 14., scale);
            let plain = glyphs::bell(false, IconPack::Gloof, color, 14., scale);
            assert_eq!(bytes(image), bytes(plain), "unread {unread}");
        }
        let idle = glyphs::network(NetGlyph::Static, icons.net, color, None, side, scale);
        let artwork = loof_style::artwork::resource_svg("net", &hex, opacity).unwrap();
        assert_eq!(bytes(idle), drawn(artwork));
        // The controls of Media and the conditions of Weather, as gloof always drew them.
        use loof_style::artwork::Transport;
        for transport in [
            Transport::Play,
            Transport::Pause,
            Transport::Previous,
            Transport::Next,
        ] {
            let artwork = loof_style::artwork::transport_svg(transport, &hex, opacity);
            let image = glyphs::transport(transport, icons.media, color, side, scale);
            assert_eq!(bytes(image), drawn(artwork), "{transport:?}");
        }
        for key in [
            "sun",
            "moon",
            "partly",
            "partly_night",
            "cloud",
            "rain",
            "snow",
            "fog",
            "storm",
            "unknown",
        ] {
            let artwork = loof_style::artwork::weather_svg(key, &hex, opacity);
            let document = glyphs::svg_document(&artwork, "0 0 16 16", side, side, scale);
            let image = glyphs::weather(key, icons.weather, color, side, scale);
            assert_eq!(
                bytes(image),
                glyphs::image(document).bytes().to_vec(),
                "{key}"
            );
        }
    }

    #[test]
    fn media_and_weather_follow_their_pack_and_a_dock_reads_the_keys_of_its_modules() {
        use crate::glyphs;
        use loof_style::artwork::Transport;
        let declared = [
            ("icons.pack", "fluent"),
            ("modules.media.icon.pack", "lucide"),
            ("modules.vol.icon.pack", "phosphor"),
            ("modules.vol.icon", "lucide:volume-2"),
            ("modules.datetime.icon", "lucide:clock"),
            ("modules.datetime.icon.gap", "9px"),
        ];
        // Through the Theme's declarations, so that a pack follows `icons.pack` by its alias.
        let bar = Theme::from_style(&crate::theme_captures::style(
            bar::tokens(),
            &declared
                .map(|(id, value)| (id.to_owned(), value.to_owned()))
                .into(),
        ));
        assert_eq!(bar.icons.media, IconPack::Lucide);
        // Weather does not choose: it follows the foundation.
        assert_eq!(bar.icons.weather, IconPack::Fluent);
        assert!(bar.icons.free.datetime.is_some());
        assert_eq!(bar.datetime_icon_gap, 9.);
        // The Dock reads the same keys for the modules it holds.
        let dock = crate::dock_theme::Theme::from_style(&crate::theme_captures::style(
            loof_style::dock::tokens(),
            &declared
                .map(|(id, value)| (id.to_owned(), value.to_owned()))
                .into(),
        ));
        assert_eq!(dock.icons.vol, IconPack::Phosphor);
        assert_eq!(dock.icons.free.vol, bar.icons.free.vol);
        assert_eq!(dock.icons.media, IconPack::Lucide);
        assert_eq!(dock.icons.weather, IconPack::Fluent);
        assert_eq!(dock.icons.free.datetime, bar.icons.free.datetime);
        assert_eq!(dock.datetime_icon_gap, 9.);
        // A module a Dock cannot hold keeps gloof's there.
        assert_eq!(dock.icons.cpu, IconPack::Gloof);
        // Nothing declared: no icon before the clock, the gap of the registry.
        let none = crate::dock_theme::Theme::default();
        assert_eq!(none.icons.free.datetime, None);
        assert_eq!(none.datetime_icon_gap, 6.);
        // Each pack draws the controls and the conditions its own way.
        let (color, side, scale) = (Rgba::new(0.8, 0.8, 0.8, 1.), 15., 2.);
        let bytes = |image: std::sync::Arc<gpui::Image>| image.bytes().to_vec();
        for transport in [Transport::Play, Transport::Next] {
            let gloof = bytes(glyphs::transport(
                transport,
                IconPack::Gloof,
                color,
                side,
                scale,
            ));
            for pack in [IconPack::Lucide, IconPack::Fluent, IconPack::Phosphor] {
                let drawn = bytes(glyphs::transport(transport, pack, color, side, scale));
                assert_ne!(drawn, gloof, "{pack:?} {transport:?}");
            }
        }
        for key in ["rain", "partly_night"] {
            let gloof = bytes(glyphs::weather(key, IconPack::Gloof, color, side, scale));
            let lucide = bytes(glyphs::weather(key, IconPack::Lucide, color, side, scale));
            let phosphor = bytes(glyphs::weather(key, IconPack::Phosphor, color, side, scale));
            assert_ne!(lucide, gloof, "{key}");
            assert_ne!(lucide, phosphor, "{key}");
        }
    }

    #[test]
    fn a_free_icon_draws_every_state_of_its_module_and_nothing_is_read_without_one() {
        use crate::glyphs::{self, NetGlyph, Speaker};
        // Nothing declared: no free icon anywhere.
        assert_eq!(
            Theme::from_style(&style(&[])).icons.free,
            FreeIcons::default()
        );
        let theme = Theme::from_style(&style(&[
            ("modules.net.icon", "phosphor:wifi-high"),
            ("bar.modules.vol.icon", "lucide:volume-2"),
            ("modules.notifications.icon", "fluent:alert"),
            // Not an icon of any catalogue: ignored, the pack's icons stay.
            ("modules.cpu.icon", "lucide:no-such-icon-at-all"),
            // The pack of a module that has a free icon is still read.
            ("modules.net.icon.pack", "lucide"),
        ]));
        let free = theme.icons.free;
        assert!(free.net.is_some() && free.vol.is_some() && free.notifications.is_some());
        assert_eq!(free.cpu, None, "an invalid key is ignored");
        assert_eq!(free.of_topic("net"), free.net);
        assert_eq!(free.of_topic("bat"), None);
        assert_eq!(theme.icons.net, IconPack::Lucide);

        let (color, side, scale) = (Rgba::new(0.8, 0.8, 0.8, 1.), 15., 2.);
        let bytes = |image: std::sync::Arc<gpui::Image>| image.bytes().to_vec();
        // The network: the same icon in every state, whatever the link, over the pack's own icons.
        let key = free.net.unwrap();
        let drawn = bytes(glyphs::free(key, color, side, scale).expect("the icon"));
        let states = [
            NetGlyph::Static,
            NetGlyph::Wifi { arcs: 0 },
            NetGlyph::Wifi { arcs: 2 },
            NetGlyph::Ethernet,
            NetGlyph::Offline { wired: true },
            NetGlyph::Offline { wired: false },
            NetGlyph::Airplane,
        ];
        for state in states {
            let free_state =
                glyphs::network_with(state, theme.icons.net, Some(key), color, None, side, scale);
            assert_eq!(bytes(free_state), drawn, "{state:?}");
        }
        let pack_only = glyphs::network(
            NetGlyph::Wifi { arcs: 2 },
            theme.icons.net,
            color,
            None,
            side,
            scale,
        );
        assert_ne!(
            bytes(pack_only),
            drawn,
            "the pack's icon is not the free one"
        );
        // The warning dot still sits over a free icon: it is a status, not a state of the icon.
        let warned = glyphs::network_with(
            NetGlyph::Static,
            theme.icons.net,
            Some(key),
            color,
            Some(Rgba::new(1., 0.4, 0.2, 1.)),
            side,
            scale,
        );
        assert_ne!(bytes(warned), drawn);
        // Volume and bell: the free icon is what the Bar draws, muted or not, unread or not.
        assert!(!bytes(glyphs::free(free.vol.unwrap(), color, side, scale).unwrap()).is_empty());
        let _ = (Speaker::Muted, Speaker::Full);
        // A free icon takes the colour it is given, like any glyph.
        let white = glyphs::free_body(key, "#ffffff", 1.).unwrap();
        assert!(white.contains("#ffffff") && !white.contains("currentColor"));
    }

    #[test]
    fn the_bar_reads_its_background_frame_and_pills() {
        let theme = Theme::from_style(&style(&[
            ("--bar-background-color", "#10101480"),
            ("--bar-padding-left", "20px"),
            ("--bar-border-bottom-width", "3px"),
            ("--bar-border-bottom-color", "#ff0000"),
            ("--gap", "8px"),
            ("--bar-module-pill-enabled", "1"),
            ("--bar-module-radius", "12px"),
            ("--tray-icon", "18px"),
        ]));
        assert!((theme.background.a - 0.5).abs() < 0.005);
        assert_eq!(theme.padding[3], 20.);
        assert_eq!(theme.border_width[2], 3.);
        assert_eq!(theme.border_color[2], Rgba::new(1., 0., 0., 1.));
        assert_eq!(theme.gap, 8.);
        assert!(theme.pill.enabled);
        assert_eq!(theme.pill.radius, 12.);
        assert_eq!(theme.tray.icon, 18.);
        // The label is the text of the Bar, faded: no colour of its own.
        assert_eq!(theme.label, faded(theme.text, 0.6));
        // Missing token: the starting Gloof value.
        assert_eq!(theme.tray.size, Theme::default().tray.size);
    }

    /// The Icon size of Applications on a Bar reaches its theme: a Bar's own icon size is another
    /// setting.
    #[test]
    fn the_icon_size_of_applications_reaches_the_bar() {
        let theme = Theme::from_style(&themed(&[("bar.modules.applications.icon-size", "30px")]));
        assert_eq!(theme.applications.icon, 30.);
    }

    /// The style a surface resolves: the registry defaults, then a Theme that sets `ids`. A Theme
    /// declaration is named by the first CSS alias of its id, or by the id itself, as the core
    /// does (`loof-core`'s `theme_layer`).
    fn themed(ids: &[(&str, &str)]) -> Style {
        let name_of = |id: &str| {
            loof_registry::Registry
                .param(id)
                .and_then(|param| param.aliases.first().copied())
                .map_or(id, |alias| alias.rsplit(':').next().unwrap_or(alias))
                .to_owned()
        };
        resolve(
            bar::tokens(),
            &[
                loof_style::derive::registry_layer(bar::tokens()),
                Layer {
                    origin: Origin::Theme,
                    declarations: ids
                        .iter()
                        .map(|(id, raw)| Declaration {
                            name: name_of(id),
                            raw: (*raw).to_owned(),
                        })
                        .collect(),
                },
            ],
        )
    }

    fn rgb(hex: u32) -> Rgba {
        rgba((hex << 8) | 0xff)
    }

    /// The veil of the system materials defaults to the historical constants, and the Bar
    /// reads its own keys (the color without its alpha, the opacities clamped).
    #[test]
    fn the_bar_reads_its_veil_and_defaults_to_the_historical_one() {
        use loof_shell_native::material_surface::SystemVeil;
        assert_eq!(Theme::default().veil, SystemVeil::default());
        assert_eq!(
            Theme::from_style(&themed(&[])).veil,
            SystemVeil::default(),
            "the registry default is the historical veil"
        );
        let veil = Theme::from_style(&themed(&[
            ("bar.background.veil.color", "#102030"),
            ("bar.background.veil.strength", "0.8"),
            ("bar.background.veil.depth", "0.1"),
        ]))
        .veil;
        assert_eq!(veil.color, (0x10, 0x20, 0x30));
        assert_eq!((veil.strength, veil.depth), (0.8, 0.1));
        let inherited = Theme::from_style(&themed(&[("shell.background.veil.strength", "0.6")]));
        assert_eq!(inherited.veil.strength, 0.6, "the Bar follows the Shell");
    }

    /// `pill` with its colours rounded to four decimals: a `color-mix` alpha and a faded colour
    /// may differ in the last bit of a channel.
    fn rounded(pill: &Pill) -> Pill {
        let round = |c: Rgba| {
            let r = |v: f32| (v * 10_000.).round() / 10_000.;
            Rgba::new(r(c.r), r(c.g), r(c.b), r(c.a))
        };
        let mut out = pill.clone();
        out.background = round(out.background);
        out.text = round(out.text);
        out.border_color = round(out.border_color);
        out.shadow.color = round(out.shadow.color);
        out
    }

    /// The chip of the default style, as the Bar drew it before the chip became a part of every
    /// module (`bar.chips.*`): the same numbers for the base and for each of the 24 types.
    fn chip_before(enabled: bool) -> Pill {
        Pill {
            enabled,
            // `palette.plane.raised` with an 82% alpha.
            background: faded(rgb(0x14161c), 0.82),
            // `palette.text.default`.
            text: rgb(0xc9cdd8),
            // `palette.border.subtle`.
            border_color: rgb(0x23252e),
            border_width: 1.,
            // `shape.radius-pill`.
            radius: 999.,
            padding: [10., 10.],
            inset: 4.,
            shadow: Shadow {
                x: 0.,
                y: 4.,
                blur: 16.,
                spread: 0.,
                // `#000000` with a 24% alpha.
                color: faded(rgba(0x000000ff), 0.24),
            },
        }
    }

    #[test]
    fn the_default_chip_of_every_type_is_the_chip_the_bar_drew_before() {
        for (enabled, declarations) in [
            (false, vec![]),
            (true, vec![("modules.common.chip.enabled", "1")]),
        ] {
            let theme = Theme::from_style(&themed(&declarations));
            let before = rounded(&chip_before(enabled));
            assert_eq!(
                rounded(&theme.pill),
                before,
                "the base chip, enabled = {enabled}"
            );
            for kind in ChipKind::ALL {
                assert_eq!(
                    rounded(theme.chip(kind)),
                    before,
                    "{}: its chip follows the base, enabled = {enabled}",
                    kind.registry_id()
                );
            }
            assert!(!theme.glass_islands);
            assert_eq!(theme.any_chip(), enabled);
        }
    }

    #[test]
    fn a_type_override_changes_the_chip_of_that_type_only() {
        let theme = Theme::from_style(&themed(&[
            ("modules.common.chip.enabled", "1"),
            ("modules.cpu.chip.background.color", "#ff0000"),
        ]));
        let plain = rounded(&chip_before(true));
        // The alpha belongs to the colour: an opaque red is drawn opaque.
        let red = Pill {
            background: Rgba::new(1., 0., 0., 1.),
            ..plain.clone()
        };
        assert_eq!(rounded(theme.chip(ChipKind::Cpu)), red);
        for kind in ChipKind::ALL.into_iter().filter(|k| *k != ChipKind::Cpu) {
            assert_eq!(rounded(theme.chip(kind)), plain, "{}", kind.registry_id());
        }
        assert_eq!(
            rounded(&theme.pill),
            plain,
            "the base, and so the update element"
        );
    }

    /// The chips follow the Bar's text color, unless the Theme sets their own.
    #[test]
    fn the_chip_text_follows_the_text_color_of_the_bar_unless_a_chip_sets_its_own() {
        let default = Theme::from_style(&themed(&[]));
        assert_eq!(default.pill.text, default.text, "the same color by default");
        let red = Rgba::new(1., 0., 0., 1.);
        let theme = Theme::from_style(&themed(&[
            ("modules.common.chip.enabled", "1"),
            ("bar.composed.text", "#ff0000"),
        ]));
        assert_eq!(theme.text, red);
        assert_eq!(theme.pill.text, red, "the base chip");
        for kind in ChipKind::ALL {
            assert_eq!(theme.chip(kind).text, red, "{}", kind.registry_id());
        }
        let own = Theme::from_style(&themed(&[
            ("bar.composed.text", "#ff0000"),
            ("modules.cpu.chip.text.color", "#00ff00"),
        ]));
        assert_eq!(own.chip(ChipKind::Cpu).text, Rgba::new(0., 1., 0., 1.));
        assert_eq!(own.chip(ChipKind::Ram).text, red);
        let base = Theme::from_style(&themed(&[
            ("bar.composed.text", "#ff0000"),
            ("modules.common.chip.text.color", "#0000ff"),
        ]));
        assert_eq!(base.text, red, "the band keeps its own text");
        assert_eq!(
            base.chip(ChipKind::DateTime).text,
            Rgba::new(0., 0., 1., 1.)
        );
    }

    /// 13 px everywhere by default, All modules moves every module, and a type's own size
    /// wins over it.
    #[test]
    fn the_text_size_of_a_type_wins_over_the_common_one() {
        let default = Theme::from_style(&themed(&[])).text_sizes;
        assert_eq!(
            default,
            TextSizes::default(),
            "the 13 px the Bar always drew"
        );
        for kind in ChipKind::ALL {
            assert_eq!(default.of(kind), 13., "{}", kind.registry_id());
        }
        let sizes = Theme::from_style(&themed(&[
            ("modules.common.text-size", "15px"),
            ("modules.datetime.text-size", "18px"),
        ]))
        .text_sizes;
        assert_eq!(sizes.common, 15.);
        assert_eq!(sizes.of(ChipKind::DateTime), 18., "the clock alone");
        for kind in ChipKind::ALL
            .into_iter()
            .filter(|k| *k != ChipKind::DateTime)
        {
            assert_eq!(sizes.of(kind), 15., "{}", kind.registry_id());
        }
        let clock =
            Theme::from_style(&themed(&[("modules.datetime.text-size", "18px")])).text_sizes;
        assert_eq!((clock.common, clock.of(ChipKind::DateTime)), (13., 18.));
        assert_eq!(clock.of(ChipKind::Cpu), 13.);
    }

    #[test]
    fn the_base_reaches_every_type_that_sets_nothing_and_a_type_may_set_its_own_enabled() {
        let theme = Theme::from_style(&themed(&[
            ("modules.common.chip.radius", "6px"),
            ("modules.common.chip.border.width", "3px"),
            ("modules.datetime.chip.enabled", "1"),
            ("modules.net.chip.radius", "2px"),
            ("modules.common.chip.size.inset", "7px"),
        ]));
        assert!(!theme.pill.enabled, "the base chip stays off");
        for kind in ChipKind::ALL {
            let chip = theme.chip(kind);
            assert_eq!(
                chip.enabled,
                kind == ChipKind::DateTime,
                "{}",
                kind.registry_id()
            );
            assert_eq!(chip.border_width, 3.);
            assert_eq!(chip.inset, 7., "every chip shares the base inset");
            assert_eq!(
                chip.radius,
                if kind == ChipKind::Net { 2. } else { 6. },
                "{}",
                kind.registry_id()
            );
        }
        assert!(theme.any_chip(), "one enabled chip is enough");
    }

    /// The background of a Bar spans its edge unless the Theme asks for one per zone.
    #[test]
    fn the_extent_of_the_background_is_read_from_the_theme() {
        assert_eq!(Theme::default().extent, loof_style::DockExtent::Fill);
        let theme = Theme::from_style(&themed(&[("bar.frame.extent", "content")]));
        assert_eq!(theme.extent, loof_style::DockExtent::Content);
        let theme = Theme::from_style(&themed(&[("--bar-frame-extent", "content")]));
        assert_eq!(theme.extent, loof_style::DockExtent::Content);
    }

    #[test]
    fn the_islands_glass_is_a_setting_of_the_bar_glass() {
        let theme = Theme::from_style(&themed(&[("bar.background.islands", "1")]));
        assert!(theme.glass_islands);
        // The former names still answer.
        let theme = Theme::from_style(&themed(&[("--bar-module-glass", "1")]));
        assert!(theme.glass_islands);
    }

    /// The `design` of the Start and System menu buttons drew them through `artwork::design_svg`;
    /// the picture a default style must still draw.
    fn old_design(design: loof_style::artwork::Design, palette: crate::glyphs::Palette) -> Vec<u8> {
        let (body, view_box) = loof_style::artwork::design_svg(design, &palette.artwork());
        let document = glyphs::svg_document(&body, view_box, 18., 18., 2.);
        glyphs::image(document).bytes().to_vec()
    }

    /// The playback controls of Media and the icon of Date & time take `Icon color`, and
    /// `auto` draws them as it always did; the cover and the timer ring are not in one ink.
    #[test]
    fn icon_color_reaches_the_controls_of_media_and_the_icon_of_date_and_time() {
        use crate::glyphs;
        use loof_style::artwork::Transport;
        let bytes = |image: std::sync::Arc<gpui::Image>| image.bytes().to_vec();
        let (ink, green) = (Rgba::new(0.8, 0.8, 0.8, 1.), rgb(0x47c78a));
        let controls = |ink: Rgba| {
            [
                Transport::Play,
                Transport::Pause,
                Transport::Previous,
                Transport::Next,
            ]
            .map(|transport| bytes(glyphs::transport(transport, IconPack::Gloof, ink, 14., 2.)))
        };
        let clock = |ink: Rgba| {
            bytes(glyphs::free(IconKey::parse("lucide:clock").unwrap(), ink, 15., 2.).unwrap())
        };

        // Nothing set: `auto`, the ink each place gives the glyph, pixel for pixel.
        let auto = Theme::from_style(&themed(&[])).icon_inks;
        for kind in [ChipKind::Media, ChipKind::DateTime] {
            assert_eq!(auto.of(kind), None, "{kind:?}");
            assert_eq!(auto.ink(kind, ink), ink, "{kind:?}");
        }
        assert_eq!(controls(auto.ink(ChipKind::Media, ink)), controls(ink));
        assert_eq!(clock(auto.ink(ChipKind::DateTime, ink)), clock(ink));

        // A colour on All modules reaches both, as one ink in every state of the controls; never
        // the Tray, whose icons are bitmaps.
        let all = Theme::from_style(&themed(&[("modules.common.icon-color", "#47c78a")])).icon_inks;
        for kind in [ChipKind::Media, ChipKind::DateTime] {
            assert_eq!(all.of(kind), Some(green), "{kind:?}");
        }
        assert_eq!(all.of(ChipKind::Tray), None);
        assert_eq!(controls(all.ink(ChipKind::Media, ink)), controls(green));
        assert_ne!(controls(all.ink(ChipKind::Media, ink)), controls(ink));
        assert_eq!(clock(all.ink(ChipKind::DateTime, ink)), clock(green));
        assert_ne!(clock(all.ink(ChipKind::DateTime, ink)), clock(ink));

        // Each module may set its own, `auto` included, while the others follow All modules.
        let own = Theme::from_style(&themed(&[
            ("modules.common.icon-color", "#47c78a"),
            ("modules.media.icon-color", "#ff0000"),
            ("modules.datetime.icon-color", "auto"),
        ]))
        .icon_inks;
        assert_eq!(own.of(ChipKind::Media), Some(rgb(0xff0000)));
        assert_eq!(own.of(ChipKind::DateTime), None);
        assert_eq!(own.of(ChipKind::Cpu), Some(green));
    }

    /// `auto` is the look the icons already had, and a colour paints them whole.
    #[test]
    fn icon_color_is_auto_by_default_and_paints_the_icons_of_the_modules_that_follow() {
        use crate::glyphs::{self, Palette};
        let bytes = |image: std::sync::Arc<gpui::Image>| image.bytes().to_vec();
        let (palette, ink, green) = (
            Palette::default(),
            Rgba::new(0.8, 0.8, 0.8, 1.),
            rgb(0x47c78a),
        );
        let drawing = |face: Face, palette: Palette, ink: Rgba| {
            bytes(glyphs::face(face, palette, ink, 18., 2.))
        };

        // Nothing set: every module is on auto, and the icons are what they were, pixel for pixel.
        let auto = Theme::from_style(&themed(&[])).icon_inks;
        assert_eq!(auto, IconInks::default());
        let buttons = ButtonIcons::default();
        for kind in IconInks::KINDS {
            assert_eq!(auto.of(kind), None, "{kind:?}");
            assert_eq!(auto.ink(kind, ink), ink, "{kind:?}");
        }
        for (kind, face) in [
            (ChipKind::Start, buttons.start_face()),
            (ChipKind::SystemMenu, buttons.system_menu_face()),
        ] {
            let (painted, inked) = auto.paint(kind, palette, ink);
            assert_eq!(
                drawing(face, painted, inked),
                drawing(face, palette, ink),
                "{kind:?}"
            );
        }
        let cpu =
            |ink: Rgba| bytes(glyphs::resource("cpu", IconPack::Gloof, ink, 15., 2.).unwrap());
        assert_eq!(cpu(auto.ink(ChipKind::Cpu, ink)), cpu(ink));

        // A colour on All modules reaches every module that draws an icon in one ink, and only them.
        let all = Theme::from_style(&themed(&[("modules.common.icon-color", "#47c78a")])).icon_inks;
        assert_eq!(all.common, Some(green));
        for kind in IconInks::KINDS {
            assert_eq!(all.of(kind), Some(green), "{kind:?}");
        }
        for kind in [ChipKind::Applications, ChipKind::Privacy] {
            assert_eq!(all.of(kind), None, "{kind:?} draws no icon in one ink");
        }
        // Every state of a glyph takes it: the ink of the speaker, muted or not, and of the network.
        assert_ne!(cpu(all.ink(ChipKind::Cpu, ink)), cpu(ink));
        assert_eq!(cpu(all.ink(ChipKind::Cpu, ink)), cpu(green));
        for muted in [false, true] {
            let speaker = |ink: Rgba| {
                bytes(glyphs::volume(
                    glyphs::Speaker::of(muted, Some(64)),
                    IconPack::Gloof,
                    ink,
                    15.,
                    2.,
                ))
            };
            assert_eq!(
                speaker(all.ink(ChipKind::Vol, ink)),
                speaker(green),
                "muted {muted}"
            );
        }

        // A module that sets its own colour keeps it, `auto` included; the others still follow All
        // modules.
        let own = Theme::from_style(&themed(&[
            ("modules.common.icon-color", "#47c78a"),
            ("modules.cpu.icon-color", "#ff0000"),
            ("modules.net.icon-color", "auto"),
        ]))
        .icon_inks;
        assert_eq!(own.of(ChipKind::Cpu), Some(rgb(0xff0000)));
        assert_eq!(own.of(ChipKind::Net), None);
        assert_eq!(own.of(ChipKind::Vol), Some(green));
        assert_eq!(own.ink(ChipKind::Net, ink), ink);

        // The drawings of gloof take it as their primary: Windows colored, Gloof power, the solid
        // eye of Gloofy. The Windows mark keeps its blue.
        let accent = palette.primary;
        for icon in [
            GloofIcon::WindowsColored,
            GloofIcon::GloofPower,
            GloofIcon::Gloofy,
        ] {
            let face = Face::Gloof(icon);
            let (painted, inked) = all.paint(ChipKind::Start, palette, ink);
            assert_eq!(painted.primary, green);
            assert_eq!(inked, green);
            let recoloured = Palette {
                primary: green,
                ..palette
            };
            assert_eq!(
                drawing(face, painted, inked),
                drawing(face, recoloured, green),
                "{icon:?}"
            );
            assert_ne!(
                drawing(face, painted, inked),
                drawing(face, palette, ink),
                "{icon:?}"
            );
        }
        assert_eq!(
            accent, palette.primary,
            "the palette passed in is not touched"
        );
        let (painted, inked) = all.paint(ChipKind::Start, palette, ink);
        assert_eq!(
            drawing(Face::Gloof(GloofIcon::Windows), painted, inked),
            drawing(Face::Gloof(GloofIcon::Windows), palette, ink),
            "Windows keeps its blue"
        );
        // A free icon and the `power` of a pack are one ink: the colour.
        let lucide = Face::Pack(IconPack::Lucide);
        assert_eq!(
            drawing(lucide, painted, inked),
            drawing(lucide, palette, green)
        );
        assert_ne!(
            drawing(lucide, painted, inked),
            drawing(lucide, palette, ink)
        );
        // The System menu's actions keep the text colour of the menu: they are drawn with the ink
        // the menu gives them, which the colour never reaches.
        let action = |ink: Rgba| {
            bytes(glyphs::action_icon(
                "lock",
                None,
                IconPack::Gloof,
                palette,
                ink,
                20.,
                2.,
            ))
        };
        assert_ne!(action(ink), action(green));
    }

    #[test]
    fn a_default_style_draws_the_buttons_and_the_menu_actions_byte_for_byte() {
        use loof_style::artwork::{self, Design};
        let buttons = Theme::from_style(&style(&[])).icons.buttons;
        assert_eq!(buttons, ButtonIcons::default());
        let palette = glyphs::Palette::default();
        let ink = Rgba::new(0.8, 0.8, 0.8, 1.);
        let bytes = |image: std::sync::Arc<gpui::Image>| image.bytes().to_vec();
        // Start: the Windows mark in the Theme colour, the `gloof_windows` of the old default.
        assert_eq!(
            bytes(glyphs::face(buttons.start_face(), palette, ink, 18., 2.)),
            old_design(Design::GloofWindows, palette)
        );
        // The System menu button: the Gloof power, whatever the ink.
        assert_eq!(
            buttons.system_menu_face(),
            Face::Gloof(GloofIcon::GloofPower)
        );
        assert_eq!(
            bytes(glyphs::face(
                buttons.system_menu_face(),
                palette,
                ink,
                18.,
                2.
            )),
            old_design(Design::GloofPower, palette)
        );
        // Each action: the pictogram the menu always drew, in the same stroke.
        for id in ACTION_IDS {
            let body = artwork::action_pictogram(id).expect("a pictogram");
            let drawn = glyphs::image(glyphs::svg_document(
                &format!(
                    r##"<g fill="none" stroke="#cccccc" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" opacity="1">{body}</g>"##
                ),
                "0 0 24 24",
                20.,
                20.,
                2.,
            ));
            let action = glyphs::action_icon(
                id,
                buttons.action(id),
                buttons.system_menu_pack,
                palette,
                ink,
                20.,
                2.,
            );
            assert_eq!(bytes(action), bytes(drawn), "{id}");
        }
    }

    #[test]
    fn the_buttons_resolve_a_free_icon_else_the_power_of_their_pack() {
        // Through the Theme's ids, like the core: `icons.pack` is the foundation the pack inherits.
        let themed = |values: &[(&str, &str)]| {
            let values = values
                .iter()
                .map(|(id, value)| ((*id).to_owned(), (*value).to_owned()))
                .collect();
            Theme::from_style(&crate::theme_captures::style(bar::tokens(), &values))
                .icons
                .buttons
        };
        let faces = |values: &[(&str, &str)]| {
            let buttons = themed(values);
            (buttons.start_face(), buttons.system_menu_face())
        };
        let gloof = |name: &str| IconKey::parse(&format!("gloof:{name}")).unwrap();
        let lucide = IconKey::parse("lucide:settings-2").unwrap();
        // The pack of the Foundation reaches the System menu, not Start.
        assert_eq!(
            faces(&[("icons.pack", "fluent")]),
            (
                Face::Gloof(GloofIcon::WindowsColored),
                Face::Pack(IconPack::Fluent)
            )
        );
        // The System menu's own pack wins over the Foundation's.
        assert_eq!(
            faces(&[
                ("icons.pack", "fluent"),
                ("modules.system-menu.icon.pack", "gloof")
            ])
            .1,
            Face::Gloof(GloofIcon::GloofPower)
        );
        // A free icon, of a catalogue or of gloof, wins over the pack.
        let (start, menu) = faces(&[
            ("icons.pack", "phosphor"),
            ("modules.start.icon", "gloof:windows"),
            ("modules.system-menu.icon", "lucide:settings-2"),
        ]);
        assert_eq!(start, Face::Gloof(GloofIcon::Windows));
        assert_eq!(menu, Face::Icon(lucide));
        assert!(start.is_mark() && !start.is_tile());
        assert_eq!(
            faces(&[("modules.system-menu.icon", "gloof:gloofy")]).1,
            Face::Gloof(GloofIcon::Gloofy)
        );
        assert!(Face::Gloof(GloofIcon::Gloofy).is_tile());
        assert_eq!(
            faces(&[("modules.start.icon", "gloof:lock")]).0,
            Face::Gloof(GloofIcon::Lock)
        );
        assert_eq!(gloof("lock"), IconKey::of_gloof(GloofIcon::Lock));
        // An unknown key is ignored: the default stays.
        let unknown = Theme::from_style(&style(&[("modules.start.icon", "gloof:no-such-icon")]));
        assert_eq!(
            unknown.icons.buttons.start_face(),
            Face::Gloof(GloofIcon::WindowsColored)
        );
        // The actions: each one's own free icon, none by default.
        let buttons = themed(&[
            ("modules.system-menu.action-icon.lock", "gloof:gloof-power"),
            ("modules.system-menu.action-icon.sign-out", "lucide:log-out"),
        ]);
        assert_eq!(buttons.action("lock"), Some(gloof("gloof-power")));
        assert_eq!(buttons.action("sign_out"), IconKey::parse("lucide:log-out"));
        for id in ["sleep", "restart", "shutdown", "nope"] {
            assert_eq!(buttons.action(id), None, "{id}");
        }
    }

    #[test]
    fn an_action_draws_its_free_icon_else_the_role_of_the_pack_else_gloof() {
        let palette = glyphs::Palette::default();
        let ink = Rgba::new(0.8, 0.8, 0.8, 1.);
        let bytes = |image: std::sync::Arc<gpui::Image>| image.bytes().to_vec();
        let action = |free: Option<IconKey>, pack: IconPack| {
            bytes(glyphs::action_icon(
                "lock", free, pack, palette, ink, 20., 2.,
            ))
        };
        let own = IconKey::parse("lucide:key").unwrap();
        let (c, a) = (format!("#{:06x}", ink.to_u32() >> 8), ink.a);
        // The role of a pack, drawn in its box like every pack glyph.
        for pack in [IconPack::Lucide, IconPack::Fluent, IconPack::Phosphor] {
            let glyph = loof_style::icons::glyph(pack, loof_style::IconRole::Lock, &c, a).unwrap();
            let drawn = glyphs::image(glyphs::svg_document(
                &glyph.in_24_box(),
                "0 0 24 24",
                20.,
                20.,
                2.,
            ));
            assert_eq!(action(None, pack), bytes(drawn), "{pack:?}");
            // The free icon wins over the role, in whatever pack the menu is.
            assert_eq!(
                action(Some(own), pack),
                bytes(glyphs::free(own, ink, 20., 2.).unwrap())
            );
            assert_ne!(action(None, pack), action(Some(own), pack));
        }
        // The gloof pack and a gloof free icon: the pictogram, the same one.
        let pictogram = action(None, IconPack::Gloof);
        let key = IconKey::parse("gloof:lock").unwrap();
        assert_eq!(action(Some(key), IconPack::Lucide), pictogram);
        assert_ne!(action(None, IconPack::Lucide), pictogram);
    }

    #[test]
    fn the_dock_reads_the_same_button_icons() {
        let values: std::collections::BTreeMap<String, String> = [
            ("icons.pack", "lucide"),
            ("modules.start.icon", "gloof:gloofy"),
            (
                "modules.system-menu.action-icon.sleep",
                "fluent:weather-moon",
            ),
        ]
        .map(|(id, value)| (id.to_owned(), value.to_owned()))
        .into();
        let style = crate::theme_captures::style(loof_style::dock::tokens(), &values);
        let theme = crate::dock_theme::Theme::from_style(&style);
        assert_eq!(
            theme.icons.buttons.start_face(),
            Face::Gloof(GloofIcon::Gloofy)
        );
        assert_eq!(
            theme.icons.buttons.system_menu_face(),
            Face::Pack(IconPack::Lucide)
        );
        assert_eq!(
            theme.icons.buttons.action("sleep"),
            IconKey::parse("fluent:weather-moon")
        );
        assert_eq!(
            crate::dock_theme::Theme::from_style(&Style::default())
                .icons
                .buttons,
            ButtonIcons::default()
        );
    }

    #[test]
    fn the_chip_kinds_are_the_types_of_the_chip_part_of_the_registry() {
        let base = loof_registry::Registry
            .param("modules.common.chip.enabled")
            .expect("the base toggle");
        let ours: Vec<&str> = ChipKind::ALL
            .iter()
            .map(|kind| kind.registry_id())
            .collect();
        assert_eq!(ours, base.types, "the same types, in the same order");
        for kind in ChipKind::ALL {
            let id = format!("modules.{}.chip.enabled", kind.registry_id());
            assert!(
                loof_registry::Registry.param(&id).is_some(),
                "{id} is generated"
            );
        }
    }

    /// A Theme that differs from the default in every kind of field the blend treats.
    fn another_theme() -> Theme {
        let base = Theme::default();
        let mut chips = base.chips.clone();
        chips[2].background = Rgba::new(0.3, 0.6, 0.9, 0.8);
        chips[2].radius += 4.;
        chips[5].enabled = !chips[5].enabled;
        let mut icon_inks = base.icon_inks;
        icon_inks.common = Some(Rgba::new(1., 0.5, 0., 1.));
        Theme {
            background: Rgba::new(0.9, 0.1, 0.2, 0.4),
            material: loof_style::Material::Acrylic,
            blur_radius: base.blur_radius + 5.,
            margin: [4., 6., 8., 10.],
            padding: [1., 2., 3., 4.],
            border_width: [2., 2., 0., 1.],
            border_color: [Rgba::new(0., 1., 0., 1.); 4],
            radius: [3., 6., 9., 12.],
            text: Rgba::new(0.1, 0.1, 0.1, 1.),
            gap: base.gap + 8.,
            pill: Pill {
                shadow: Shadow {
                    x: -2.,
                    y: 3.,
                    blur: 9.,
                    spread: -1.,
                    color: Rgba::new(0., 0., 0., 0.5),
                },
                ..base.pill.clone()
            },
            chips,
            glass_islands: !base.glass_islands,
            tray: Tray {
                icon: base.tray.icon + 4.,
                ..base.tray
            },
            applications: Applications {
                idle_opacity: 0.3,
                icon: base.applications.icon + 6.,
                ..base.applications
            },
            icon_inks,
            datetime_icon_gap: base.datetime_icon_gap + 3.,
            bluetooth_battery: BluetoothBattery {
                size: base.bluetooth_battery.size + 2.,
                color: Rgba::new(0.5, 0.5, 0.9, 1.),
            },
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
    fn the_bar_theme_blend_is_exact_at_both_ends() {
        let (a, b) = (Theme::default(), another_theme());
        assert_ne!(a, b);
        assert_eq!(a.blend(&b, Mix::START), a);
        assert_eq!(a.blend(&b, Mix::END), b);
    }

    #[test]
    fn the_bar_theme_blend_of_a_value_with_itself_is_that_value() {
        for theme in [Theme::default(), another_theme()] {
            for mix in mixes() {
                assert_eq!(theme.blend(&theme, mix), theme, "{mix:?}");
            }
        }
    }

    #[test]
    fn the_bar_theme_blend_keeps_the_margin_inside_its_travel_and_the_sizes_non_negative() {
        let (a, b) = (Theme::default(), another_theme());
        let past = Mix {
            size: 1.1,
            bounded: 1.,
            color: 1.,
        };
        let blended = a.blend(&b, past);
        for side in 0..4 {
            assert!(blended.margin[side] <= b.margin[side], "no overshoot");
        }
        let before = Mix {
            size: -0.5,
            bounded: 0.,
            color: 0.,
        };
        let blended = a.blend(&b, before);
        assert!(blended.radius.iter().all(|r| *r >= 0.));
        assert!(blended.padding.iter().all(|p| *p >= 0.));
    }
}
