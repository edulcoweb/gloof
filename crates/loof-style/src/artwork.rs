//! Vector drawings of the Start and system menu buttons (`START_DESIGNS`, `SYSTEM_MENU_DESIGNS`)
//! and pictograms of the resource modules, as SVG with resolved colors (usvg reads neither
//! `currentColor` nor `var()`).
//!
//! Single source shared by the GPUI host, which rasterizes them for the Bar and the Dock, and by
//! Settings, which shows the same drawings in its Artwork choice grid. Nothing here
//! rasterizes: a drawing is an SVG body and its `viewBox`.

/// Windows blue of `--start-windows-color`.
pub const WINDOWS_BLUE: &str = "#0078d4";

/// `viewBox` of the 24 × 24 square glyphs.
pub const SQUARE_VIEW_BOX: &str = "0 0 24 24";

/// `viewBox` of the gloofy tile (`gloof-icon-tile.svg`).
pub const TILE_VIEW_BOX: &str = "0 0 64 64";

/// Design of a Start or system menu button.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Design {
    Windows,
    GloofWindows,
    Gloofy,
    System,
    Power,
    GloofPower,
}

impl Design {
    /// All the designs, in registry order (`modules.system-menu.design`).
    pub const ALL: [Self; 6] = [
        Self::Windows,
        Self::GloofWindows,
        Self::Gloofy,
        Self::System,
        Self::Power,
        Self::GloofPower,
    ];

    /// Design of a Start button; absent or unknown, the default produces `gloof_windows`.
    /// The designs specific to the system menu fall back to `windows`, like `startDesign`.
    pub fn start(value: Option<&str>) -> Self {
        match value.and_then(Self::parse) {
            Some(Self::System | Self::Power | Self::GloofPower) => Self::Windows,
            Some(design) => design,
            None => Self::GloofWindows,
        }
    }

    /// System menu design; absent or unknown, the default produces `gloof_power`.
    pub fn menu(value: Option<&str>) -> Self {
        value.and_then(Self::parse).unwrap_or(Self::GloofPower)
    }

    /// The design of a configuration value, without fallback: `None` for an unknown value.
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|design| design.key() == value)
    }

    /// The configuration value (`windows`, `gloof_power`…).
    pub fn key(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::GloofWindows => "gloof_windows",
            Self::Gloofy => "gloofy",
            Self::System => "system",
            Self::Power => "power",
            Self::GloofPower => "gloof_power",
        }
    }
}

/// Brand colors of a design, as `#rrggbb`: `--primary` (solid eye, glyphs of the gloof designs),
/// `--text-strong` (ring of the right eye), `--raised` and `--border-subtle` (gloofy tile).
#[derive(Clone, Debug, PartialEq)]
pub struct ArtworkColors {
    pub primary: String,
    /// Opacity of `primary` for the tinted Windows mark (the Theme's color may be
    /// translucent).
    pub primary_opacity: f32,
    pub strong: String,
    pub raised: String,
    pub border: String,
}

impl Default for ArtworkColors {
    /// The starting Gloof colors.
    fn default() -> Self {
        Self {
            primary: "#b853ca".to_owned(),
            primary_opacity: 1.,
            strong: "#eceef2".to_owned(),
            raised: "#14161c".to_owned(),
            border: "#23252e".to_owned(),
        }
    }
}

/// Body of the gloofy tile, within [`TILE_VIEW_BOX`].
pub fn gloofy_tile_body(colors: &ArtworkColors) -> String {
    let ArtworkColors {
        primary,
        strong,
        raised,
        border,
        ..
    } = colors;
    format!(
        r#"<rect x="0.5" y="0.5" width="63" height="63" rx="12.8" fill="{raised}" stroke="{border}"/><ellipse cx="22.4" cy="32" rx="6.4" ry="7.84" fill="{primary}"/><ellipse cx="41.6" cy="32" rx="5.92" ry="7.2" fill="none" stroke="{strong}" stroke-width="2.88"/>"#
    )
}

/// Body and `viewBox` of a design's glyph.
pub fn design_svg(design: Design, colors: &ArtworkColors) -> (String, &'static str) {
    let windows = |color: &str, opacity: f32| {
        format!(
            r#"<g fill="{color}" opacity="{opacity}"><rect x="2" y="2" width="9" height="9"/><rect x="13" y="2" width="9" height="9"/><rect x="2" y="13" width="9" height="9"/><rect x="13" y="13" width="9" height="9"/></g>"#
        )
    };
    let c = &colors.primary;
    let body = match design {
        Design::Windows => windows(WINDOWS_BLUE, 1.),
        Design::GloofWindows => windows(c, colors.primary_opacity.clamp(0., 1.)),
        Design::Gloofy => return (gloofy_tile_body(colors), TILE_VIEW_BOX),
        Design::System => format!(
            r#"<g fill="none" stroke="{c}" stroke-width="1.8" stroke-linecap="round"><path d="M4 6h16M4 12h16M4 18h16"/></g><g fill="{c}"><circle cx="9" cy="6" r="2"/><circle cx="15" cy="12" r="2"/><circle cx="7" cy="18" r="2"/></g>"#
        ),
        Design::GloofPower => format!(
            r#"<g fill="none" stroke="{c}" stroke-width="2" stroke-linecap="round"><path d="M12 2.7v6.4M7.1 5.7a8.1 8.1 0 1 0 9.8 0"/><ellipse cx="14.9" cy="13.2" rx="1.15" ry="1.5" stroke-width=".85"/></g><ellipse cx="9.1" cy="13.2" rx="1.2" ry="1.55" fill="{c}"/>"#
        ),
        Design::Power => format!(
            r#"<path d="M12 2.5v9M6.6 6.4a8.5 8.5 0 1 0 10.8 0" fill="none" stroke="{c}" stroke-width="2.2" stroke-linecap="round"/>"#
        ),
    };
    (body, SQUARE_VIEW_BOX)
}

