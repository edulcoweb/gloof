//! Icon packs for the glyphs of the Bar's modules.
//!
//! A pack draws a chosen subset of *roles* (`cpu`, `net.wifi.2`, `vol.muted`, `bell.unread`…), not
//! a whole icon set: the files under `assets/icon-packs/<pack>/<role>.svg` are verbatim copies of one
//! upstream icon each, vetted against an allow-list of drawing elements (see the notices in
//! `THIRD-PARTY-NOTICES.md`). The packs are:
//!
//! | Pack | Upstream | Revision | Box |
//! | --- | --- | --- | --- |
//! | `lucide` | `lucide-icons/lucide`, `icons/` | tag `1.61.0` (`c29c276f`) | 24 |
//! | `fluent` | `microsoft/fluentui-system-icons`, `assets/<Name>/SVG/…_20_regular.svg` | tag `1.1.344` (`a347af95`) | 20 |
//! | `phosphor` | `phosphor-icons/core`, `assets/regular/` | commit `2b75f3ad` (after `v2.0.8`, which has no `memory` or `network`) | 256 |
//!
//! The upstream icon chosen for each role (`—`: the pack has none, gloof's drawing stands in):
//!
//! | Role | Lucide | Fluent (`ic_fluent_…_20_regular`) | Phosphor (regular) |
//! | --- | --- | --- | --- |
//! | `cpu` | `cpu` | `developer_board` | `cpu` |
//! | `ram` | `memory-stick` | `ram` | `memory` |
//! | `disk` | `hard-drive` | `hard_drive` | `hard-drive` |
//! | `net.wifi.0` … `net.wifi.3` | `wifi-zero`, `wifi-low`, `wifi-high`, `wifi` | `wifi_4`, `wifi_3`, `wifi_2`, `wifi_1` | `wifi-none`, `wifi-low`, `wifi-medium`, `wifi-high` |
//! | `net.wifi-off` | `wifi-off` | `wifi_off` | `wifi-slash` |
//! | `net.ethernet` | `ethernet-port` | `plug_connected` (no Ethernet port; the pair of `net.offline`) | `network` |
//! | `net.airplane` | `plane` | `airplane` | `airplane` |
//! | `net.offline` | `unplug` | `plug_disconnected` | `network-slash` |
//! | `vol` | `volume-2` | `speaker_2` | `speaker-high` |
//! | `vol.low` | `volume-1` | `speaker_1` | `speaker-low` |
//! | `vol.muted` | `volume-x` | `speaker_mute` | `speaker-x` |
//! | `bell` | `bell` | `alert` | `bell` |
//! | `bell.unread` | `bell-dot` | `alert_badge` | — (the plain `bell`) |
//! | `power`, `system.shutdown` | `power` | `power` | `power` |
//! | `system.lock` | `lock` | `lock_closed` | `lock` |
//! | `system.sleep` | `moon` | `weather_moon` | `moon` |
//! | `system.sign-out` | `log-out` | `sign_out` | `sign-out` |
//! | `system.restart` | `rotate-cw` | `arrow_clockwise` | `arrow-clockwise` |
//!
//! The last five rows (the System menu's button and its actions) own no
//! file: they are read from the full catalogues of `loof-icons`, at the revisions of its catalogue
//! files (`lucide-static 1.72.0`, `@fluentui/svg-icons 1.1.345`, `@phosphor-icons/core 2.1.1`), in the
//! same box as the files above. `power` and `system.shutdown` are one icon, so that an action can be
//! told from the button by its free icon only.
//!
//! The controls of Media and the conditions of Weather were added later, from the catalogues
//! `loof-icons` embeds (`lucide-static 1.72.0`, `@fluentui/svg-icons 1.1.345` 20 regular,
//! `@phosphor-icons/core 2.1.1` regular): the header of the catalogue as the root, the icon's markup
//! as its content, nothing redrawn. Media draws no shuffle or repeat, so neither is a role.
//!
//! | Role | Lucide | Fluent (catalogue name) | Phosphor (regular) |
//! | --- | --- | --- | --- |
//! | `media.play` | `play` | `play` | `play` |
//! | `media.pause` | `pause` | `pause` | `pause` |
//! | `media.previous` | `skip-back` | `previous` | `skip-back` |
//! | `media.next` | `skip-forward` | `next` | `skip-forward` |
//! | `weather.sun` | `sun` | `weather-sunny` | `sun` |
//! | `weather.moon` | `moon` | `weather-moon` | `moon` |
//! | `weather.partly` | `cloud-sun` | `weather-partly-cloudy-day` | `cloud-sun` |
//! | `weather.partly-night` | `cloud-moon` | `weather-partly-cloudy-night` | `cloud-moon` |
//! | `weather.cloud` | `cloud` | `weather-cloudy` | `cloud` |
//! | `weather.rain` | `cloud-rain` | `weather-rain` | `cloud-rain` |
//! | `weather.snow` | `cloud-snow` | `weather-snow` | `cloud-snow` |
//! | `weather.fog` | `cloud-fog` | `weather-fog` | `cloud-fog` |
//! | `weather.storm` | `cloud-lightning` | `weather-thunderstorm` | `cloud-lightning` |
//!
//! `gloof` is the default and owns no file: its drawings are Rust strings (`artwork`, and the network
//! glyph of the host), which also stand in for any role a pack does not draw. Under gloof, `power` is
//! the Gloof power drawing and `system.*` are the pictograms the System menu has always drawn.
//!
//! Beside the packs, `gloof:<name>` is a pseudo-pack of free icons: the drawings of the Start and
//! System menu buttons and the pictograms of the actions ([`artwork::GloofIcon`]). It is no pack
//! (it is not an [`IconPack`] choice) and draws no role: a key `gloof:lock` is only ever an
//! `IconKey`.
//!
//! The pack is a Theme value (`icons.pack`, `modules.<type>.icon.pack`), resolved once per
//! `ToUi::Style`, for a module in a Bar or in a Dock alike. The renderer asks [`glyph`] for a
//! role and falls back on its own drawing for `None`.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::artwork::GloofIcon;

