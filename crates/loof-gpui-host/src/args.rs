//! Core arguments (`spawn_ui`): same names as for the former web host.

use loof_ipc::SurfaceId;
use serde::Deserialize;

/// Connection point to the core for one session generation.
#[derive(Clone, Debug)]
pub struct Endpoint {
    pub ws_port: u16,
    pub ws_token: String,
    pub session: u64,
}

/// Anchor edge of a surface on its monitor. The core validates the value; anything
/// else reads as the bottom edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Edge {
    Top,
    #[default]
    Bottom,
    Left,
    Right,
}

impl Edge {
    pub fn parse(value: &str) -> Self {
        match value {
            "top" => Self::Top,
            "left" => Self::Left,
            "right" => Self::Right,
            _ => Self::Bottom,
        }
    }

    /// The surface runs top to bottom along a side of the screen.
    pub fn lateral(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }

    /// The edge is at the origin of its axis (top or left): the surface grows away from it
    /// toward positive coordinates.
    pub fn near(self) -> bool {
        matches!(self, Self::Top | Self::Left)
    }
}

/// Surface as declared by the core (`--surfaces`, JSON). The fields this host does not use yet are
/// ignored.
#[derive(Clone, Debug, Deserialize)]
pub struct SurfaceSpec {
    pub name: SurfaceId,
    #[serde(rename = "type")]
    pub kind: String,
    pub edge: String,
    /// Thickness of the surface, measured from its edge.
    pub thickness: f32,
    /// Band reserved on the screen when the surface reserves its space (Bar).
    #[serde(default)]
    pub reserved: Option<f32>,
    #[serde(default)]
    pub reserves_space: bool,
    /// The surface stays above the windows (topmost, the default); a Dock may sit under them
    /// instead, where any window covers it (`on_top = false`).
    #[serde(default = "enabled")]
    pub on_top: bool,
    /// Target screen: `"primary"`, a GDI device or an EDID identity.
    #[serde(default = "primary")]
    pub monitor: String,
    /// Thumbnails on hover (Dock). Defaults to `true`, like the former web host.
    #[serde(default = "enabled")]
    pub preview: bool,
    /// Layout of the previews: `list` (default), `row`, `column` or `grid`.
    #[serde(default)]
    pub preview_layout: String,
    /// Live thumbnails in the previews; off by default.
    #[serde(default)]
    pub preview_thumbnails: bool,
    /// Auto-hide of the floating Dock, or of a Bar, and its settings.
    #[serde(default)]
    pub auto_hide: bool,
    #[serde(default = "auto_hide_delay")]
    pub auto_hide_delay: u32,
    #[serde(default = "auto_hide_wake")]
    pub auto_hide_wake: u32,
    #[serde(default = "auto_hide_wake_delay")]
    pub auto_hide_wake_delay: u32,
    /// What stays at the edge once the Dock has fully retracted: `handle` or `none`, then
    /// the handle's length, `dock` or `fixed` (`collapsed_hint_fixed_width` logical pixels).
    #[serde(default = "collapsed_hint")]
    pub collapsed_hint: String,
    #[serde(default = "collapsed_hint_width")]
    pub collapsed_hint_width: String,
    #[serde(default = "collapsed_hint_fixed_width")]
    pub collapsed_hint_fixed_width: u32,
}

fn enabled() -> bool {
    true
}
fn auto_hide_delay() -> u32 {
    800
}
fn auto_hide_wake() -> u32 {
    4
}
fn auto_hide_wake_delay() -> u32 {
    50
}
fn collapsed_hint() -> String {
    "handle".to_owned()
}
fn collapsed_hint_width() -> String {
    "dock".to_owned()
}
fn collapsed_hint_fixed_width() -> u32 {
    crate::dock_handle::FIXED_DEFAULT
}

fn primary() -> String {
    "primary".to_owned()
}

impl SurfaceSpec {
    pub fn is_dock(&self) -> bool {
        self.kind == "dock"
    }

    pub fn is_bar(&self) -> bool {
        self.kind == "bar"
    }

    pub fn edge(&self) -> Edge {
        Edge::parse(&self.edge)
    }

    /// Logical insets that bound a lateral surface along its edge: the bands reserved at the top
    /// and at the bottom of the same monitor by the other surfaces. A top or bottom
    /// surface keeps the whole width.
    pub fn insets(&self, surfaces: &[SurfaceSpec]) -> (f32, f32) {
        let monitor = |spec: &SurfaceSpec| crate::monitor::resolve(&spec.monitor).map(|m| m.bounds);
        let own = monitor(self);
        self.insets_among(surfaces.iter().filter(|other| monitor(other) == own))
    }