/// The pictograms of the System menu's session actions, one SVG body on the 24 grid each, drawn as a
/// rounded stroke of [`PICTOGRAM_STROKE`] (see [`pictogram_svg`]). The id is the one the configuration
/// and the core use (`sign_out`). Shared by the host, which draws them in the menu and in the Launcher,
/// and by Settings, which shows them as the `gloof:` icons.
pub fn action_pictogram(id: &str) -> Option<&'static str> {
    Some(match id {
        "lock" => {
            r#"<path d="M7.5 10V7a4.5 4.5 0 0 1 9 0v3"/><rect x="5" y="10" width="14" height="11" rx="3"/><circle cx="12" cy="15.5" r="1.25"/>"#
        }
        "sleep" => r#"<path d="M17.5 15.8A7 7 0 0 1 8.2 6.5 7 7 0 1 0 17.5 15.8Z"/>"#,
        "sign_out" => {
            r#"<path d="M10 5H6.5A2.5 2.5 0 0 0 4 7.5v9A2.5 2.5 0 0 0 6.5 19H10"/><path d="M13 8l4 4-4 4m4-4H9"/>"#
        }
        "restart" => r#"<path d="M19 8V3.8l-1.7 1.7A8 8 0 1 0 20 12"/><path d="M19 3.8h-4.2"/>"#,
        "shutdown" => r#"<path d="M12 2.8v8.4"/><path d="M6.6 5.7a8 8 0 1 0 10.8 0"/>"#,
        _ => return None,
    })
}

/// Stroke width of a session action's pictogram (`.system-menu-action-icon`).
pub const PICTOGRAM_STROKE: f32 = 1.7;

/// A pictogram body (see [`action_pictogram`]) as a 24-unit drawing: a rounded stroke of `color` at
/// `opacity`.
pub fn pictogram_svg(body: &str, color: &str, opacity: f32) -> String {
    format!(
        r#"<g fill="none" stroke="{color}" stroke-width="{PICTOGRAM_STROKE}" stroke-linecap="round" stroke-linejoin="round" opacity="{opacity}">{body}</g>"#
    )
}

/// A drawing of gloof's own that a Theme can choose as a free icon, `gloof:<key>`: the marks
/// of the Start and System menu buttons and the pictograms of the System menu's actions. Not a pack
/// (it draws no role by itself, see `icons::gloof`): a pseudo-pack of free icons.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GloofIcon {
    /// The Windows mark, in the Windows blue.
    Windows,
    /// The Windows mark in the colour of the Theme.
    WindowsColored,
    /// The mascot's tile, with its solid eye in the colour of the Theme.
    Gloofy,
    /// The power symbol with the mascot's eyes, in the colour of the Theme.
    GloofPower,
    Lock,
    Sleep,
    SignOut,
    Restart,
    Shutdown,
}

impl GloofIcon {
    /// Every icon, in catalogue order: the position of an icon here is its [`crate::IconKey`] index.
    pub const ALL: [Self; 9] = [
        Self::Windows,
        Self::WindowsColored,
        Self::Gloofy,
        Self::GloofPower,
        Self::Lock,
        Self::Sleep,
        Self::SignOut,
        Self::Restart,
        Self::Shutdown,
    ];