/// A set of icons the Bar's module glyphs can be drawn from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum IconPack {
    /// The drawings of gloof itself, kept as Rust strings.
    #[default]
    Gloof,
    Lucide,
    Fluent,
    Phosphor,
}

impl IconPack {
    pub const ALL: [Self; 4] = [Self::Gloof, Self::Lucide, Self::Fluent, Self::Phosphor];

    /// The value a Theme writes.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Gloof => "gloof",
            Self::Lucide => "lucide",
            Self::Fluent => "fluent",
            Self::Phosphor => "phosphor",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|pack| pack.key() == key)
    }
}

/// A free icon, one icon of one catalogue (`"lucide:wifi"`): the pack and the icon's position in its
/// catalogue, so that a resolved value stays `Copy`. Under the gloof pack, the catalogue is the fixed
/// list of gloof's own drawings ([`GloofIcon::ALL`], `"gloof:lock"`).
/// The position is only meaningful within one binary: it is resolved and drawn by the same build
/// (the core resolves the style, the host draws it), and never written to a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct IconKey {
    pub pack: IconPack,
    pub index: u32,
}

impl IconKey {
    /// `"<pack>:<name>"` into a key: an unknown pack, a malformed name or an icon the catalogue does
    /// not hold is `None` (inflates the pack on first use; the gloof drawings inflate nothing).
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if let Some(name) = text.strip_prefix("gloof:") {
            let index = GloofIcon::ALL.iter().position(|icon| icon.key() == name)?;
            return Some(Self {
                pack: IconPack::Gloof,
                index: u32::try_from(index).ok()?,
            });
        }
        let (pack, name) = loof_icons::parse_key(text)?;
        let index = loof_icons::Catalog::load(pack).position(name)?;
        Some(Self {
            pack: Self::pack_of(pack),
            index: u32::try_from(index).ok()?,
        })
    }

    fn pack_of(pack: loof_icons::Pack) -> IconPack {
        match pack {
            loof_icons::Pack::Lucide => IconPack::Lucide,
            loof_icons::Pack::Phosphor => IconPack::Phosphor,
            loof_icons::Pack::Fluent => IconPack::Fluent,
        }
    }

    fn catalogue_pack(self) -> Option<loof_icons::Pack> {
        match self.pack {
            IconPack::Gloof => None,
            IconPack::Lucide => Some(loof_icons::Pack::Lucide),
            IconPack::Phosphor => Some(loof_icons::Pack::Phosphor),
            IconPack::Fluent => Some(loof_icons::Pack::Fluent),
        }
    }

    /// The gloof drawing a `gloof:` key names, `None` for an icon of a catalogue.
    pub fn gloof_icon(self) -> Option<GloofIcon> {
        match self.pack {
            IconPack::Gloof => GloofIcon::ALL.get(self.index as usize).copied(),
            _ => None,
        }
    }

    /// The `gloof:` key of a gloof drawing.
    pub fn of_gloof(icon: GloofIcon) -> Self {
        let index = GloofIcon::ALL
            .iter()
            .position(|candidate| *candidate == icon);
        Self {
            pack: IconPack::Gloof,
            index: index.unwrap_or_default() as u32,
        }
    }

    /// The configuration text, `"<pack>:<name>"`.
    pub fn text(self) -> Option<String> {
        if self.pack == IconPack::Gloof {
            return Some(format!("gloof:{}", self.gloof_icon()?.key()));
        }
        let pack = self.catalogue_pack()?;
        let icon = loof_icons::Catalog::load(pack).icon_at(self.index as usize)?;
        Some(icon.key())
    }

    /// The standalone SVG of the icon, drawn in `currentColor` (a gloof drawing keeps the colours it
    /// does not take from the Theme: see [`GloofIcon::svg`]).
    pub fn svg(self) -> Option<String> {
        if self.pack == IconPack::Gloof {
            return Some(self.gloof_icon()?.svg());
        }
        loof_icons::svg_at(self.catalogue_pack()?, self.index as usize)
    }
}

/// A catalogue icon (its standalone SVG, drawn in `currentColor`) as a body of the 24-unit box the
/// glyphs of the Bar share: nested at 24 x 24, so that its own view box (24, 20 or 256 units) is
/// normalised like a pack's, recoloured in `color` (`#rrggbb`) at `opacity`.
pub fn free_body(svg: &str, color: &str, opacity: f32) -> String {
    let nested = svg
        .replacen("<svg ", "<svg width=\"24\" height=\"24\" ", 1)
        .replace("currentColor", color);
    if opacity < 1. {
        format!(r#"<g opacity="{opacity}">{nested}</g>"#)
    } else {
        nested
    }
}

/// The value of `modules.<type>.icon`: empty (or `none`) is no free icon; text that is not an icon of
/// a catalogue (or a `gloof:` drawing) is an error, so that the module keeps the pack's icons.
pub fn parse_icon_key(raw: &str) -> Result<Option<IconKey>, String> {
    let text = raw.trim().trim_matches('"');
    if text.is_empty() || text == "none" {
        return Ok(None);
    }
    IconKey::parse(text)
        .map(Some)
        .ok_or_else(|| format!("unknown icon {text}: expected <pack>:<name>, like lucide:wifi"))
}

/// What an icon says, independently of the pack that draws it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IconRole {
    Cpu,
    Ram,
    Disk,
    /// Wi-Fi with 0 to 3 arcs lit.
    Wifi0,
    Wifi1,
    Wifi2,
    Wifi3,
    WifiOff,
    Ethernet,
    Airplane,
    /// A wired link that is down: the last known link, struck through.
    Offline,
    Vol,
    VolLow,
    VolMuted,
    Bell,
    BellUnread,
    /// The System menu's button.
    Power,
    /// The actions of the System menu (`system.<id>`).
    Lock,
    Sleep,
    SignOut,
    Restart,
    Shutdown,
    /// The transport controls of Media.
    Play,
    Pause,
    Previous,
    Next,
    /// The conditions Weather draws, by the key of `artwork::weather_svg`.
    Sun,
    Moon,
    Partly,
    PartlyNight,
    Cloud,
    Rain,
    Snow,
    Fog,
    Storm,
}