    /// Whether its band is the one reserved on its edge of its monitor, among `surfaces`: a Dock
    /// and a Bar of one edge reserve the widest band alone.
    pub fn holds_its_edge(&self, surfaces: &[SurfaceSpec]) -> bool {
        use crate::seating::Geometry;
        let bands: Vec<_> = surfaces
            .iter()
            .map(|spec| {
                let band = Geometry::of_spec(spec).band?;
                let screen = crate::monitor::resolve(&spec.monitor).map(|m| m.bounds);
                Some((screen, spec.edge(), band))
            })
            .collect();
        surfaces
            .iter()
            .position(|spec| spec.name == self.name)
            .is_some_and(|index| crate::seating::holds_its_edge(index, &bands))
    }

    /// [`Self::insets`] among the surfaces of the same monitor.
    fn insets_among<'a>(&self, neighbours: impl Iterator<Item = &'a SurfaceSpec>) -> (f32, f32) {
        use crate::seating::Geometry;
        let others: Vec<Geometry> = neighbours
            .filter(|other| other.name != self.name)
            .map(Geometry::of_spec)
            .collect();
        crate::seating::insets(&Geometry::of_spec(self), others.iter())
    }

    /// Whether the surface stays above the windows: every Bar, and a Dock unless it sits under them;
    /// an auto-hiding Dock always comes out above them.
    pub fn on_top(&self) -> bool {
        !self.is_dock() || self.on_top || self.auto_hide
    }

    /// The auto-hide of the surface, a Dock or a Bar, when it is on.
    pub fn auto_hide(&self) -> Option<crate::dock::AutoHide> {
        self.auto_hide.then(|| crate::dock::AutoHide {
            delay_ms: self.auto_hide_delay,
            wake_px: self.auto_hide_wake.clamp(1, 1_024),
            wake_delay_ms: self.auto_hide_wake_delay,
        })
    }

    /// Dock options; an auto-hiding Dock reserves nothing: the core says so already.
    pub fn dock_options(&self) -> crate::dock::Options {
        crate::dock::Options {
            edge: self.edge(),
            preview: self.preview,
            preview_layout: crate::preview::Layout::parse(&self.preview_layout),
            preview_thumbnails: self.preview_thumbnails,
            auto_hide: self.auto_hide(),
            collapsed_hint: crate::dock_handle::CollapsedHint::parse(
                &self.collapsed_hint,
                &self.collapsed_hint_width,
                self.collapsed_hint_fixed_width,
            ),
        }
    }

    /// Topics the surface needs in order to draw itself, whatever it declares. A Bar needs none of
    /// its own: each of its topics comes with the Module that shows it ([`crate::bar::Bar`]'s
    /// `content_topics`).
    pub fn topics(&self) -> Vec<String> {
        if self.is_dock() {
            vec![
                loof_ipc::dock::TOPIC_WINDOWS.to_owned(),
                loof_ipc::attention::TOPIC_ATTENTION.to_owned(),
                loof_ipc::systray::TOPIC_SYSTRAY.to_owned(),
            ]
        } else {
            Vec::new()
        }
    }
}

#[derive(Debug)]
pub struct Args {
    pub surfaces: Vec<SurfaceSpec>,
    pub endpoint: Endpoint,
    pub session: u64,
    /// Parent core: the host does not outlive it.
    pub core_pid: Option<u32>,
    /// Resolution endpoint for the Dock thumbnails (port and token of the core).
    pub preview_port: u16,
    pub preview_token: String,
    /// Surfaces not covered when an application is full screen.
    pub fullscreen_saving: crate::foreground::Saving,
    /// The key held with a right-click on a module for its Customize menu.
    pub customize_modifier: crate::carve_menu::Modifier,
}

impl Args {
    pub fn from_env() -> Result<Self, String> {
        // The token goes through the environment, never through argv; it is removed as soon as it
        // is read.
        let token =
            std::env::var("LOOF_WS_TOKEN").map_err(|_| "LOOF_WS_TOKEN absent".to_owned())?;
        // SAFETY: read and removed before any thread is created.
        unsafe { std::env::remove_var("LOOF_WS_TOKEN") };
        let preview_token = std::env::var("LOOF_PREVIEW_TOKEN").unwrap_or_default();
        unsafe { std::env::remove_var("LOOF_PREVIEW_TOKEN") };
        let mut args = Self::parse(std::env::args().skip(1), token)?;
        args.preview_token = preview_token;
        Ok(args)
    }