    /// The name after `gloof:` in a key.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::WindowsColored => "windows-colored",
            Self::Gloofy => "gloofy",
            Self::GloofPower => "gloof-power",
            Self::Lock => "lock",
            Self::Sleep => "sleep",
            Self::SignOut => "sign-out",
            Self::Restart => "restart",
            Self::Shutdown => "shutdown",
        }
    }

    /// The name Settings shows.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Windows => "Windows",
            Self::WindowsColored => "Windows colored",
            Self::Gloofy => "Gloofy",
            Self::GloofPower => "Gloof power",
            Self::Lock => "lock",
            Self::Sleep => "sleep",
            Self::SignOut => "sign-out",
            Self::Restart => "restart",
            Self::Shutdown => "shutdown",
        }
    }

    /// Space-separated words Settings searches besides the name.
    pub const fn tags(self) -> &'static str {
        match self {
            Self::Windows => "start logo microsoft mark blue",
            Self::WindowsColored => "start logo microsoft mark theme color",
            Self::Gloofy => "mascot gloof eyes tile start",
            Self::GloofPower => "power shutdown gloofy eyes system",
            Self::Lock => "lock padlock session secure",
            Self::Sleep => "sleep moon night suspend",
            Self::SignOut => "sign out log out exit session leave",
            Self::Restart => "restart reboot refresh rotate",
            Self::Shutdown => "shut down power off",
        }
    }

    /// The icon of the name after `gloof:`.
    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|icon| icon.key() == key)
    }

    /// The icon of a session action, by its configuration id (`sign_out`).
    pub fn of_action(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|icon| icon.action() == Some(id))
    }

    /// The configuration id of the session action a pictogram stands for.
    const fn action(self) -> Option<&'static str> {
        match self {
            Self::Lock => Some("lock"),
            Self::Sleep => Some("sleep"),
            Self::SignOut => Some("sign_out"),
            Self::Restart => Some("restart"),
            Self::Shutdown => Some("shutdown"),
            _ => None,
        }
    }

    /// A drawing in the colours of the Theme (see [`GloofIcon::design`]), as against a pictogram in
    /// the ink around it.
    pub const fn is_drawing(self) -> bool {
        self.action().is_none()
    }

    /// The design a drawing is made of, `None` for a pictogram.
    pub const fn design(self) -> Option<Design> {
        match self {
            Self::Windows => Some(Design::Windows),
            Self::WindowsColored => Some(Design::GloofWindows),
            Self::Gloofy => Some(Design::Gloofy),
            Self::GloofPower => Some(Design::GloofPower),
            _ => None,
        }
    }

    /// Body and `viewBox` of the icon. A drawing takes its colours from `colors` (the Windows mark
    /// keeps its blue); a pictogram is a stroke of `ink` at `opacity`.
    pub fn drawing(
        self,
        colors: &ArtworkColors,
        ink: &str,
        opacity: f32,
    ) -> (String, &'static str) {
        match (self.design(), self.action().and_then(action_pictogram)) {
            (Some(design), _) => design_svg(design, colors),
            (None, Some(body)) => (pictogram_svg(body, ink, opacity), SQUARE_VIEW_BOX),
            (None, None) => (String::new(), SQUARE_VIEW_BOX),
        }
    }

    /// The icon in one colour on the 24 grid, for the role of the gloof pack (`power`, `system.*`):
    /// `color` at `opacity`. The 24 grid only: not for the tile of Gloofy.
    pub fn mono(self, color: &str, opacity: f32) -> String {
        let colors = ArtworkColors {
            primary: color.to_owned(),
            ..ArtworkColors::default()
        };
        let (body, _) = self.drawing(&colors, color, opacity);
        if opacity < 1. && self.is_drawing() {
            format!(r#"<g opacity="{opacity}">{body}</g>"#)
        } else {
            body
        }
    }

    /// A standalone SVG document of the icon, drawn in `currentColor` where it takes the colour
    /// around it (the Windows mark keeps its blue, the Gloofy tile its own ground), so that it can
    /// stand where a catalogue icon does.
    pub fn svg(self) -> String {
        let colors = ArtworkColors {
            primary: "currentColor".to_owned(),
            ..ArtworkColors::default()
        };
        let (body, view_box) = self.drawing(&colors, "currentColor", 1.);
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{view_box}">{body}</svg>"#)
    }
}

/// 24 × 24 stroke of a resource module's icon (`RESOURCE_GLYPHS`), to be drawn with a rounded
/// stroke; a `class="fill"` element is filled. `None` for a subject without an icon.
pub fn resource_body(topic: &str) -> Option<&'static str> {
    Some(match topic {
        "cpu" => {
            r#"<rect x="6" y="6" width="12" height="12" rx="2"/><rect x="9" y="9" width="6" height="6" rx="1"/><path d="M9 2.5V6m6-3.5V6M9 18v3.5m6-3.5v3.5M2.5 9H6m-3.5 6H6M18 9h3.5M18 15h3.5"/>"#
        }
        "ram" => {
            r#"<rect x="3" y="7" width="18" height="10" rx="2"/><path d="M7 10v4m3-4v4m3-4v4m3-4v4M6 17v2m4-2v2m4-2v2m4-2v2"/>"#
        }
        "disk" => {
            r#"<ellipse cx="12" cy="6" rx="8" ry="3"/><path d="M4 6v12c0 1.7 3.6 3 8 3s8-1.3 8-3V6M4 12c0 1.7 3.6 3 8 3s8-1.3 8-3"/><circle class="fill" cx="16.5" cy="18" r="1"/>"#
        }
        "net" => {
            r#"<path d="M4 9.5a11 11 0 0 1 16 0M7 13a7 7 0 0 1 10 0M10.2 16.2a2.7 2.7 0 0 1 3.6 0"/><circle class="fill" cx="12" cy="19" r="1.4"/>"#
        }
        // The graphics card: its board, its fan and the pins of its bracket.
        "gpu" => {
            r#"<rect x="2.5" y="6" width="19" height="11.5" rx="2.2"/><circle cx="15.5" cy="11.8" r="3"/><path d="M6.5 10h3M6.5 13.5h3M5.5 17.5v3"/>"#
        }
        _ => return None,
    })
}