impl IconRole {
    /// The transport controls of Media, in the order of the Flyout.
    pub const MEDIA: [Self; 4] = [Self::Previous, Self::Play, Self::Pause, Self::Next];
    /// The conditions of Weather.
    pub const WEATHER: [Self; 9] = [
        Self::Sun,
        Self::Moon,
        Self::Partly,
        Self::PartlyNight,
        Self::Cloud,
        Self::Rain,
        Self::Snow,
        Self::Fog,
        Self::Storm,
    ];

    pub const ALL: [Self; 35] = [
        Self::Cpu,
        Self::Ram,
        Self::Disk,
        Self::Wifi0,
        Self::Wifi1,
        Self::Wifi2,
        Self::Wifi3,
        Self::WifiOff,
        Self::Ethernet,
        Self::Airplane,
        Self::Offline,
        Self::Vol,
        Self::VolLow,
        Self::VolMuted,
        Self::Bell,
        Self::BellUnread,
        Self::Power,
        Self::Lock,
        Self::Sleep,
        Self::SignOut,
        Self::Restart,
        Self::Shutdown,
        Self::Play,
        Self::Pause,
        Self::Previous,
        Self::Next,
        Self::Sun,
        Self::Moon,
        Self::Partly,
        Self::PartlyNight,
        Self::Cloud,
        Self::Rain,
        Self::Snow,
        Self::Fog,
        Self::Storm,
    ];

    /// The role of a transport control of Media.
    pub const fn transport(transport: crate::artwork::Transport) -> Self {
        use crate::artwork::Transport;
        match transport {
            Transport::Play => Self::Play,
            Transport::Pause => Self::Pause,
            Transport::Previous => Self::Previous,
            Transport::Next => Self::Next,
        }
    }

    /// The role of a Weather condition, by the key the core sends (`sun`, `partly_night`…); a cloud
    /// for any other key, as `artwork::weather_svg` draws it.
    pub fn weather(key: &str) -> Self {
        match key {
            "sun" => Self::Sun,
            "moon" => Self::Moon,
            "partly" => Self::Partly,
            "partly_night" => Self::PartlyNight,
            "rain" => Self::Rain,
            "snow" => Self::Snow,
            "fog" => Self::Fog,
            "storm" => Self::Storm,
            _ => Self::Cloud,
        }
    }

    /// The key of a Weather role in `artwork::weather_svg`; `None` for any other role.
    pub const fn weather_key(self) -> Option<&'static str> {
        Some(match self {
            Self::Sun => "sun",
            Self::Moon => "moon",
            Self::Partly => "partly",
            Self::PartlyNight => "partly_night",
            Self::Cloud => "cloud",
            Self::Rain => "rain",
            Self::Snow => "snow",
            Self::Fog => "fog",
            Self::Storm => "storm",
            _ => return None,
        })
    }

    /// The role name, which is also the file stem of the vetted SVG.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Ram => "ram",
            Self::Disk => "disk",
            Self::Wifi0 => "net.wifi.0",
            Self::Wifi1 => "net.wifi.1",
            Self::Wifi2 => "net.wifi.2",
            Self::Wifi3 => "net.wifi.3",
            Self::WifiOff => "net.wifi-off",
            Self::Ethernet => "net.ethernet",
            Self::Airplane => "net.airplane",
            Self::Offline => "net.offline",
            Self::Vol => "vol",
            Self::VolLow => "vol.low",
            Self::VolMuted => "vol.muted",
            Self::Bell => "bell",
            Self::BellUnread => "bell.unread",
            Self::Power => "power",
            Self::Lock => "system.lock",
            Self::Sleep => "system.sleep",
            Self::SignOut => "system.sign-out",
            Self::Restart => "system.restart",
            Self::Shutdown => "system.shutdown",
            Self::Play => "media.play",
            Self::Pause => "media.pause",
            Self::Previous => "media.previous",
            Self::Next => "media.next",
            Self::Sun => "weather.sun",
            Self::Moon => "weather.moon",
            Self::Partly => "weather.partly",
            Self::PartlyNight => "weather.partly-night",
            Self::Cloud => "weather.cloud",
            Self::Rain => "weather.rain",
            Self::Snow => "weather.snow",
            Self::Fog => "weather.fog",
            Self::Storm => "weather.storm",
        }
    }

    /// The role of a System menu action, by its configuration id (`sign_out`).
    pub fn of_action(id: &str) -> Option<Self> {
        Some(match id {
            "lock" => Self::Lock,
            "sleep" => Self::Sleep,
            "sign_out" => Self::SignOut,
            "restart" => Self::Restart,
            "shutdown" => Self::Shutdown,
            _ => return None,
        })
    }

    /// The Wi-Fi role with `arcs` arcs lit (at most 3).
    pub const fn wifi(arcs: u8) -> Self {
        match arcs {
            0 => Self::Wifi0,
            1 => Self::Wifi1,
            2 => Self::Wifi2,
            _ => Self::Wifi3,
        }
    }

    /// The plainer role a pack falls back on when it does not draw this state variant: an unread bell
    /// is still a bell (the Bar's count badge says "unread"), and a low volume is still a speaker.
    /// Other roles have no stand-in: a muted speaker or a struck-through link must not look live.
    pub const fn base(self) -> Option<Self> {
        match self {
            Self::BellUnread => Some(Self::Bell),
            Self::VolLow => Some(Self::Vol),
            _ => None,
        }
    }
}