    fn parse(args: impl Iterator<Item = String>, ws_token: String) -> Result<Self, String> {
        let (mut surfaces, mut ws_port, mut session, mut core_pid) = (None, None, None, None);
        let mut preview_port = 0;
        let mut fullscreen_saving = crate::foreground::Saving::default();
        let mut customize_modifier = crate::carve_menu::Modifier::default();
        let mut args = args.peekable();
        while let Some(flag) = args.next() {
            let mut value = || args.next().ok_or(format!("{flag} without a value"));
            match flag.as_str() {
                "--surfaces" => {
                    surfaces = Some(
                        serde_json::from_str::<Vec<SurfaceSpec>>(&value()?)
                            .map_err(|error| format!("invalid --surfaces: {error}"))?,
                    )
                }
                "--ws-port" => ws_port = Some(value()?.parse().map_err(|_| "invalid --ws-port")?),
                "--session" => session = Some(value()?.parse().map_err(|_| "invalid --session")?),
                "--core-pid" => {
                    core_pid = Some(value()?.parse().map_err(|_| "invalid --core-pid")?)
                }
                "--preview-port" => {
                    preview_port = value()?.parse().map_err(|_| "invalid --preview-port")?
                }
                "--fullscreen-saving" => {
                    let raw = value()?;
                    fullscreen_saving = crate::foreground::Saving::parse(&raw)
                        .ok_or(format!("invalid --fullscreen-saving: {raw}"))?
                }
                "--customize-modifier" => {
                    let raw = value()?;
                    customize_modifier = crate::carve_menu::Modifier::parse(&raw)
                        .ok_or(format!("invalid --customize-modifier: {raw}"))?
                }
                other => return Err(format!("unknown argument: {other}")),
            }
        }
        let session: u64 = session.ok_or("--session required")?;
        Ok(Self {
            surfaces: surfaces.ok_or("--surfaces required")?,
            endpoint: Endpoint {
                ws_port: ws_port.ok_or("--ws-port required")?,
                ws_token,
                session,
            },
            session,
            core_pid,
            preview_port,
            preview_token: String::new(),
            fullscreen_saving,
            customize_modifier,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Args, String> {
        Args::parse(args.iter().map(|arg| arg.to_string()), "t".into())
    }

    #[test]
    fn reads_the_fullscreen_saving_mode() {
        let base = ["--surfaces", "[]", "--ws-port", "1", "--session", "1"];
        let args = parse(&base).unwrap();
        assert_eq!(args.fullscreen_saving, crate::foreground::Saving::Economy);
        let mut standby = base.to_vec();
        standby.extend(["--fullscreen-saving", "standby"]);
        assert_eq!(
            parse(&standby).unwrap().fullscreen_saving,
            crate::foreground::Saving::Standby
        );
        let mut unknown = base.to_vec();
        unknown.extend(["--fullscreen-saving", "turbo"]);
        assert!(parse(&unknown).is_err());
    }

    #[test]
    fn reads_the_customize_modifier() {
        let base = ["--surfaces", "[]", "--ws-port", "1", "--session", "1"];
        let args = parse(&base).unwrap();
        assert_eq!(args.customize_modifier, crate::carve_menu::Modifier::Shift);
        let mut ctrl = base.to_vec();
        ctrl.extend(["--customize-modifier", "ctrl"]);
        assert_eq!(
            parse(&ctrl).unwrap().customize_modifier,
            crate::carve_menu::Modifier::Ctrl
        );
        let mut alt = base.to_vec();
        alt.extend(["--customize-modifier", "alt"]);
        assert!(parse(&alt).is_err());
    }

    #[test]
    fn reads_the_core_contract() {
        let args = parse(&[
            "--surfaces",
            r#"[{"name":"dock","type":"dock","edge":"bottom","thickness":110,"reserved":64,"reserves_space":false,"monitor":"primary"}]"#,
            "--ws-port",
            "4100",
            "--preview-port",
            "4101",
            "--session",
            "3",
            "--core-pid",
            "42",
        ])
        .unwrap();
        assert_eq!(args.session, 3);
        assert_eq!(args.core_pid, Some(42));
        assert_eq!(args.preview_port, 4101);
        assert_eq!(args.endpoint.ws_port, 4100);
        assert_eq!(args.surfaces.len(), 1);
        assert!(args.surfaces[0].is_dock());
        assert_eq!(
            args.surfaces[0].topics(),
            ["windows", "attention", "systray"]
        );
    }

    #[test]
    fn a_lateral_dock_stops_at_the_bands_reserved_on_its_monitor() {
        let surfaces: Vec<SurfaceSpec> = serde_json::from_str(
            r#"[
                {"name":"bar","type":"bar","edge":"top","thickness":34,"reserved":40,"reserves_space":true},
                {"name":"floating","type":"bar","edge":"bottom","thickness":34,"reserved":0,"reserves_space":false},
                {"name":"low","type":"dock","edge":"bottom","thickness":110,"reserves_space":true},
                {"name":"side","type":"dock","edge":"left","thickness":110,"reserved":64,"reserves_space":true},
                {"name":"other","type":"dock","edge":"right","thickness":110,"reserves_space":true}
            ]"#,
        )
        .unwrap();
        let side = &surfaces[3];
        assert_eq!(side.edge(), Edge::Left);
        // The reserved band counts, or the height of a surface that reserves without one; a
        // floating bar and the other lateral dock bound nothing.
        assert_eq!(side.insets_among(surfaces.iter()), (40., 110.));
        // A top or bottom surface keeps the whole width.
        assert_eq!(surfaces[0].insets_among(surfaces.iter()), (0., 0.));
    }

    #[test]
    fn the_collapsed_hint_reads_the_core_contract_and_defaults_to_a_dock_wide_handle() {
        use crate::dock_handle::{CollapsedHint, Width};
        let surfaces: Vec<SurfaceSpec> = serde_json::from_str(
            r#"[
                {"name":"plain","type":"dock","edge":"bottom","thickness":110,"auto_hide":true},
                {"name":"fixed","type":"dock","edge":"left","thickness":110,"auto_hide":true,
                 "collapsed_hint":"handle","collapsed_hint_width":"fixed","collapsed_hint_fixed_width":80},
                {"name":"quiet","type":"dock","edge":"bottom","thickness":110,"auto_hide":true,
                 "collapsed_hint":"none"},
                {"name":"floating","type":"dock","edge":"bottom","thickness":110,"reserves_space":true,"auto_hide":true}
            ]"#,
        )
        .unwrap();
        let hint = |index: usize| surfaces[index].dock_options().collapsed_hint;
        assert_eq!(hint(0), CollapsedHint::Handle(Width::Dock));
        assert_eq!(hint(1), CollapsedHint::Handle(Width::Fixed(80)));
        assert_eq!(hint(2), CollapsedHint::None);
        // Auto-hide wins over the reservation: the core sends no reservation with it.
        assert!(surfaces[3].dock_options().auto_hide.is_some());
    }

    /// A Dock stays above the windows unless it says otherwise; an auto-hiding one always comes out
    /// above them, and a Bar never leaves them.
    #[test]
    fn a_dock_stays_above_the_windows_unless_it_sits_under_them() {
        let surfaces: Vec<SurfaceSpec> = serde_json::from_str(
            r#"[
                {"name":"plain","type":"dock","edge":"bottom","thickness":110},
                {"name":"under","type":"dock","edge":"bottom","thickness":110,"on_top":false},
                {"name":"hiding","type":"dock","edge":"bottom","thickness":110,"on_top":false,
                 "auto_hide":true},
                {"name":"bar","type":"bar","edge":"top","thickness":34,"on_top":false}
            ]"#,
        )
        .unwrap();
        let on_top: Vec<bool> = surfaces.iter().map(SurfaceSpec::on_top).collect();
        assert_eq!(on_top, [true, false, true, true]);
    }

    #[test]
    fn refuses_incomplete_or_unknown_arguments() {
        assert!(parse(&["--session", "1", "--ws-port", "1"]).is_err());
        assert!(parse(&["--surfaces", "[]", "--ws-port", "1"]).is_err());
        assert!(
            parse(&[
                "--surfaces",
                "[]",
                "--ws-port",
                "1",
                "--session",
                "1",
                "--x"
            ])
            .is_err()
        );
        assert!(parse(&["--surfaces", "nope", "--ws-port", "1", "--session", "1"]).is_err());
    }
}