/// 24 × 24 body of a resource module's icon, with a rounded 1.8 stroke of color `color`.
pub fn resource_svg(topic: &str, color: &str, opacity: f32) -> Option<String> {
    let glyph = resource_body(topic)?.replace(
        r#"class="fill""#,
        &format!(r#"fill="{color}" stroke="none""#),
    );
    Some(format!(
        r#"<g fill="none" stroke="{color}" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" opacity="{opacity}">{glyph}</g>"#
    ))
}

/// 24 × 24 body of the volume module's speaker: waves, or a cross when it is muted.
pub fn volume_svg(muted: bool, color: &str, opacity: f32) -> String {
    let trailing = if muted {
        "m16 9 5 5m0-5-5 5"
    } else {
        "M16 8.5a5 5 0 0 1 0 7M18.5 6a8.5 8.5 0 0 1 0 12"
    };
    format!(
        r#"<g opacity="{opacity}"><path d="M4 9v6h4l5 4V5L8 9H4Z" fill="{color}"/><path d="{trailing}" fill="none" stroke="{color}" stroke-width="1.8" stroke-linecap="round"/></g>"#
    )
}

/// 24 × 24 body of the microphone module's glyph: a capsule on its stand, struck through when the
/// input is muted. The stroke is the one of the resource icons.
pub fn mic_svg(muted: bool, color: &str, opacity: f32) -> String {
    let strike = if muted { "M3.9 3.9l16.2 16.2" } else { "" };
    format!(
        r#"<g fill="none" stroke="{color}" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" opacity="{opacity}"><rect x="9" y="2.7" width="6" height="11.4" rx="3"/><path d="M5.7 11.4a6.3 6.3 0 0 0 12.6 0M12 17.7V21M9 21h6{strike}"/></g>"#
    )
}

/// A lock of the Keyboard language Module.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lock {
    Caps,
    Num,
}

/// 24 × 24 body of the glyph of a lock the Keyboard language Module shows while it is on: an arrow
/// over a bar for Caps Lock, a keycap with a one for Num Lock. The stroke is the one of the resource
/// icons.
pub fn lock_svg(lock: Lock, color: &str, opacity: f32) -> String {
    let body = match lock {
        Lock::Caps => {
            r#"<path d="M12 3.9L4.5 12h4.35v4.8h6.3V12h4.35z"/><path d="M8.85 20.4h6.3"/>"#
        }
        Lock::Num => {
            r#"<rect x="4" y="4" width="16" height="16" rx="3.6"/><path d="M10.2 9.9l2.1-1.5v7.2"/>"#
        }
    };
    format!(
        r#"<g fill="none" stroke="{color}" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" opacity="{opacity}">{body}</g>"#
    )
}

/// A transport control of the Media Module.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    Play,
    Pause,
    Previous,
    Next,
}