/// Role files of a pack, vetted upstream icons embedded as they are. `None` is a role the pack does
/// not draw (Phosphor has no unread bell; its plain bell stands in, see [`IconRole::base`]).
macro_rules! pack_files {
    ($pack:literal: $($role:ident = $file:literal),* $(,)?) => {
        &[$((IconRole::$role, include_str!(concat!("../assets/icon-packs/", $pack, "/", $file, ".svg")))),*]
    };
}

const LUCIDE: &[(IconRole, &str)] = pack_files!("lucide":
    Cpu = "cpu", Ram = "ram", Disk = "disk",
    Wifi0 = "net.wifi.0", Wifi1 = "net.wifi.1", Wifi2 = "net.wifi.2", Wifi3 = "net.wifi.3",
    WifiOff = "net.wifi-off", Ethernet = "net.ethernet", Airplane = "net.airplane",
    Offline = "net.offline", Vol = "vol", VolLow = "vol.low", VolMuted = "vol.muted",
    Bell = "bell", BellUnread = "bell.unread",
    Play = "media.play", Pause = "media.pause", Previous = "media.previous", Next = "media.next",
    Sun = "weather.sun", Moon = "weather.moon", Partly = "weather.partly",
    PartlyNight = "weather.partly-night", Cloud = "weather.cloud", Rain = "weather.rain",
    Snow = "weather.snow", Fog = "weather.fog", Storm = "weather.storm",
);
const FLUENT: &[(IconRole, &str)] = pack_files!("fluent":
    Cpu = "cpu", Ram = "ram", Disk = "disk",
    Wifi0 = "net.wifi.0", Wifi1 = "net.wifi.1", Wifi2 = "net.wifi.2", Wifi3 = "net.wifi.3",
    WifiOff = "net.wifi-off", Ethernet = "net.ethernet", Airplane = "net.airplane",
    Offline = "net.offline", Vol = "vol", VolLow = "vol.low", VolMuted = "vol.muted",
    Bell = "bell", BellUnread = "bell.unread",
    Play = "media.play", Pause = "media.pause", Previous = "media.previous", Next = "media.next",
    Sun = "weather.sun", Moon = "weather.moon", Partly = "weather.partly",
    PartlyNight = "weather.partly-night", Cloud = "weather.cloud", Rain = "weather.rain",
    Snow = "weather.snow", Fog = "weather.fog", Storm = "weather.storm",
);
const PHOSPHOR: &[(IconRole, &str)] = pack_files!("phosphor":
    Cpu = "cpu", Ram = "ram", Disk = "disk",
    Wifi0 = "net.wifi.0", Wifi1 = "net.wifi.1", Wifi2 = "net.wifi.2", Wifi3 = "net.wifi.3",
    WifiOff = "net.wifi-off", Ethernet = "net.ethernet", Airplane = "net.airplane",
    Offline = "net.offline", Vol = "vol", VolLow = "vol.low", VolMuted = "vol.muted",
    Bell = "bell",
    Play = "media.play", Pause = "media.pause", Previous = "media.previous", Next = "media.next",
    Sun = "weather.sun", Moon = "weather.moon", Partly = "weather.partly",
    PartlyNight = "weather.partly-night", Cloud = "weather.cloud", Rain = "weather.rain",
    Snow = "weather.snow", Fog = "weather.fog", Storm = "weather.storm",
);

/// The roles a pack reads from the catalogues of `loof-icons` rather than from a file, and the icon
/// of each pack (Lucide, Fluent, Phosphor) that draws it, by its name in the catalogue.
const CATALOGUED: [(IconRole, [&str; 3]); 6] = [
    (IconRole::Power, ["power", "power", "power"]),
    (IconRole::Lock, ["lock", "lock-closed", "lock"]),
    (IconRole::Sleep, ["moon", "weather-moon", "moon"]),
    (IconRole::SignOut, ["log-out", "sign-out", "sign-out"]),
    (
        IconRole::Restart,
        ["rotate-cw", "arrow-clockwise", "arrow-clockwise"],
    ),
    (IconRole::Shutdown, ["power", "power", "power"]),
];

/// The catalogue icon of a role the pack reads from its catalogue (see [`CATALOGUED`]).
fn catalogued(pack: IconPack, role: IconRole) -> Option<String> {
    let (catalogue, slot) = match pack {
        IconPack::Gloof => return None,
        IconPack::Lucide => (loof_icons::Pack::Lucide, 0),
        IconPack::Fluent => (loof_icons::Pack::Fluent, 1),
        IconPack::Phosphor => (loof_icons::Pack::Phosphor, 2),
    };
    let (_, names) = CATALOGUED
        .iter()
        .find(|(candidate, _)| *candidate == role)?;
    loof_icons::svg(catalogue, names[slot])
}

/// The upstream file of `role` in `pack`: as embedded, or the standalone SVG of its catalogue icon.
pub fn source(pack: IconPack, role: IconRole) -> Option<Cow<'static, str>> {
    let files = match pack {
        IconPack::Gloof => return None,
        IconPack::Lucide => LUCIDE,
        IconPack::Fluent => FLUENT,
        IconPack::Phosphor => PHOSPHOR,
    };
    files
        .iter()
        .find(|(candidate, _)| *candidate == role)
        .map(|(_, svg)| Cow::Borrowed(*svg))
        .or_else(|| catalogued(pack, role).map(Cow::Owned))
}