/// 24 × 24 body of a transport glyph of the Media Module: solid shapes in `color`.
pub fn transport_svg(transport: Transport, color: &str, opacity: f32) -> String {
    let shapes = match transport {
        Transport::Play => {
            r#"<path d="M8 5.2v13.6a.6.6 0 0 0 .9.5l11-6.8a.6.6 0 0 0 0-1l-11-6.8a.6.6 0 0 0-.9.5Z"/>"#
        }
        Transport::Pause => {
            r#"<rect x="6.5" y="5" width="4" height="14" rx="1.2"/><rect x="13.5" y="5" width="4" height="14" rx="1.2"/>"#
        }
        Transport::Previous => {
            r#"<rect x="5" y="5" width="2.6" height="14" rx="1.1"/><path d="M19 6v12a.6.6 0 0 1-.9.5L9 12.5a.6.6 0 0 1 0-1l9.1-6A.6.6 0 0 1 19 6Z"/>"#
        }
        Transport::Next => {
            r#"<rect x="16.4" y="5" width="2.6" height="14" rx="1.1"/><path d="M5 6v12a.6.6 0 0 0 .9.5L15 12.5a.6.6 0 0 0 0-1L5.9 5.5A.6.6 0 0 0 5 6Z"/>"#
        }
    };
    format!(r#"<g fill="{color}" opacity="{opacity}">{shapes}</g>"#)
}

/// 24 × 24 body of the musical note that stands for an application without an icon.
pub fn note_svg(color: &str, opacity: f32) -> String {
    format!(
        r#"<g fill="none" stroke="{color}" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" opacity="{opacity}"><path d="M9 18V6l10-2v12"/><circle cx="6.5" cy="18" r="2.5"/><circle cx="16.5" cy="16" r="2.5"/></g>"#
    )
}

/// 24 × 24 body of the Windows Update module's glyph: a circular arrow for the restart Windows
/// waits for, or an arrow into a tray (`download`) for the updates ready to install. The stroke is
/// the one of the resource icons.
pub fn windows_update_svg(download: bool, color: &str, opacity: f32) -> String {
    let shapes = if download {
        r#"<path d="M12 3.75v11.4M7.35 10.8 12 15.45l4.65-4.65M4.5 19.5h15"/>"#
    } else {
        r#"<path d="M19.5 12a7.5 7.5 0 1 1-2.25-5.4"/><path d="M18 2.85v4.2h-4.2"/>"#
    };
    format!(
        r#"<g fill="none" stroke="{color}" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" opacity="{opacity}">{shapes}</g>"#
    )
}

/// 24 × 24 body of the camera glyph of the Privacy module: a camera body and its lens cone. The
/// stroke is the one of the resource icons.
pub fn camera_svg(color: &str, opacity: f32) -> String {
    format!(
        r#"<g fill="none" stroke="{color}" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" opacity="{opacity}"><rect x="2.7" y="6.6" width="12.9" height="10.8" rx="2.4"/><path d="M15.6 10.65l5.7-3.15v9l-5.7-3.15z"/></g>"#
    )
}

/// 16 × 16 body of the Bluetooth rune of the Bluetooth module: plain, struck through when
/// the radio is off, or between two dots when a device is connected. A rounded 1.3 stroke.
pub fn bluetooth_svg(off: bool, connected: bool, color: &str, opacity: f32) -> String {
    let strike = if off { "M2.6 2.6l10.8 10.8" } else { "" };
    let dots = if connected && !off {
        format!(
            r#"<circle cx="2.4" cy="8" r="1" fill="{color}"/><circle cx="13.6" cy="8" r="1" fill="{color}"/>"#
        )
    } else {
        String::new()
    };
    format!(
        r#"<g opacity="{opacity}"><path d="M4.6 5.2l6.2 5.4L8 13.2V2.8l2.8 2.6-6.2 5.4{strike}" fill="none" stroke="{color}" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/>{dots}</g>"#
    )
}

/// 16 × 16 body of the icon of a paired device (`headphones`, `mouse`, `keyboard`, `phone`,
/// `computer`; the Bluetooth rune for any other kind), a rounded 1.3 stroke.
pub fn bluetooth_device_svg(kind: &str, color: &str, opacity: f32) -> String {
    let shape = match kind {
        "headphones" => {
            r#"<path d="M2.6 10V8.4a5.4 5.4 0 0 1 10.8 0V10"/><rect x="2" y="9.4" width="3" height="4.2" rx="1"/><rect x="11" y="9.4" width="3" height="4.2" rx="1"/>"#
        }
        "mouse" => r#"<rect x="4" y="1.8" width="8" height="12.4" rx="4"/><path d="M8 1.8v4"/>"#,
        "phone" => {
            r#"<rect x="4.4" y="1.5" width="7.2" height="13" rx="1.8"/><path d="M7 12.4h2"/>"#
        }
        "keyboard" => {
            r#"<rect x="1.5" y="4" width="13" height="8" rx="1.5"/><path d="M4 6.8h.01M6.5 6.8h.01M9 6.8h.01M11.5 6.8h.01M5 9.4h6"/>"#
        }
        "computer" => {
            r#"<rect x="2" y="3" width="12" height="8.2" rx="1.5"/><path d="M5.5 13.4h5"/>"#
        }
        _ => r#"<path d="M4.6 5.2l6.2 5.4L8 13.2V2.8l2.8 2.6-6.2 5.4"/>"#,
    };
    format!(
        r#"<g fill="none" stroke="{color}" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" opacity="{opacity}">{shape}</g>"#
    )
}

/// 18 × 10 body of the battery of a Bluetooth device: its outline, its tip and its charge, `percent`
/// of the inside.
pub fn battery_svg(percent: u8, color: &str, opacity: f32) -> String {
    let fill = 10.7 * f32::from(percent.min(100)) / 100.;
    let charge = if percent == 0 {
        String::new()
    } else {
        format!(r#"<rect x="2.4" y="2.4" width="{fill:.1}" height="5.2" rx="1" fill="{color}"/>"#)
    };
    format!(
        r#"<g opacity="{opacity}"><rect x=".75" y=".75" width="14" height="8.5" rx="2" fill="none" stroke="{color}" stroke-width="1.2"/><path d="M16.6 3.6v2.8" stroke="{color}" stroke-width="1.4" stroke-linecap="round"/>{charge}</g>"#
    )
}

/// 16 × 16 body of the sun of the Brightness module: a disc and eight rays, or, `dim`, the
/// rays shrunk to eight dots (a screen under half of its brightness). A rounded 1.3 stroke.
pub fn sun_svg(dim: bool, color: &str, opacity: f32) -> String {
    let rays = if dim {
        r#"<path d="M8 2.6h.01M8 13.4h.01M2.6 8h.01M13.4 8h.01M4.2 4.2h.01M11.8 11.8h.01M4.2 11.8h.01M11.8 4.2h.01" stroke-width="1.6"/>"#
    } else {
        r#"<path d="M8 1.6v1.5M8 12.9v1.5M1.6 8h1.5M12.9 8h1.5M3.5 3.5l1 1M11.5 11.5l1 1M3.5 12.5l1-1M11.5 4.5l1-1"/>"#
    };
    format!(
        r#"<g fill="none" stroke="{color}" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" opacity="{opacity}"><circle cx="8" cy="8" r="2.8"/>{rays}</g>"#
    )
}

/// 16 × 16 body of a glyph of the Weather module, by its key: `sun`, `moon`, `partly`,
/// `partly_night`, `cloud`, `rain`, `snow`, `fog` or `storm`; a cloud for any other key. A rounded
/// 1.3 stroke, the family of the Brightness sun.
pub fn weather_svg(icon: &str, color: &str, opacity: f32) -> String {
    const CLOUD: &str =
        r#"<path d="M4.6 12.5h7a2.9 2.9 0 0 0 .3-5.8 4 4 0 0 0-7.6.9 2.5 2.5 0 0 0 .3 4.9z"/>"#;
    const RAIN_CLOUD: &str =
        r#"<path d="M4.6 10.2h7a2.9 2.9 0 0 0 .3-5.8 4 4 0 0 0-7.6.9 2.5 2.5 0 0 0 .3 4.9z"/>"#;
    const PARTLY_CLOUD: &str =
        r#"<path d="M6.6 13.6h5.6a2.5 2.5 0 0 0 .2-5 3.4 3.4 0 0 0-6.4.8 2.1 2.1 0 0 0 .6 4.2z"/>"#;
    let shapes = match icon {
        "sun" => return sun_svg(false, color, opacity),
        "moon" => {
            r#"<path d="M12.8 9.8A5.2 5.2 0 1 1 6.2 3.2a4.3 4.3 0 0 0 6.6 6.6z"/>"#.to_owned()
        }
        "partly" => format!(
            r#"<circle cx="5.4" cy="5.6" r="2.1"/><path d="M5.4 1.4v.9M1.2 5.6h.9M2.4 2.6l.6.6M8.4 2.6l-.6.6"/>{PARTLY_CLOUD}"#
        ),
        "partly_night" => format!(
            r#"<path d="M7.8 6.4A2.8 2.8 0 1 1 4.2 2.2a2.3 2.3 0 0 0 3.6 4.2z"/>{PARTLY_CLOUD}"#
        ),
        "rain" => format!(
            r#"{RAIN_CLOUD}<path d="M5.6 12.4l-.7 1.6M8.6 12.4l-.7 1.6M11.6 12.4l-.7 1.6"/>"#
        ),
        "snow" => format!(
            r#"{RAIN_CLOUD}<path d="M5.4 12.6h.01M8 13.9h.01M10.6 12.6h.01" stroke-width="1.9"/>"#
        ),
        "fog" => r#"<path d="M3 4.8h10M1.8 8h12.4M3.6 11.2h8.8"/>"#.to_owned(),
        "storm" => format!(r#"{RAIN_CLOUD}<path d="M8.8 10.4 6.6 13.2h2.4l-1.2 2.2"/>"#),
        _ => CLOUD.to_owned(),
    };
    format!(
        r#"<g fill="none" stroke="{color}" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" opacity="{opacity}">{shapes}</g>"#
    )
}

/// 12 × 12 body of the wind arrow of the Weather Flyout: an arrow that points down, turned by
/// `degrees` around its centre. With the direction the wind comes from, it points where the wind
/// goes, as on Yr: a wind from the south-west points north-east.
pub fn wind_svg(degrees: f32, color: &str, opacity: f32) -> String {
    format!(
        r#"<g transform="rotate({degrees:.1} 6 6)" opacity="{opacity}"><path d="M6 1.5v9M3 7.5l3 3 3-3" fill="none" stroke="{color}" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/></g>"#
    )
}

/// 16 × 16 body of a glyph of the Date & time timer, by its key: `play`, `pause`, `stop`,
/// `next` (skip), `plus`, `minus`, `timer` (a stopwatch), `alarm` (a bell), `chev` (pointing
/// right), `lap` (a flag); a dot for any other key. A rounded 1.3 stroke, the family of the
/// Brightness sun.
pub fn timer_svg(key: &str, color: &str, opacity: f32) -> String {
    let shapes = match key {
        "play" => format!(r#"<path d="M5 3.2v9.6l7.6-4.8z" fill="{color}"/>"#),
        "pause" => r#"<path d="M5.4 3.4v9.2M10.6 3.4v9.2" stroke-width="2"/>"#.to_owned(),
        "stop" => {
            format!(r#"<rect x="3.8" y="3.8" width="8.4" height="8.4" rx="1.6" fill="{color}"/>"#)
        }
        "next" => {
            format!(r#"<path d="M3.6 3.4v9.2l6-4.6z" fill="{color}"/><path d="M12.2 3.4v9.2"/>"#)
        }
        "plus" => r#"<path d="M8 3.4v9.2M3.4 8h9.2"/>"#.to_owned(),
        "minus" => r#"<path d="M3.4 8h9.2"/>"#.to_owned(),
        "timer" => r#"<circle cx="8" cy="9" r="5"/><path d="M8 9V6.4M6.4 1.8h3.2M12.2 4.6l1-1"/>"#
            .to_owned(),
        "alarm" => {
            r#"<path d="M3.4 12.2h9.2M4.4 12.2V7.4a3.6 3.6 0 0 1 7.2 0v4.8M6.8 14h2.4M8 2.4v1.4"/>"#
                .to_owned()
        }
        "chev" => r#"<path d="M6 3.6 10.4 8 6 12.4"/>"#.to_owned(),
        "lap" => r#"<path d="M4.4 14V2.6M4.4 3h7.4l-1.8 2.6 1.8 2.6H4.4"/>"#.to_owned(),
        _ => r#"<path d="M8 8h.01" stroke-width="2.4"/>"#.to_owned(),
    };
    format!(
        r#"<g fill="none" stroke="{color}" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" opacity="{opacity}">{shapes}</g>"#
    )
}

/// 24 × 24 body of a progress ring of the timer: a track and, over it, `fraction` (0–1) of the
/// circle from the top, clockwise, as a round-capped arc of `stroke` (a share of the side: 0.14 is
/// 2 px of a 14 px ring). The two colours carry their own alpha.
pub fn ring_svg(
    fraction: f32,
    stroke: f32,
    (track, track_opacity): (&str, f32),
    (progress, progress_opacity): (&str, f32),
) -> String {
    let width = (stroke.clamp(0.04, 0.4) * 24.).max(0.5);
    let radius = 12. - width / 2.;
    let circumference = 2. * std::f32::consts::PI * radius;
    let arc = if fraction <= 0.0005 {
        String::new()
    } else if fraction >= 0.9995 {
        format!(
            r#"<circle cx="12" cy="12" r="{radius:.3}" fill="none" stroke="{progress}" stroke-opacity="{progress_opacity:.3}" stroke-width="{width:.3}"/>"#
        )
    } else {
        let dash = circumference * fraction.clamp(0., 1.);
        format!(
            r#"<circle cx="12" cy="12" r="{radius:.3}" fill="none" stroke="{progress}" stroke-opacity="{progress_opacity:.3}" stroke-width="{width:.3}" stroke-linecap="round" stroke-dasharray="{dash:.3} {circumference:.3}" transform="rotate(-90 12 12)"/>"#
        )
    };
    format!(
        r#"<circle cx="12" cy="12" r="{radius:.3}" fill="none" stroke="{track}" stroke-opacity="{track_opacity:.3}" stroke-width="{width:.3}"/>{arc}"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_transport_glyph_is_a_solid_shape_in_its_colour() {
        for transport in [
            Transport::Play,
            Transport::Pause,
            Transport::Previous,
            Transport::Next,
        ] {
            let body = transport_svg(transport, "#ffffff", 1.);
            assert!(body.contains(r##"fill="#ffffff""##), "{transport:?}");
        }
        assert!(note_svg("#ffffff", 1.).contains("circle"));
    }

    #[test]
    fn designs_fall_back_like_the_former_settings_bar() {
        assert_eq!(Design::start(Some("power")), Design::Windows);
        assert_eq!(Design::start(Some("gloofy")), Design::Gloofy);
        assert_eq!(Design::menu(Some("gloof_power")), Design::GloofPower);
        assert_eq!(Design::menu(Some("bogus")), Design::GloofPower);
        assert_eq!(Design::menu(None), Design::GloofPower);
        assert_eq!(Design::start(None), Design::GloofWindows);
        assert_eq!(Design::start(Some("bogus")), Design::GloofWindows);
    }

    #[test]
    fn every_design_round_trips_through_its_key() {
        for design in Design::ALL {
            assert_eq!(Design::parse(design.key()), Some(design));
            assert_eq!(Design::menu(Some(design.key())), design);
        }
        assert_eq!(Design::parse("bogus"), None);
    }

    #[test]
    fn themed_designs_take_the_primary_colour_and_windows_keeps_its_blue() {
        let colors = ArtworkColors {
            primary: "#123456".to_owned(),
            ..ArtworkColors::default()
        };
        for design in [
            Design::GloofWindows,
            Design::Gloofy,
            Design::System,
            Design::Power,
            Design::GloofPower,
        ] {
            let (body, _) = design_svg(design, &colors);
            assert!(body.contains("#123456"), "{design:?}: {body}");
        }
        let (windows, view_box) = design_svg(Design::Windows, &colors);
        assert!(windows.contains(WINDOWS_BLUE) && !windows.contains("#123456"));
        assert_eq!(view_box, SQUARE_VIEW_BOX);
        assert_eq!(design_svg(Design::Gloofy, &colors).1, TILE_VIEW_BOX);
    }

    #[test]
    fn the_microphone_is_struck_through_only_when_muted() {
        let live = mic_svg(false, "#ffffff", 1.);
        let muted = mic_svg(true, "#ffffff", 1.);
        assert!(live.contains(r##"stroke="#ffffff""##) && !live.contains("M3.9 3.9"));
        assert!(muted.contains("M3.9 3.9l16.2 16.2"));
    }

    #[test]
    fn the_windows_update_glyph_is_a_circular_arrow_or_a_download() {
        let restart = windows_update_svg(false, "#ffffff", 1.);
        let download = windows_update_svg(true, "#ffffff", 1.);
        assert!(restart.contains(r##"stroke="#ffffff""##) && restart.contains("M19.5 12a7.5"));
        assert!(download.contains("M12 3.75v11.4") && !download.contains("M19.5 12a7.5"));
    }

    #[test]
    fn the_camera_is_a_body_and_a_cone_in_the_colour() {
        let camera = camera_svg("#ffffff", 1.);
        assert!(camera.contains(r##"stroke="#ffffff""##) && camera.contains("<rect"));
        assert!(camera.contains("M15.6 10.65"));
    }

    #[test]
    fn each_lock_has_its_own_glyph_in_the_colour() {
        let caps = lock_svg(Lock::Caps, "#ffffff", 1.);
        let num = lock_svg(Lock::Num, "#ffffff", 1.);
        assert!(caps.contains(r##"stroke="#ffffff""##) && num.contains(r##"stroke="#ffffff""##));
        assert!(caps.contains("M12 3.9") && !caps.contains("<rect"));
        assert!(num.contains("<rect") && !num.contains("M12 3.9"));
    }

    #[test]
    fn resource_icons_fill_their_dots() {
        let disk = resource_svg("disk", "#ffffff", 1.).expect("disk icon");
        assert!(disk.contains(r##"fill="#ffffff" stroke="none""##));
        assert!(!disk.contains("class="));
        assert!(resource_svg("bogus", "#ffffff", 1.).is_none());
    }

    #[test]
    fn the_bluetooth_glyphs_follow_their_state() {
        let plain = bluetooth_svg(false, false, "#fff", 1.);
        assert!(!plain.contains("circle") && !plain.contains("M2.6 2.6"));
        assert!(bluetooth_svg(true, false, "#fff", 1.).contains("M2.6 2.6l10.8 10.8"));
        assert_eq!(
            bluetooth_svg(false, true, "#fff", 1.)
                .matches("<circle")
                .count(),
            2
        );
        // Off wins over connected: nothing is connected while the radio is off.
        assert!(!bluetooth_svg(true, true, "#fff", 1.).contains("circle"));
        for kind in [
            "headphones",
            "mouse",
            "keyboard",
            "phone",
            "computer",
            "other",
        ] {
            assert!(
                bluetooth_device_svg(kind, "#fff", 1.).contains("<path") || kind == "headphones"
            );
        }
        assert!(battery_svg(0, "#fff", 1.).matches("<rect").count() == 1);
        assert!(battery_svg(60, "#fff", 1.).contains(r#"width="6.4""#));
        assert!(battery_svg(250, "#fff", 1.).contains(r#"width="10.7""#));
    }

    #[test]
    fn the_sun_dims_into_dots() {
        let bright = sun_svg(false, "#fff", 1.);
        let dim = sun_svg(true, "#fff", 0.5);
        assert!(bright.contains("<circle") && dim.contains("<circle"));
        assert!(bright.contains("M8 1.6v1.5") && !dim.contains("M8 1.6v1.5"));
        assert!(dim.contains("M8 2.6h.01") && dim.contains(r#"opacity="0.5""#));
    }

    #[test]
    fn every_weather_key_has_a_glyph_and_the_wind_arrow_turns() {
        let mut seen = std::collections::HashSet::new();
        for icon in [
            "sun",
            "moon",
            "partly",
            "partly_night",
            "cloud",
            "rain",
            "snow",
            "fog",
            "storm",
        ] {
            let body = weather_svg(icon, "#fff", 1.);
            assert!(body.contains("<path") || body.contains("<circle"), "{icon}");
            assert!(seen.insert(body), "{icon} repeats another glyph");
        }
        // An unknown key is a cloud.
        assert_eq!(
            weather_svg("tornado", "#fff", 1.),
            weather_svg("cloud", "#fff", 1.)
        );
        assert!(wind_svg(225., "#fff", 1.).contains("rotate(225.0 6 6)"));
    }

    #[test]
    fn every_timer_key_has_a_glyph_and_the_ring_draws_the_share_that_is_left() {
        let mut seen = std::collections::HashSet::new();
        for key in [
            "play", "pause", "stop", "next", "plus", "minus", "timer", "alarm", "chev", "lap",
        ] {
            let body = timer_svg(key, "#fff", 1.);
            assert!(body.contains("<path") || body.contains("<circle") || body.contains("<rect"));
            assert!(seen.insert(body), "{key} repeats another glyph");
        }
        assert_ne!(
            timer_svg("nothing", "#fff", 1.),
            timer_svg("play", "#fff", 1.)
        );
        let track = ("#000", 0.2);
        let progress = ("#fff", 1.);
        // Nothing left: the track alone. All left: a whole circle. In between: a dashed arc.
        assert_eq!(
            ring_svg(0., 0.1, track, progress)
                .matches("<circle")
                .count(),
            1
        );
        let full = ring_svg(1., 0.1, track, progress);
        assert_eq!(full.matches("<circle").count(), 2);
        assert!(!full.contains("dasharray"));
        let half = ring_svg(0.5, 0.1, track, progress);
        assert!(half.contains("stroke-dasharray=\"") && half.contains("rotate(-90 12 12)"));
        // The arc is half the circumference of a circle of radius 12 - 1.2.
        let half_length = std::f32::consts::PI * (12. - 1.2);
        assert!(half.contains(&format!("{half_length:.3} ")), "{half}");
    }
}