/// Ink of the upstream files, written as the colour to substitute: Lucide and Phosphor paint with
/// `currentColor`, Fluent with the fixed `#212121`.
const INKS: [&str; 2] = ["currentColor", "#212121"];

/// An upstream icon split into its box and its drawing.
struct Parsed {
    /// Side of the square `viewBox`.
    side: f32,
    /// The root element's presentation attributes (`fill`, `stroke`, `stroke-width`…), then its content.
    template: String,
}

/// Splits an upstream file: the square `viewBox` it draws in, and its content wrapped in a group that
/// carries the root's presentation attributes (`<svg>` attributes do not inherit into a `<g>` of
/// another document, so the group stands in for the root).
fn parse(svg: &str) -> Option<Parsed> {
    let start = svg.find("<svg")?;
    let tag_end = start + svg[start..].find('>')?;
    let attributes = &svg[start + "<svg".len()..tag_end];
    let end = svg.rfind("</svg>")?;
    let content = svg.get(tag_end + 1..end)?.trim();
    let mut side = None;
    let mut presentation = String::new();
    let mut rest = attributes;
    while let Some(equals) = rest.find('=') {
        let name = rest[..equals].trim();
        let after = &rest[equals + 1..];
        let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let value_end = after[1..].find(quote)? + 1;
        let value = &after[1..value_end];
        match name {
            "viewBox" => {
                let numbers: Vec<f32> = value
                    .split_whitespace()
                    .filter_map(|n| n.parse().ok())
                    .collect();
                if let [0., 0., width, height] = numbers[..]
                    && width == height
                {
                    side = Some(width);
                }
            }
            "xmlns" | "width" | "height" => {}
            _ => presentation.push_str(&format!(r#" {name}="{value}""#)),
        }
        rest = &after[value_end + 1..];
    }
    Some(Parsed {
        side: side?,
        template: format!("<g{presentation}>{content}</g>"),
    })
}

/// The files of `pack`, parsed once, the first time that pack is drawn: a Bar on the default gloof
/// pack never parses anything.
fn parsed(pack: IconPack) -> Option<&'static HashMap<IconRole, Parsed>> {
    static PARSED: [OnceLock<HashMap<IconRole, Parsed>>; 3] =
        [OnceLock::new(), OnceLock::new(), OnceLock::new()];
    let slot = match pack {
        IconPack::Gloof => return None,
        IconPack::Lucide => 0,
        IconPack::Fluent => 1,
        IconPack::Phosphor => 2,
    };
    Some(PARSED[slot].get_or_init(|| {
        IconRole::ALL
            .into_iter()
            .filter_map(|role| Some((role, source(pack, role).and_then(|svg| parse(&svg))?)))
            .collect()
    }))
}

/// An icon of a pack, ready to sit in an SVG document.
#[derive(Clone, Debug, PartialEq)]
pub struct Glyph {
    /// Side of the square box the drawing is made in: 24 (Lucide), 20 (Fluent) or 256 (Phosphor).
    pub side: f32,
    /// The drawing, in `color`, in the units of [`Glyph::side`].
    pub body: String,
}

impl Glyph {
    /// The drawing scaled to the 24-unit box the gloof glyphs use, so that it composes with them (the
    /// network glyph's no-internet dot, the cut around it) and shares their `viewBox`. The 24-unit
    /// document of a normalised glyph is the same picture as the native document of the pack: only
    /// the unit changes.
    pub fn in_24_box(&self) -> String {
        if self.side == 24. {
            self.body.clone()
        } else {
            format!(
                r#"<g transform="scale({})">{}</g>"#,
                24. / self.side,
                self.body
            )
        }
    }
}

/// The glyph of `role` in `pack`, in `color` (`#rrggbb`) at `opacity`. A role the pack does not draw
/// falls back on its [`IconRole::base`] in the same pack; `None` is the signal to draw gloof's own
/// glyph (always for [`IconPack::Gloof`]).
pub fn glyph(pack: IconPack, role: IconRole, color: &str, opacity: f32) -> Option<Glyph> {
    let files = parsed(pack)?;
    let found =
        std::iter::successors(Some(role), |role| role.base()).find_map(|role| files.get(&role))?;
    let mut body = found.template.clone();
    for ink in INKS {
        body = body.replace(ink, color);
    }
    if opacity < 1. {
        body = format!(r#"<g opacity="{opacity}">{body}</g>"#);
    }
    Some(Glyph {
        side: found.side,
        body,
    })
}

/// Whether `pack` draws `role` itself (or its plainer [`IconRole::base`]): `false` is a role that
/// gloof's own drawing stands in for. Always `false` for [`IconPack::Gloof`], which draws every role
/// as its own, so it is never a stand-in.
pub fn draws(pack: IconPack, role: IconRole) -> bool {
    glyph(pack, role, "#000000", 1.).is_some()
}

/// The drawings of gloof itself, in the 24-unit box: the pack that owns no file, and the stand-in for
/// a role another pack lacks. The Bar's renderer composes them (the no-internet dot, the cut around
/// it); Settings draws them as they are, in the pack modal.
pub mod gloof {
    use super::{GloofIcon, IconRole};

    /// The three Wi-Fi arcs of the `net` glyph, from the smallest, and its dot.
    pub const WIFI_ARCS: [&str; 3] = [
        "M10.2 16.2a2.7 2.7 0 0 1 3.6 0",
        "M7 13a7 7 0 0 1 10 0",
        "M4 9.5a11 11 0 0 1 16 0",
    ];
    pub const ETHERNET: &str =
        r#"<path d="M5 9h3V6h8v3h3v10H5z"/><path d="M9.5 19v-3M12 19v-3M14.5 19v-3"/>"#;
    pub const PLANE: &str = "M12 3c.8 0 1.4.7 1.4 1.6V9.5l6.6 4v1.8l-6.6-2v4.4l2 1.5v1.5L12 19.6l-3.4 1.1v-1.5l2-1.5v-4.4l-6.6 2v-1.8l6.6-4V4.6C10.6 3.7 11.2 3 12 3z";
    /// Offline stroke, and the band cut around it so it never merges with the arcs.
    pub const SLASH: &str = "M4.5 3.5l15 17";

    /// `body` as a stroke of `width`, round caps and joins.
    pub fn stroke(body: &str, width: f32, color: &str, opacity: f32) -> String {
        format!(
            r#"<g fill="none" stroke="{color}" stroke-opacity="{opacity}" stroke-width="{width}" stroke-linecap="round" stroke-linejoin="round">{body}</g>"#
        )
    }

    /// Wi-Fi with `lit` arcs of three; the unlit ones stay as a 22 % track, so the width never changes.
    pub fn wifi(lit: u8, color: &str, opacity: f32) -> String {
        let arcs: String = WIFI_ARCS
            .iter()
            .enumerate()
            .map(|(index, arc)| {
                let arc_opacity = if (index as u8) < lit {
                    opacity
                } else {
                    opacity * 0.22
                };
                format!(r#"<path d="{arc}" stroke-opacity="{arc_opacity:.3}"/>"#)
            })
            .collect();
        format!(
            r#"<g fill="none" stroke="{color}" stroke-width="1.8" stroke-linecap="round">{arcs}</g><circle cx="12" cy="19" r="1.4" fill="{color}" fill-opacity="{opacity}"/>"#
        )
    }

    /// 14 px bell of the notifications module.
    pub fn bell(color: &str, opacity: f32) -> String {
        format!(
            r#"<g fill="none" stroke="{color}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" opacity="{opacity}"><path d="M18 8a6 6 0 0 0-12 0c0 7-3 9-3 9h18s-3-2-3-9"/><path d="M13.73 21a2 2 0 0 1-3.46 0"/></g>"#
        )
    }

    /// The drawing of a network role and whether the slash goes over it (`Offline`, `WifiOff`).
    /// `None` for a role that is not the network's.
    pub fn net(role: IconRole, color: &str, opacity: f32) -> Option<(String, bool)> {
        Some(match role {
            IconRole::Wifi0 => (wifi(0, color, opacity), false),
            IconRole::Wifi1 => (wifi(1, color, opacity), false),
            IconRole::Wifi2 => (wifi(2, color, opacity), false),
            IconRole::Wifi3 => (wifi(3, color, opacity), false),
            IconRole::Ethernet => (stroke(ETHERNET, 1.8, color, opacity), false),
            IconRole::Offline => (stroke(ETHERNET, 1.8, color, opacity), true),
            IconRole::WifiOff => (wifi(3, color, opacity), true),
            IconRole::Airplane => (
                stroke(&format!(r#"<path d="{PLANE}"/>"#), 1.6, color, opacity),
                false,
            ),
            _ => return None,
        })
    }

    /// The whole drawing of `role`, in `color` at `opacity`, in the 24-unit box. A struck-through role
    /// is cut around its slash by a mask, not by a background-coloured stroke.
    pub fn body(role: IconRole, color: &str, opacity: f32) -> String {
        if let Some((body, slashed)) = net(role, color, opacity) {
            if !slashed {
                return body;
            }
            let cut = format!(
                r##"<path d="{SLASH}" stroke="#000" stroke-width="4.2" stroke-linecap="round"/>"##
            );
            let over = stroke(&format!(r#"<path d="{SLASH}"/>"#), 1.8, color, opacity);
            return format!(
                r##"<defs><mask id="cut" maskUnits="userSpaceOnUse" x="0" y="0" width="24" height="24"><rect width="24" height="24" fill="#fff"/>{cut}</mask></defs><g mask="url(#cut)">{body}</g>{over}"##
            );
        }
        match role {
            IconRole::Cpu => crate::artwork::resource_svg("cpu", color, opacity),
            IconRole::Ram => crate::artwork::resource_svg("ram", color, opacity),
            IconRole::Disk => crate::artwork::resource_svg("disk", color, opacity),
            IconRole::Vol | IconRole::VolLow => {
                Some(crate::artwork::volume_svg(false, color, opacity))
            }
            IconRole::VolMuted => Some(crate::artwork::volume_svg(true, color, opacity)),
            // The unread bell is the bell: the Bar's count badge says "unread".
            IconRole::Bell | IconRole::BellUnread => Some(bell(color, opacity)),
            IconRole::Power => Some(GloofIcon::GloofPower.mono(color, opacity)),
            IconRole::Lock => Some(GloofIcon::Lock.mono(color, opacity)),
            IconRole::Sleep => Some(GloofIcon::Sleep.mono(color, opacity)),
            IconRole::SignOut => Some(GloofIcon::SignOut.mono(color, opacity)),
            IconRole::Restart => Some(GloofIcon::Restart.mono(color, opacity)),
            IconRole::Shutdown => Some(GloofIcon::Shutdown.mono(color, opacity)),
            IconRole::Play => Some(transport(Transport::Play, color, opacity)),
            IconRole::Pause => Some(transport(Transport::Pause, color, opacity)),
            IconRole::Previous => Some(transport(Transport::Previous, color, opacity)),
            IconRole::Next => Some(transport(Transport::Next, color, opacity)),
            // The weather glyphs are drawn in a 16-unit box: scaled to the 24-unit one.
            role => role.weather_key().map(|key| {
                format!(
                    r#"<g transform="scale(1.5)">{}</g>"#,
                    crate::artwork::weather_svg(key, color, opacity)
                )
            }),
        }
        .unwrap_or_default()
    }

    use crate::artwork::Transport;

    fn transport(transport: Transport, color: &str, opacity: f32) -> String {
        crate::artwork::transport_svg(transport, color, opacity)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gloof_draws_every_role_and_no_pack_pretends_to_draw_it() {
        for role in IconRole::ALL {
            let body = gloof::body(role, "#abcdef", 1.);
            assert!(body.contains("#abcdef"), "{role:?}: {body}");
            assert!(!draws(IconPack::Gloof, role), "{role:?}");
        }
    }

    #[test]
    fn every_pack_draws_every_role_some_through_a_stand_in() {
        // Phosphor has no unread bell but its bell stands in; Fluent's Ethernet is its plug.
        assert!(source(IconPack::Phosphor, IconRole::BellUnread).is_none());
        assert!(draws(IconPack::Phosphor, IconRole::BellUnread));
        assert!(source(IconPack::Fluent, IconRole::Ethernet).is_some());
        for pack in [IconPack::Lucide, IconPack::Fluent, IconPack::Phosphor] {
            for role in IconRole::ALL {
                assert!(draws(pack, role), "{pack:?} {role:?}");
            }
        }
    }

    #[test]
    fn the_power_and_system_roles_come_from_the_catalogues_of_each_pack() {
        // (role, Lucide, Fluent, Phosphor), the table at the top of the file.
        let table = [
            (IconRole::Power, ["power", "power", "power"]),
            (IconRole::Lock, ["lock", "lock-closed", "lock"]),
            (IconRole::Sleep, ["moon", "weather-moon", "moon"]),
            (IconRole::SignOut, ["log-out", "sign-out", "sign-out"]),
            (
                IconRole::Restart,
                ["rotate-cw", "arrow-clockwise", "arrow-clockwise"],
            ),
            (IconRole::Shutdown, ["power", "power", "power"]),
        ];
        let keys = [
            "power",
            "system.lock",
            "system.sleep",
            "system.sign-out",
            "system.restart",
            "system.shutdown",
        ];
        for ((role, _), key) in table.iter().zip(keys) {
            assert_eq!(role.key(), key);
        }
        for (role, names) in table {
            for (pack, name) in [IconPack::Lucide, IconPack::Fluent, IconPack::Phosphor]
                .into_iter()
                .zip(names)
            {
                let catalogue = loof_icons::Pack::ALL
                    .into_iter()
                    .find(|candidate| candidate.id() == pack.key())
                    .expect("a catalogue");
                let upstream = loof_icons::svg(catalogue, name)
                    .unwrap_or_else(|| panic!("{pack:?} has no {name}"));
                assert_eq!(source(pack, role).as_deref(), Some(upstream.as_str()));
                assert!(draws(pack, role), "{pack:?} {role:?}");
            }
        }
        // The roles of a pack are never the gloof pack's: it draws them itself.
        assert!(source(IconPack::Gloof, IconRole::Power).is_none());
        assert_eq!(IconRole::of_action("sign_out"), Some(IconRole::SignOut));
        assert_eq!(IconRole::of_action("hibernate"), None);
    }

    #[test]
    fn gloof_draws_power_and_the_actions_with_its_own_artwork() {
        let drawn = gloof::body(IconRole::Power, "#abcdef", 1.);
        let (power, _) = crate::artwork::design_svg(
            crate::artwork::Design::GloofPower,
            &crate::artwork::ArtworkColors {
                primary: "#abcdef".to_owned(),
                ..Default::default()
            },
        );
        assert_eq!(drawn, power);
        for (role, action) in [
            (IconRole::Lock, "lock"),
            (IconRole::Sleep, "sleep"),
            (IconRole::SignOut, "sign_out"),
            (IconRole::Restart, "restart"),
            (IconRole::Shutdown, "shutdown"),
        ] {
            let body = crate::artwork::action_pictogram(action).unwrap();
            assert_eq!(
                gloof::body(role, "#abcdef", 1.),
                crate::artwork::pictogram_svg(body, "#abcdef", 1.),
                "{role:?}"
            );
        }
    }

    #[test]
    fn every_gloof_icon_is_a_free_icon_that_round_trips_and_draws() {
        for icon in GloofIcon::ALL {
            let text = format!("gloof:{}", icon.key());
            let key = IconKey::parse(&text).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(key.pack, IconPack::Gloof);
            assert_eq!(key.gloof_icon(), Some(icon));
            assert_eq!(key.text().as_deref(), Some(text.as_str()), "{text}");
            assert_eq!(IconKey::of_gloof(icon), key);
            assert_eq!(parse_icon_key(&text), Ok(Some(key)));
            let svg = key.svg().unwrap_or_else(|| panic!("{text} draws nothing"));
            assert!(svg.starts_with("<svg "), "{text}: {svg}");
            // Nested at 24 x 24 like a catalogue icon, every one of them leaves ink.
            let body = free_body(&svg, "#abcdef", 1.);
            assert!(body.contains("<svg width=\"24\" height=\"24\" "), "{text}");
            assert!(!icon.name().is_empty() && !icon.tags().is_empty(), "{text}");
        }
        let keys: std::collections::HashSet<_> = GloofIcon::ALL.map(GloofIcon::key).into();
        assert_eq!(keys.len(), GloofIcon::ALL.len());
        // Windows keeps its blue, the others follow the colour around them.
        assert!(
            GloofIcon::Windows
                .svg()
                .contains(crate::artwork::WINDOWS_BLUE)
        );
        assert!(GloofIcon::WindowsColored.svg().contains("currentColor"));
        assert!(GloofIcon::Lock.svg().contains("currentColor"));
    }

    #[test]
    fn an_unknown_gloof_or_catalogue_key_is_refused() {
        for bad in [
            "gloof:",
            "gloof:bogus",
            "gloof:Lock",
            "gloof:gloof:lock",
            "gloof",
            "lucide:no-such-icon-at-all",
            "bogus:lock",
        ] {
            assert_eq!(IconKey::parse(bad), None, "{bad}");
            assert!(parse_icon_key(bad).is_err(), "{bad}");
        }
        assert_eq!(parse_icon_key(""), Ok(None));
        assert_eq!(parse_icon_key("none"), Ok(None));
        // A gloof key is a free icon, never a pack: the packs keep their four values.
        assert_eq!(IconPack::parse("gloof"), Some(IconPack::Gloof));
        assert_eq!(IconPack::parse("gloof:lock"), None);
    }

    #[test]
    fn media_and_weather_name_their_roles_and_every_key_of_the_core_has_one() {
        use crate::artwork::Transport;
        for (transport, role) in [
            (Transport::Play, IconRole::Play),
            (Transport::Pause, IconRole::Pause),
            (Transport::Previous, IconRole::Previous),
            (Transport::Next, IconRole::Next),
        ] {
            assert_eq!(IconRole::transport(transport), role);
        }
        for role in IconRole::WEATHER {
            let key = role.weather_key().expect("a weather key");
            assert_eq!(IconRole::weather(key), role, "{key}");
        }
        // A key the module does not know is the cloud gloof draws for it.
        assert_eq!(IconRole::weather("hail"), IconRole::Cloud);
        assert_eq!(IconRole::Cpu.weather_key(), None);
        // gloof's own weather glyph, scaled from its 16-unit box.
        assert!(
            gloof::body(IconRole::Rain, "#fff", 1.).starts_with(r#"<g transform="scale(1.5)">"#)
        );
    }

    #[test]
    fn packs_round_trip_through_their_key() {
        for pack in IconPack::ALL {
            assert_eq!(IconPack::parse(pack.key()), Some(pack));
        }
        assert_eq!(IconPack::parse("bogus"), None);
        assert_eq!(IconPack::default(), IconPack::Gloof);
    }

    #[test]
    fn the_gloof_pack_draws_nothing_itself() {
        for role in IconRole::ALL {
            assert!(glyph(IconPack::Gloof, role, "#ffffff", 1.).is_none());
        }
    }

    #[test]
    fn a_pack_draws_the_roles_it_has_in_its_own_box() {
        for (pack, side) in [
            (IconPack::Lucide, 24.),
            (IconPack::Fluent, 20.),
            (IconPack::Phosphor, 256.),
        ] {
            for role in IconRole::ALL {
                let Some(glyph) = glyph(pack, role, "#123456", 1.) else {
                    continue;
                };
                assert_eq!(glyph.side, side, "{pack:?} {role:?}");
                assert!(glyph.body.contains("#123456"), "{pack:?} {role:?}");
                assert!(glyph.body.starts_with("<g"), "{pack:?} {role:?}");
            }
        }
    }

    #[test]
    fn the_ink_of_every_pack_is_replaced_by_the_resolved_colour() {
        for pack in [IconPack::Lucide, IconPack::Fluent, IconPack::Phosphor] {
            for role in IconRole::ALL {
                let Some(glyph) = glyph(pack, role, "#abcdef", 0.5) else {
                    continue;
                };
                for ink in INKS {
                    assert!(!glyph.body.contains(ink), "{pack:?} {role:?} keeps {ink}");
                }
                assert!(glyph.body.starts_with(r#"<g opacity="0.5">"#));
            }
        }
    }

    #[test]
    fn a_state_variant_falls_back_on_its_base_in_the_same_pack_only() {
        // Phosphor has no unread bell: the plain bell stands in, in Phosphor.
        assert!(source(IconPack::Phosphor, IconRole::BellUnread).is_none());
        let unread = glyph(IconPack::Phosphor, IconRole::BellUnread, "#fff", 1.).unwrap();
        let bell = glyph(IconPack::Phosphor, IconRole::Bell, "#fff", 1.).unwrap();
        assert_eq!(unread, bell);
        // A muted speaker is never replaced by a live one.
        assert_eq!(IconRole::VolMuted.base(), None);
        assert_eq!(IconRole::WifiOff.base(), None);
    }

    #[test]
    fn a_glyph_in_the_24_box_keeps_its_picture() {
        let lucide = glyph(IconPack::Lucide, IconRole::Cpu, "#fff", 1.).unwrap();
        assert_eq!(lucide.in_24_box(), lucide.body);
        let fluent = glyph(IconPack::Fluent, IconRole::Cpu, "#fff", 1.).unwrap();
        assert!(
            fluent
                .in_24_box()
                .starts_with(r#"<g transform="scale(1.2)">"#)
        );
        let phosphor = glyph(IconPack::Phosphor, IconRole::Cpu, "#fff", 1.).unwrap();
        assert!(
            phosphor
                .in_24_box()
                .starts_with(r#"<g transform="scale(0.09375)">"#)
        );
    }

    #[test]
    fn embedded_files_only_use_drawing_elements() {
        const TAGS: [&str; 9] = [
            "svg", "path", "line", "circle", "rect", "polyline", "polygon", "ellipse", "g",
        ];
        const FORBIDDEN: [&str; 8] = [
            "<script",
            "<image",
            "href",
            "<style",
            "foreignObject",
            "<!ENTITY",
            "javascript:",
            " on",
        ];
        for pack in IconPack::ALL {
            for role in IconRole::ALL {
                let Some(svg) = source(pack, role) else {
                    continue;
                };
                for forbidden in FORBIDDEN {
                    assert!(
                        !svg.contains(forbidden),
                        "{pack:?} {role:?} contains {forbidden}"
                    );
                }
                for tag in svg.split('<').skip(1) {
                    let name: String = tag
                        .trim_start_matches('/')
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric())
                        .collect();
                    assert!(TAGS.contains(&name.as_str()), "{pack:?} {role:?}: <{name}");
                }
            }
        }
    }
}
