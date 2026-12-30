//! User config: TOML reading, defaults, writing of the default when absent.
//!
//! The **core owns the config** and pushes it to the UI over IPC; the UI never reads the disk
//! (golden rule). **Robust** loading: absent → written with the defaults (discoverable);
//! invalid value → discarded alone, with its default; unreadable document → defaults +
//! logged error. **Never** panics — the shell always starts.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use loof_ipc::{SurfaceId, SurfaceIdError};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub const CURRENT_CONFIG_VERSION: u32 = 12;
const APPLICATIONS_MODULE: &str = "applications";
const BRAND_MODULE: &str = "brand";
const BRAND_OPEN_SETTINGS: &str = "open_settings";
const BRAND_LEFT_CLICK: &str = "left_click";

/// The Module options that left the registry, by Module type: nothing reads them, and the
/// registry no longer declares them. They are named here only, for
/// [`Config::remove_former_module_options`] to take them out of a file that still holds one. The
/// size and the distance of a popup are the Theme's, and so is the artwork of the Start
/// and System menu buttons, which [`crate::module_designs`] moves before it goes. The System menu
/// shows its own labels and descriptions: the overrides a file set for them go as the rest
/// does, without a word (owner decision, 2026-12-03).
const FORMER_MODULE_OPTIONS: [(&str, &[&str]); 3] = [
    ("notifications", &["width", "height", "gap"]),
    ("start", &["design"]),
    (
        "system_menu",
        &["design", "gap", "width", "height", "labels", "descriptions"],
    ),
];
/// Module removed in v10.
const SCRATCHPAD_MODULE: &str = "scratchpad";
const ACTIVE_WINDOW_MODULE: &str = "active_window";
const SYSTEM_MENU_MODULE: &str = "system_menu";

/// Root of the config (`gloof.toml`).
///
/// **Schema v8**: surfaces are declared in a **`[[surface]]`** array and can inherit from
/// `[defaults.bar]` / `[defaults.dock]`; module occurrences can inherit from
/// `[defaults.modules.<type>]`; `datetime` replaces `clock` and `date`. The old documents are
/// still **read** for backward compatibility and are **migrated** automatically on first read
/// (backup beforehand).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    /// Schema version. v1 = singletons; v2 = `[[surface]]`; v3 = defaults per surface type;
    /// v4 = option defaults per module type; v5 = `datetime` time module by blocks;
    /// v6 = the Dock's application list promoted to a structural `applications` module.
    /// v7 = shared CSS base per type and the old named sheet materialized as an override.
    /// v8 = Applications indicators anchored on the screen side; per-Module positions removed.
    /// v9 = canonical Popup Surfaces in the Module options.
    #[serde(default = "default_version")]
    pub version: u32,
    /// Hide the native taskbar at launch: auto-hide (frees the work area) +
    /// `SW_HIDE` on the `explorer.exe` bars, maintained as long as the core runs, **restored on
    /// clean shutdown**. The factory default is `true` since M2; an existing explicit value is
    /// kept and the fallbacks after an invalid config remain `false`. If the core is killed without
    /// a clean shutdown, restarting Explorer brings the taskbar back.
    #[serde(default)]
    pub hide_taskbar: bool,
    /// Removed: it only opened the developer tools of the shell's former web host. Read
    /// then dropped on rewrite.
    #[serde(default, skip_serializing)]
    #[allow(dead_code)]
    pub developer_mode: bool,
    /// Surfaces that a full-screen application does not cover, while it has the foreground:
    /// `normal`, `economy` (default) or `standby`. Unknown value → default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fullscreen_saving: Option<String>,
    /// The key held with a right-click on a module of a Bar or a Dock to open gloof's menu of that
    /// module (`Customize Clock`): `shift` (default) or `ctrl`. A right-click alone keeps the
    /// module's own action. Optional with a default: no migration. Unknown value → default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub customize_modifier: Option<String>,
    /// The keyboard Launcher, `[launcher]`: off by default, written back only once a
    /// value differs from the default.
    #[serde(default, skip_serializing_if = "LauncherConfig::is_default")]
    pub launcher: LauncherConfig,
    /// **Legacy v1** — read for backward compatibility, never rewritten (migrated to `surfaces`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bar: Option<BarConfig>,
    /// **Legacy v1** — read for backward compatibility, never rewritten (migrated to `surfaces`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dock: Option<DockConfig>,
    /// Optional shared defaults. Explicit instance values always win.
    /// Identity, monitor placement and module composition deliberately remain per-instance.
    #[serde(default, skip_serializing_if = "SurfaceDefaults::is_empty")]
    pub defaults: SurfaceDefaults,
    /// Declared surfaces (`[[surface]]`, schemas v2+). Empty on a v1 config → synthesized from
    /// `bar`/`dock` by [`Config::effective_surfaces`].
    #[serde(default, rename = "surface", skip_serializing_if = "Vec::is_empty")]
    pub surfaces: Vec<SurfaceConfig>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SurfaceDefaults {
    #[serde(default, skip_serializing_if = "SurfaceTypeDefaults::is_empty")]
    pub bar: SurfaceTypeDefaults,
    #[serde(default, skip_serializing_if = "SurfaceTypeDefaults::is_empty")]
    pub dock: SurfaceTypeDefaults,
    /// Option defaults shared by every occurrence of a module type. The inner map contains only
    /// module options: `type` and zone composition never belong here. An occurrence resolves
    /// each option as: its own, then `[defaults.<kind>.modules.<type>]` ([`SurfaceTypeDefaults`]),
    /// then this table, then the built-in default.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub modules: BTreeMap<String, Map<String, Value>>,
}

impl SurfaceDefaults {
    pub fn is_empty(&self) -> bool {
        self.bar.is_empty() && self.dock.is_empty() && self.modules.is_empty()
    }

    /// Every table of module option defaults, whichever level it sits at: the generic
    /// `[defaults.modules.<type>]` and the per-kind `[defaults.<kind>.modules.<type>]`.
    fn module_tables_mut(&mut self) -> impl Iterator<Item = (&String, &mut Map<String, Value>)> {
        self.modules
            .iter_mut()
            .chain(self.bar.modules.iter_mut())
            .chain(self.dock.modules.iter_mut())
    }

    pub fn for_kind(&self, kind: SurfaceKind) -> &SurfaceTypeDefaults {
        match kind {
            SurfaceKind::Bar => &self.bar,
            SurfaceKind::Dock => &self.dock,
        }
    }

    /// Fills the options a module occurrence leaves out, key by key: its own, then
    /// `[defaults.<kind>.modules.<type>]`, then `[defaults.modules.<type>]`.
    fn apply_module_options(&self, surface: &mut SurfaceConfig) {
        let kind_modules = &self.for_kind(surface.kind).modules;
        for modules in [&mut surface.start, &mut surface.center, &mut surface.end] {
            for module in modules {
                module.apply_defaults(kind_modules);
                module.apply_defaults(&self.modules);
            }
        }
    }
}

// No `deny_unknown_fields`: it was the only struct with it, so a single typo under [defaults.bar] /
// [defaults.dock] (e.g. `hight = 40`) failed the whole `toml::from_str::<Config>` and the resident
// loader fell back to built-in defaults, discarding every surface/monitor/module. Unknown keys are now
// tolerated (like the rest of Config); the Settings validator surfaces them as per-path issues instead.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SurfaceTypeDefaults {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge: Option<String>,
    /// Thickness of the surface, measured from its edge. Written `height` up to v11.
    #[serde(default, alias = "height", skip_serializing_if = "Option::is_none")]
    pub thickness: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reserved: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reserves_space: Option<bool>,
    /// Whether every Dock stays above the windows unless it sets its own (`on_top`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_top: Option<bool>,
    /// Legacy v5: migrated to `[defaults.modules.applications].windows`.
    #[serde(default, skip_serializing)]
    pub windows: Option<String>,
    /// Legacy v5: migrated to `[defaults.modules.applications].preview`.
    #[serde(default, skip_serializing)]
    pub preview: Option<bool>,
    /// Removed: every surface gives way to full screen. Read then dropped on
    /// rewrite.
    #[serde(default, skip_serializing, rename = "respect_fullscreen")]
    pub _respect_fullscreen: Option<bool>,
    /// Legacy v5: migrated to `[defaults.modules.applications].group_pinned`.
    #[serde(default, skip_serializing)]
    pub group_pinned: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_hide: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_hide_delay: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_hide_wake: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_hide_wake_delay: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collapsed_hint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collapsed_hint_width: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collapsed_hint_fixed_width: Option<u32>,
    /// Option defaults of a module type on this kind of surface only
    /// (`[defaults.<kind>.modules.<type>]`). They win over `[defaults.modules.<type>]`
    /// and lose to the options of an occurrence. Optional and empty by default.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub modules: BTreeMap<String, Map<String, Value>>,
}

impl SurfaceTypeDefaults {
    pub fn is_empty(&self) -> bool {
        self.edge.is_none()
            && self.thickness.is_none()
            && self.reserved.is_none()
            && self.reserves_space.is_none()
            && self.on_top.is_none()
            && self.windows.is_none()
            && self.preview.is_none()
            && self.group_pinned.is_none()
            && self.auto_hide.is_none()
            && self.auto_hide_delay.is_none()
            && self.auto_hide_wake.is_none()
            && self.auto_hide_wake_delay.is_none()
            && self.collapsed_hint.is_none()
            && self.collapsed_hint_width.is_none()
            && self.collapsed_hint_fixed_width.is_none()
            && self.modules.is_empty()
    }

    fn apply_to(&self, surface: &mut SurfaceConfig) {
        if surface.edge.is_none() {
            surface.edge.clone_from(&self.edge);
        }
        if surface.thickness.is_none() {
            surface.thickness = self.thickness;
        }
        if surface.reserved.is_none() {
            surface.reserved = self.reserved;
        }
        // The auto-hide is a Bar's as much as a Dock's.
        if surface.auto_hide.is_none() {
            surface.auto_hide = self.auto_hide;
        }
        if surface.auto_hide_delay.is_none() {
            surface.auto_hide_delay = self.auto_hide_delay;
        }
        if surface.auto_hide_wake.is_none() {
            surface.auto_hide_wake = self.auto_hide_wake;
        }
        if surface.auto_hide_wake_delay.is_none() {
            surface.auto_hide_wake_delay = self.auto_hide_wake_delay;
        }
        if matches!(surface.kind, SurfaceKind::Dock) {
            if surface.reserves_space.is_none() {
                surface.reserves_space = self.reserves_space;
            }
            if surface.on_top.is_none() {
                surface.on_top = self.on_top;
            }
            if surface.collapsed_hint.is_none() {
                surface.collapsed_hint.clone_from(&self.collapsed_hint);
            }
            if surface.collapsed_hint_width.is_none() {
                surface
                    .collapsed_hint_width
                    .clone_from(&self.collapsed_hint_width);
            }
            if surface.collapsed_hint_fixed_width.is_none() {
                surface.collapsed_hint_fixed_width = self.collapsed_hint_fixed_width;
            }
        }
    }
}

/// Declaration of the "bar" surface: geometry + **modules per zone**, in display order.
/// Generic schema (dock/switcher will be other surfaces of the same type).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BarConfig {
    /// Anchor edge (`top`/`bottom`), applied at host launch (CLI args).
    #[serde(default = "default_edge")]
    pub edge: String,
    /// Logical height (px @96), applied at host launch.
    #[serde(default = "default_height")]
    pub height: f32,
    /// User CSS (path relative to the config folder). Read by the core and pushed to the UI in
    /// live reload. `None` = no user layer (base theme only).
    #[serde(default = "default_css")]
    pub css: Option<String>,
    #[serde(default = "default_left")]
    pub left: Vec<ModuleDecl>,
    #[serde(default = "default_center")]
    pub center: Vec<ModuleDecl>,
    #[serde(default = "default_right")]
    pub right: Vec<ModuleDecl>,
}

/// Declaration of the "dock" surface: geometry + reservation mode. The dock is a
/// **preset** of the surface primitive — same engine as the bar, distinct settings. The
/// geometry is passed to the host at launch (CLI args, like the bar); the UI does not read the
/// disk.
///
/// Coming (next workstreams): modules/pinned apps and user CSS layer of the dock — hence a
/// deliberately extensible schema here.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DockConfig {
    /// Anchor edge (`top`/`bottom`). Default `bottom` (macOS feel).
    #[serde(default = "default_dock_edge")]
    pub edge: String,
    /// **Dock size** = logical height (px @96) of the **window** — the vertical footprint that
    /// the core reserves for the dock canvas (includes the wave's overflow margin). It is a
    /// **native footprint** setting, distinct from the **icon size** (the latter, with the style
    /// and the wave, lives in `dock.css`). This value is a
    /// **minimum**: the DOM can enlarge the window to its maximum vertical envelope. Default 110.
    #[serde(default = "default_dock_height")]
    pub height: f32,
    /// Logical height (px @96) of the **reserved band** (the pill), used only if
    /// `reserves_space` (appbar mode: windows move back by as much). Default 64.
    #[serde(default = "default_dock_reserved")]
    pub reserved: f32,
    /// User CSS of the dock (path relative to the config folder), pushed in live reload to the
    /// dock surface. `None` = no user layer (base theme only). Default
    /// `dock.css`.
    #[serde(default = "default_dock_css")]
    pub css: Option<String>,
    /// Does the dock **reserve** its band (appbar, windows move back) or does it **float** as a
    /// non-reserving overlay (macOS default, windows pass beneath)? Default `false` (floating).
    #[serde(default = "default_dock_reserves_space")]
    pub reserves_space: bool,
    /// **Pinned** applications: displayed in order at the head of the dock, whether
    /// they run or not; a pinned app that is running **merges** into its window (matching by the
    /// app key). Clicking a non-launched pinned app launches it. v1 = **apps**
    /// (exe/`.lnk`, AUMID); files/folders later. Default: empty.
    #[serde(default)]
    pub pinned: Vec<PinnedApp>,
}

/// A pinned application of the dock. Two forms in the TOML:
/// - **short** — an exe or `.lnk` path: `"C:\\Tools\\zed.exe"`;
/// - **detailed** — `{ exe = "..." }`, `{ aumid = "...!App" }`, or both, with an optional
///   `label`. When both are present, the AUMID remains the identity and the launch target;
///   the exe is a durable source of icon and jump list for the Win32 applications that publish
///   their own AUMID without being resolvable in `AppsFolder`.
///
/// The `exe`/the path gives an `Exe` identity (key = lowercase path); the `aumid` an `Aumid`
/// identity (key = lowercase AUMID) — **the same keys as the running windows**, hence a
/// trivial running ↔ pinned matching. The core (not this module) maps to `loof_winsys`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PinnedApp {
    /// Short form: path of an executable or of a `.lnk` shortcut.
    Path(String),
    /// A group: a virtual folder of the applications Module, listed under its own key.
    /// It holds pinned applications and never another group. Declared before `Detailed`, whose
    /// fields are all optional and would otherwise match any object.
    Group {
        /// Identifier of the group, unique in its Dock.
        group: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        items: Vec<PinnedApp>,
    },
    /// Detailed form: `exe` **xor** `aumid`, plus an optional display `label`.
    Detailed {
        #[serde(default)]
        exe: Option<String>,
        #[serde(default)]
        aumid: Option<String>,
        #[serde(default)]
        label: Option<String>,
        /// Pinned from the list of installed applications before any of its windows was seen: the
        /// Start menu shortcut declares `aumid`, but the windows may group under
        /// `exe` instead. The first window observed settles it (`dock::settle_tentative_pins`).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        tentative: bool,
    },
}

/// Normalized view of a [`PinnedApp`]: `exe` and `aumid` can coexist with distinct roles,
/// plus the possible display `label`.
pub struct PinnedResolved {
    pub exe: Option<String>,
    pub aumid: Option<String>,
    pub label: Option<String>,
}

impl PinnedApp {
    /// Brings the two on-disk forms back to a uniform view (the core decides what to launch).
    pub fn resolved(&self) -> PinnedResolved {
        match self {
            PinnedApp::Path(p) => PinnedResolved {
                exe: Some(p.clone()),
                aumid: None,
                label: None,
            },
            // A group launches nothing: its items do.
            PinnedApp::Group { label, .. } => PinnedResolved {
                exe: None,
                aumid: None,
                label: label.clone(),
            },
            PinnedApp::Detailed {
                exe, aumid, label, ..
            } => PinnedResolved {
                exe: exe.clone(),
                aumid: aumid.clone(),
                label: label.clone(),
            },
        }
    }
}

/// Declaration of a module in a zone. Two equivalent forms in the TOML:
/// - **short** — just the type: `"datetime"`;
/// - **detailed** — type + options: `{ type = "datetime", blocks = ["hour_24"] }`.
///
/// The options are **flexible per module** (the core does not interpret them, it passes them to the
/// UI which hands them to the widget). The core normalizes both forms into `{ type, options }` for
/// the UI (see [`surface_payload`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ModuleDecl {
    Simple(String),
    Detailed {
        #[serde(rename = "type")]
        kind: String,
        #[serde(flatten)]
        options: Map<String, Value>,
    },
}

/// Canonical `group_pinned` value; `left` and `right` were its names up to v11.
fn group_pinned_value(value: &str) -> Option<&'static str> {
    match value.trim().to_ascii_lowercase().as_str() {
        "start" | "left" => Some("start"),
        "end" | "right" => Some("end"),
        "ungrouped" => Some("ungrouped"),
        _ => None,
    }
}

/// The v12 names of the options of one module declaration ([`Config::migrate_start_end_v12`]).
fn start_end_options_v12(kind: &str, options: &mut Map<String, Value>) -> bool {
    let along = |value: &Value| match value.as_str()?.trim().to_ascii_lowercase().as_str() {
        "left" => Some("start"),
        "right" => Some("end"),
        _ => None,
    };
    match kind {
        "systray" => {
            let Some(side) = options.remove("chevron_side") else {
                return false;
            };
            // An explicit new key wins over the former one.
            if !options.contains_key("chevron_position") {
                let position = along(&side).map_or(side.clone(), |value| value.into());
                options.insert("chevron_position".into(), position);
            }
            true
        }
        APPLICATIONS_MODULE => match options.get("group_pinned").and_then(along) {
            Some(value) => {
                options.insert("group_pinned".into(), value.into());
                true
            }
            None => false,
        },
        _ => false,
    }
}

/// Adopts the closed legacy System menu popup contract. Earlier configurations may group options
/// under `popup`, use `mode = menu|panel|fullscreen`, and carry the retired `material`. Flat keys
/// win over nested keys, `placement = "auto"` is obsolete, and every unknown nested key remains
/// visible to validation instead of being silently discarded. Geometry stays as a compatibility
/// override while `popup_surface = flyout|panel|overlay` is canonical.
fn normalize_legacy_system_menu_popup_options(options: &mut Map<String, Value>) -> bool {
    const POPUP_KEYS: [&str; 11] = [
        "popup_surface",
        "presentation",
        "mode",
        "material",
        "alignment",
        "gap",
        "width",
        "height",
        "monitor",
        "bounds",
        "placement",
    ];

    let placement = match options.get("popup") {
        None => None,
        Some(Value::Object(popup)) => {
            if popup.keys().any(|key| !POPUP_KEYS.contains(&key.as_str())) {
                return false;
            }
            match popup.get("placement") {
                None => None,
                Some(Value::String(value))
                    if matches!(value.as_str(), "auto" | "start" | "center" | "end") =>
                {
                    Some(value.clone())
                }
                Some(_) => return false,
            }
        }
        Some(_) => return false,
    };

    let nested = options.remove("popup");
    let had_nested = nested.is_some();
    if let Some(Value::Object(mut popup)) = nested {
        popup.remove("placement");
        for (key, value) in popup {
            options.entry(key).or_insert(value);
        }
    }
    if let Some(placement) = placement.filter(|value| value != "auto") {
        options
            .entry("alignment")
            .or_insert(Value::String(placement));
    }

    let legacy_mode = options.remove("mode");
    let had_legacy_mode = legacy_mode.is_some();
    if !options.contains_key("popup_surface")
        && !options.contains_key("presentation")
        && let Some(Value::String(mode)) = legacy_mode
    {
        let popup_surface = match mode.as_str() {
            "fullscreen" => "overlay",
            "panel" => "panel",
            _ => "flyout",
        };
        options.insert(
            "popup_surface".into(),
            Value::String(popup_surface.to_string()),
        );
    }
    let renamed_surface = rename_option_alias(options, "presentation", "popup_surface");
    let removed_material = options.remove("material").is_some();
    had_nested || had_legacy_mode || renamed_surface || removed_material
}

fn rename_option_alias(options: &mut Map<String, Value>, legacy: &str, canonical: &str) -> bool {
    let Some(value) = options.remove(legacy) else {
        return false;
    };
    options.entry(canonical.to_owned()).or_insert(value);
    true
}

impl ModuleDecl {
    /// Type of the module (`datetime`, `systray`, …) — whatever the form (short or detailed).
    pub fn kind(&self) -> &str {
        match self {
            ModuleDecl::Simple(s) => s,
            ModuleDecl::Detailed { kind, .. } => kind,
        }
    }

    pub(crate) fn options(&self) -> Option<&Map<String, Value>> {
        match self {
            ModuleDecl::Simple(_) => None,
            ModuleDecl::Detailed { options, .. } => Some(options),
        }
    }

    /// `false` for a module asleep (`enabled = false`): it keeps its rank, the host paints nothing.
    pub(crate) fn is_awake(&self) -> bool {
        self.options()
            .and_then(|options| options.get("enabled"))
            .and_then(Value::as_bool)
            .unwrap_or(true)
    }

    pub(crate) fn string_list_option(&self, key: &str) -> Option<Vec<String>> {
        self.options()?
            .get(key)?
            .as_array()?
            .iter()
            .map(|value| value.as_str().map(str::to_owned))
            .collect()
    }

    pub(crate) fn remove_option(&mut self, key: &str) -> bool {
        let ModuleDecl::Detailed { kind, options } = self else {
            return false;
        };
        if options.remove(key).is_none() {
            return false;
        }
        if options.is_empty() {
            *self = ModuleDecl::Simple(kind.clone());
        }
        true
    }

    /// v12: see [`Config::migrate_start_end_v12`].
    fn migrate_start_end_v12(&mut self) -> bool {
        match self {
            ModuleDecl::Simple(_) => false,
            ModuleDecl::Detailed { kind, options } => start_end_options_v12(kind, options),
        }
    }

    fn migrate_popup_surface_v9(&mut self) -> bool {
        let Self::Detailed { kind, options } = self else {
            return false;
        };
        match kind.as_str() {
            "notifications" | "system_menu" => {
                rename_option_alias(options, "presentation", "popup_surface")
            }
            "systray" => rename_option_alias(options, "overflow_presentation", "overflow_mode"),
            _ => false,
        }
    }

    /// Uniform form sent to the UI: `{ "type": ..., "options": { ... } }`.
    fn normalized(&self) -> Value {
        match self {
            ModuleDecl::Simple(s) => json!({ "type": s, "options": {} }),
            ModuleDecl::Detailed { kind, options } => json!({ "type": kind, "options": options }),
        }
    }

    fn apply_defaults(&mut self, defaults: &BTreeMap<String, Map<String, Value>>) {
        let Some(inherited) = defaults
            .get(self.kind())
            .filter(|options| !options.is_empty())
        else {
            return;
        };
        match self {
            ModuleDecl::Simple(kind) => {
                *self = ModuleDecl::Detailed {
                    kind: kind.clone(),
                    options: inherited.clone(),
                };
            }
            ModuleDecl::Detailed { options, .. } => {
                for (key, value) in inherited {
                    options.entry(key.clone()).or_insert_with(|| value.clone());
                }
            }
        }
    }

    fn migrate_legacy_datetime(
        &mut self,
        clock_defaults: Option<&Map<String, Value>>,
        date_defaults: Option<&Map<String, Value>>,
    ) -> bool {
        let legacy_kind = self.kind();
        let defaults = match legacy_kind {
            "clock" => clock_defaults,
            "date" => date_defaults,
            _ => return false,
        };
        let mut effective = defaults.cloned().unwrap_or_default();
        if let Some(explicit) = self.options() {
            effective.extend(explicit.clone());
        }
        let blocks = if legacy_kind == "clock" {
            legacy_clock_blocks(&effective)
        } else {
            legacy_date_blocks(&effective)
        };
        *self = ModuleDecl::Detailed {
            kind: "datetime".into(),
            options: Map::from_iter([(
                "blocks".into(),
                Value::Array(blocks.into_iter().map(Value::String).collect()),
            )]),
        };
        true
    }

    fn normalize_legacy_system_menu_popup(&mut self) -> bool {
        let ModuleDecl::Detailed { kind, options } = self else {
            return false;
        };
        kind == SYSTEM_MENU_MODULE && normalize_legacy_system_menu_popup_options(options)
    }
}

impl From<&str> for ModuleDecl {
    fn from(s: &str) -> Self {
        ModuleDecl::Simple(s.to_string())
    }
}

/// **Type** of a surface — drives its behavior: a `bar` is fully
/// interactive and carries modules; a `dock` carries the window list/pinned apps and the
/// pill/click-through mechanics. Extensible (future surface types).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SurfaceKind {
    Bar,
    Dock,
}

impl SurfaceKind {
    /// Canonical name of the type (serves as the default surface name).
    pub fn as_str(self) -> &'static str {
        match self {
            SurfaceKind::Bar => "bar",
            SurfaceKind::Dock => "dock",
        }
    }
}

/// Generic declaration of a surface (`[[surface]]`): **type** (behavior) +
/// **name** (free identity — IPC/CSS routing) + superset of the settings. Absent settings fall
/// back to the **type's** defaults (resolved by the `*_or_default` accessors) — the TOML stays
/// minimal.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SurfaceConfig {
    /// Type of the surface (`type = "bar"|"dock"`) — drives the behavior, never the name.
    #[serde(rename = "type")]
    pub kind: SurfaceKind,
    /// Free, unique identity (deduplicated on load). Routes the IPC (`Hello{surface}`) and the CSS.
    #[serde(default)]
    pub name: String,
    /// `false` puts the surface in standby, the way `enabled = false` does a Module
    /// ([`ModuleDecl::is_awake`]): it stays declared with its settings, Modules, pinned
    /// applications and Effects, but the core declares no window for it to the host, so it
    /// reserves no band and never takes part in the presence fallback. Absent means on the
    /// desktop; `true` is never written back.
    #[serde(default, skip_serializing_if = "on_the_desktop")]
    pub enabled: Option<bool>,
    /// Anchor edge (`top`/`bottom`). Default: `top` (bar) / `bottom` (dock).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge: Option<String>,
    /// Logical thickness from the edge, exact for a bar, minimal for a Dock (px @96).
    /// Default: 44 / 110. Written `height` up to v11.
    #[serde(default, alias = "height", skip_serializing_if = "Option::is_none")]
    pub thickness: Option<f32>,
    /// Reserved band (px @96), if the surface reserves. Default: `thickness` (bar) / 64 (dock).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reserved: Option<f32>,
    /// Does it reserve its band (appbar)? A **bar always reserves** (its job); a dock chooses
    /// (default floating). NB: only changes the windowing, never the click opacity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reserves_space: Option<bool>,
    /// Does the Dock stay above the windows (topmost, default) or sit under them, over the desktop,
    /// where any window can cover it? Independent of the reservation.
    /// Not read while the Dock auto-hides: it then always comes out above the windows. A Bar always
    /// stays above them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_top: Option<bool>,
    /// Monitor that owns the surface: `"primary"` (default), a stable
    /// `"edid:LEN:68C7:UTP03B6C"` identity, or a legacy `"\\\\.\\DISPLAY2"` GDI name. A missing
    /// monitor never blocks startup: the surface falls back to the primary monitor and returns when
    /// its target becomes available again.
    ///
    /// There is no multi-screen surface: one surface = one window, one identity, one
    /// IPC connection. "The same bar on two screens" = **two** `[[surface]]`, distinct names,
    /// same shared style of the type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitor: Option<String>,
    /// Removed: the identifier of the file that styled this instance alone
    /// (`themes/instances/<id>.toml`). The style is a layer of the Theme library that
    /// targets the instance now. Read so that the one-time move at startup
    /// ([`crate::instance_looks::migrate`]) can find the file, never written back.
    #[serde(default, skip_serializing)]
    pub look: Option<String>,
    /// Removed: former instance CSS override relative to the config folder. Read
    /// so as not to refuse an existing config, never applied nor rewritten.
    #[serde(default, skip_serializing)]
    #[allow(dead_code)]
    pub css: Option<String>,
    /// Removed: former external instance sheet. Read so as not to refuse an existing
    /// config, never applied nor rewritten.
    #[serde(default, skip_serializing)]
    #[allow(dead_code)]
    pub css_external: Option<String>,
    /// Modules per zone (bar today; assignable to any surface eventually).
    /// Zones run along the surface edge, from its start to its end; written `left` and `right` up
    /// to v11.
    #[serde(default, alias = "left", skip_serializing_if = "Vec::is_empty")]
    pub start: Vec<ModuleDecl>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub center: Vec<ModuleDecl>,
    #[serde(default, alias = "right", skip_serializing_if = "Vec::is_empty")]
    pub end: Vec<ModuleDecl>,
    /// **Migration-only**: the pinned apps NO LONGER live in the TOML — they are in the
    /// per-surface JSON state (`<name>-taskbar.json`, with the order). This field is only read to
    /// **migrate** an old TOML `pinned` to the JSON (the core empties it then rewrites `gloof.toml`
    /// without it); never rewritten (emptied after migration → `skip_serializing_if`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pinned: Vec<PinnedApp>,
    /// **Window scope** (dock): `"all"` (default) lists all the system's windows,
    /// like the default Windows taskbar; `"this_monitor"` only lists those opened
    /// on the dock's screen. Unknown value → `"all"` + warning.
    ///
    /// Legacy v5: migrated to the `applications` module occurrence.
    #[serde(default, skip_serializing)]
    pub windows: Option<String>,
    /// **Hover preview** (dock): show the fan of live window thumbnails when hovering
    /// an icon. Default: `true`. `false` = disables the preview entirely.
    /// Legacy v5: migrated to the `applications` module occurrence.
    #[serde(default, skip_serializing)]
    pub preview: Option<bool>,
    /// Removed: every surface gives way to the full screen of its screen. Read then
    /// dropped on rewrite.
    #[serde(default, skip_serializing, rename = "respect_fullscreen")]
    pub _respect_fullscreen: Option<bool>,
    /// **Auto-hide** (a Bar too): the surface retracts off screen after a cursor
    /// inactivity delay and wakes up when hovering the screen edge. It wins over the reservation:
    /// an auto-hiding Dock or Bar reserves nothing and comes out above the
    /// windows, whatever `reserves_space`, `reserved` and `on_top` say. Default: `false`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_hide: Option<bool>,
    /// Delay (ms) before retraction once the cursor has left the dock. Default: 800.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_hide_delay: Option<u32>,
    /// Thickness (px) of the wake-up zone at the screen edge (full width). Default: 4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_hide_wake: Option<u32>,
    /// Dwell time (ms) of the cursor in the zone before waking up — prevents a simple crossing
    /// toward a neighboring screen from waking the dock in passing (stacked layout). Default: 50.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_hide_wake_delay: Option<u32>,
    /// **Collapsed hint** (floating Dock with auto-hide): what stays at the screen edge once
    /// the Dock has fully retracted. `"handle"` (default) draws a thin rounded handle inside the
    /// wake zone; `"none"` leaves nothing. Unknown value → `"handle"` + warning.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collapsed_hint: Option<String>,
    /// Length of the handle: `"dock"` (default), the Dock's own length at rest, or `"fixed"`, the
    /// length of [`Self::collapsed_hint_fixed_width`]. Unknown value → `"dock"` + warning.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collapsed_hint_width: Option<String>,
    /// Length (px) of a fixed handle, centred on the Dock. Default: 36.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collapsed_hint_fixed_width: Option<u32>,
    /// **Grouping of pinned apps** (dock): `"start"` gathers them at the head, `"end"` at the tail,
    /// `"ungrouped"` leaves them in place in the persisted order (drag-reorder). Default:
    /// `"ungrouped"` — the behavior from before the option.
    ///
    /// The grouping **overrides** the drag order without erasing it: inside each block, the
    /// icons keep the order the user gave them.
    /// Legacy v5: migrated to the `applications` module occurrence.
    #[serde(default, skip_serializing)]
    pub group_pinned: Option<String>,
    /// **Catch-all, never a surface setting.** In TOML, a scalar written after a table
    /// belongs to that table: a `hide_taskbar = true` added *at the end of the file* lands in
    /// the last `[[surface]]` instead of the root, and would be **silently ignored**. It is
    /// therefore caught here to be **hoisted** ([`Config::hoist_misplaced_flags`]) instead of lost.
    /// Never rewritten under a surface.
    #[serde(default, skip_serializing)]
    pub hide_taskbar: Option<bool>,
}

/// `enabled` of a surface says nothing new unless it is `false`: absent and `true` both mean on the
/// desktop, and only the standby is written.
fn on_the_desktop(enabled: &Option<bool>) -> bool {
    enabled.unwrap_or(true)
}

impl SurfaceConfig {
    /// `false` for a surface in standby (`enabled = false`): declared, but with no window.
    pub fn is_enabled(&self) -> bool {
        on_the_desktop(&self.enabled)
    }

    fn module(&self, kind: &str) -> Option<&ModuleDecl> {
        self.start
            .iter()
            .chain(&self.center)
            .chain(&self.end)
            .find(|module| module.kind() == kind)
    }

    fn applications_modules(&self) -> impl Iterator<Item = &ModuleDecl> {
        self.start
            .iter()
            .chain(&self.center)
            .chain(&self.end)
            .filter(|module| module.kind() == APPLICATIONS_MODULE)
    }

    fn applications_module(&self) -> Option<&ModuleDecl> {
        self.applications_modules().next()
    }

    /// Does this surface hold at least one `applications` Module? A Bar that does keeps pinned
    /// applications of its own, like a Dock; one that does not keeps none.
    pub fn holds_applications_module(&self) -> bool {
        self.applications_module().is_some()
    }

    pub(crate) fn applications_string_option(&self, key: &str) -> Option<&str> {
        self.applications_module()?.options()?.get(key)?.as_str()
    }

    /// Validated identity of an effective surface.
    pub fn surface_id(&self) -> SurfaceId {
        SurfaceId::new_public(&self.name)
            .expect("SurfaceConfig must be normalized by Config::effective_surfaces")
    }

    /// Anchor edge, **normalized** (trim + lowercase) and **validated**: outside the edges allowed
    /// for the type ([`Self::edges`]), fallback to the type's default — same policy as `windows`
    /// and `group_pinned` (an unknown value never blocks startup), announced
    /// through [`Self::edge_is_unknown`]. The validation lives HERE (single point): the host
    /// receives a safe value — before, `edge = "left"` fell back **silently** to `top` in its
    /// binary parsing.
    pub fn edge_or_default(&self) -> String {
        self.known_edge().unwrap_or_else(|| match self.kind {
            SurfaceKind::Bar => default_edge(),
            SurfaceKind::Dock => default_dock_edge(),
        })
    }

    /// Edges this surface type can rest against. A Dock takes the four of them; a Bar stays at
    /// the top or the bottom until its lateral rendering lands.
    pub fn edges(&self) -> &'static [&'static str] {
        match self.kind {
            SurfaceKind::Bar => &["top", "bottom"],
            SurfaceKind::Dock => &["top", "bottom", "left", "right"],
        }
    }

    fn known_edge(&self) -> Option<String> {
        let edge = self.edge.as_deref()?.trim().to_ascii_lowercase();
        self.edges().contains(&edge.as_str()).then_some(edge)
    }

    /// `true` if `edge` is set but not recognized — the core announces it at startup.
    pub fn edge_is_unknown(&self) -> bool {
        self.edge.is_some() && self.known_edge().is_none()
    }
    /// Height of the window. A Status bar without a height fills its band; without a band (floating
    /// bar), it takes the default height.
    pub fn thickness_or_default(&self) -> f32 {
        match self.kind {
            SurfaceKind::Bar => self.thickness.unwrap_or_else(|| {
                Some(self.reserved_or_default())
                    .filter(|band| *band > 0.)
                    .unwrap_or_else(default_height)
            }),
            SurfaceKind::Dock => self.thickness.unwrap_or_else(default_dock_height),
        }
    }
    pub fn reserved_or_default(&self) -> f32 {
        match self.kind {
            SurfaceKind::Bar => self.reserved.unwrap_or_else(default_height),
            SurfaceKind::Dock => self.reserved.unwrap_or_else(default_dock_reserved),
        }
    }
    pub fn reserves_space_or_default(&self) -> bool {
        match self.kind {
            // A bar reserves its band; a zero band lets it float. One that auto-hides
            // reserves nothing, like a Dock.
            SurfaceKind::Bar => !self.auto_hide_effective() && self.reserved_or_default() > 0.,
            // An auto-hiding Dock reserves nothing: retraction wins.
            SurfaceKind::Dock => {
                !self.auto_hide_effective()
                    && self
                        .reserves_space
                        .unwrap_or_else(default_dock_reserves_space)
            }
        }
    }
    /// Does the surface stay above the windows? A Bar always does; a Dock unless `on_top = false`,
    /// and always while it auto-hides (it comes out above the windows).
    pub fn on_top_or_default(&self) -> bool {
        match self.kind {
            SurfaceKind::Bar => true,
            SurfaceKind::Dock => self.auto_hide_effective() || self.on_top.unwrap_or(true),
        }
    }
    /// Monitor target, trimmed: missing or empty becomes `"primary"`.
    /// Physical/GDI resolution is deliberately deferred and repeated after topology changes.
    pub fn monitor_or_default(&self) -> String {
        self.monitor
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("primary")
            .to_string()
    }
    /// Window scope of the dock, **normalized**. Like `group_pinned`, an unknown
    /// value falls back to the default rather than preventing startup.
    pub fn windows_or_default(&self) -> &'static str {
        match self
            .applications_string_option("windows")
            .or(self.windows.as_deref())
            .map(|s| s.trim().to_ascii_lowercase())
            .as_deref()
        {
            Some("this_monitor") => "this_monitor",
            Some("all") => "all",
            _ => match self.kind {
                SurfaceKind::Bar => "this_monitor",
                SurfaceKind::Dock => "all",
            },
        }
    }

    /// **Effective** auto-hide: requested by the config, on a Dock or a Bar. It wins
    /// over the reservation.
    pub fn auto_hide_effective(&self) -> bool {
        self.auto_hide.unwrap_or(false)
    }
    pub fn auto_hide_delay_or_default(&self) -> u32 {
        self.auto_hide_delay.unwrap_or(800)
    }
    pub fn auto_hide_wake_or_default(&self) -> u32 {
        self.auto_hide_wake.unwrap_or(4)
    }
    pub fn auto_hide_wake_delay_or_default(&self) -> u32 {
        self.auto_hide_wake_delay.unwrap_or(50)
    }
    /// What stays at the edge of a fully retracted Dock, **normalized**: `"handle"` or
    /// `"none"`. An unknown value reads as the default, announced by
    /// [`Self::collapsed_hint_is_unknown`].
    pub fn collapsed_hint_or_default(&self) -> &'static str {
        match normalized(self.collapsed_hint.as_deref()).as_deref() {
            Some("none") => "none",
            _ => "handle",
        }
    }
    /// Length of the handle, **normalized**: `"dock"` or `"fixed"`.
    pub fn collapsed_hint_width_or_default(&self) -> &'static str {
        match normalized(self.collapsed_hint_width.as_deref()).as_deref() {
            Some("fixed") => "fixed",
            _ => "dock",
        }
    }
    /// Length (px) of a fixed handle, kept within the registry bounds.
    pub fn collapsed_hint_fixed_width_or_default(&self) -> u32 {
        self.collapsed_hint_fixed_width
            .unwrap_or(36)
            .clamp(COLLAPSED_HINT_FIXED_WIDTH.0, COLLAPSED_HINT_FIXED_WIDTH.1)
    }
    /// `true` when `collapsed_hint` is set to something that is not `handle` or `none`.
    pub fn collapsed_hint_is_unknown(&self) -> bool {
        normalized(self.collapsed_hint.as_deref())
            .is_some_and(|value| !matches!(value.as_str(), "handle" | "none"))
    }
    /// `true` when `collapsed_hint_width` is set to something that is not `dock` or `fixed`.
    pub fn collapsed_hint_width_is_unknown(&self) -> bool {
        normalized(self.collapsed_hint_width.as_deref())
            .is_some_and(|value| !matches!(value.as_str(), "dock" | "fixed"))
    }

    /// `true` if `windows` is set but not recognized — the core announces it at startup.
    pub fn windows_is_unknown(&self) -> bool {
        self.applications_modules().any(|module| {
            module
                .options()
                .and_then(|options| options.get("windows"))
                .and_then(Value::as_str)
                .map(|value| value.trim().to_ascii_lowercase())
                .is_some_and(|value| !matches!(value.as_str(), "all" | "this_monitor"))
        }) || self
            .windows
            .as_deref()
            .map(|value| value.trim().to_ascii_lowercase())
            .is_some_and(|value| !matches!(value.as_str(), "all" | "this_monitor"))
    }

    /// Does this dock only list the windows of its screen? (Always `false` for a bar.)
    pub fn only_this_monitor(&self) -> bool {
        let mut applications = self.applications_modules().peekable();
        if applications.peek().is_none() {
            return self.windows_or_default() == "this_monitor";
        }
        applications.any(|module| {
            let options = module.options();
            // A launcher (pinned only) answers its pins wherever their windows are: the scope is
            // not offered there, and a value kept from before does not apply.
            let launcher = options
                .and_then(|options| options.get("show"))
                .and_then(Value::as_str)
                .is_some_and(|show| show.trim().eq_ignore_ascii_case("pinned"));
            !launcher
                && options
                    .and_then(|options| options.get("windows"))
                    .and_then(Value::as_str)
                    .or(self.windows.as_deref())
                    .map(|value| value.trim().eq_ignore_ascii_case("this_monitor"))
                    .unwrap_or(matches!(self.kind, SurfaceKind::Bar))
        })
    }

    /// Whether this Bar's singleton Active window Module requests a monitor-local snapshot.
    /// Effective user Module defaults have already been merged into this surface.
    pub fn active_window_monitor_exclusive(&self) -> bool {
        if !matches!(self.kind, SurfaceKind::Bar) {
            return false;
        }
        self.module(ACTIVE_WINDOW_MODULE).is_some_and(|module| {
            module
                .options()
                .and_then(|options| options.get("monitor_exclusive"))
                .and_then(Value::as_bool)
                .unwrap_or(true)
        })
    }

    /// Hover preview (dock only; never on a bar). Default: `true` (enabled).
    pub fn preview_or_default(&self) -> bool {
        self.applications_modules().any(|module| {
            module
                .options()
                .and_then(|options| options.get("preview"))
                .and_then(Value::as_bool)
                .or(self.preview)
                .unwrap_or(true)
        })
    }

    /// Layout of the previews (`list`, `row`, `column`, `grid`), **normalized**: an absent or
    /// unknown value falls back to the product default `list`.
    pub fn preview_layout_or_default(&self) -> &'static str {
        self.applications_modules()
            .find_map(|module| {
                module
                    .options()
                    .and_then(|options| options.get("preview_layout"))
                    .and_then(Value::as_str)
            })
            .map_or("list", |layout| match layout {
                "row" => "row",
                "column" => "column",
                "grid" => "grid",
                _ => "list",
            })
    }

    /// Live thumbnails in the previews (`preview_thumbnails`). Off by default: the List
    /// layout then shows no thumbnail, and Row, Column and Grid always show them.
    pub fn preview_thumbnails_or_default(&self) -> bool {
        self.applications_modules().any(|module| {
            module
                .options()
                .and_then(|options| options.get("preview_thumbnails"))
                .and_then(Value::as_bool)
                .unwrap_or(false)
        })
    }

    /// Grouping of pinned apps, **normalized**. An unknown value falls back to `"ungrouped"` rather
    /// than preventing startup — a misspelled setting must never cost the shell
    /// (robust loading). Case- and whitespace-insensitive.
    #[cfg(test)]
    pub fn group_pinned_or_default(&self) -> &'static str {
        self.applications_string_option("group_pinned")
            .or(self.group_pinned.as_deref())
            .and_then(group_pinned_value)
            .unwrap_or("ungrouped")
    }

    /// `true` if `group_pinned` is set but not recognized — the core announces it at startup.
    pub fn group_pinned_is_unknown(&self) -> bool {
        self.applications_string_option("group_pinned")
            .or(self.group_pinned.as_deref())
            .is_some_and(|value| group_pinned_value(value).is_none())
    }
    /// Surface synthesized from a legacy `[bar]` section (schema v1).
    fn from_bar(b: &BarConfig) -> Self {
        SurfaceConfig {
            kind: SurfaceKind::Bar,
            name: "bar".into(),
            enabled: None,
            edge: Some(b.edge.clone()),
            thickness: None,
            reserved: Some(b.height),
            reserves_space: None,
            on_top: None,
            monitor: None,
            look: None,
            css: None,
            css_external: None,
            start: b.left.clone(),
            center: b.center.clone(),
            end: b.right.clone(),
            pinned: Vec::new(),
            windows: None,
            preview: None,
            _respect_fullscreen: None,
            auto_hide: None,
            auto_hide_delay: None,
            auto_hide_wake: None,
            auto_hide_wake_delay: None,
            collapsed_hint: None,
            collapsed_hint_width: None,
            collapsed_hint_fixed_width: None,
            group_pinned: None,
            hide_taskbar: None,
        }
    }
    /// Surface synthesized from a legacy `[dock]` section (schema v1).
    fn from_dock(d: &DockConfig) -> Self {
        SurfaceConfig {
            kind: SurfaceKind::Dock,
            name: "dock".into(),
            enabled: None,
            edge: Some(d.edge.clone()),
            thickness: Some(d.height),
            reserved: Some(d.reserved),
            reserves_space: Some(d.reserves_space),
            on_top: None,
            monitor: None,
            look: None,
            css: None,
            css_external: None,
            start: Vec::new(),
            center: vec![APPLICATIONS_MODULE.into()],
            end: Vec::new(),
            pinned: d.pinned.clone(),
            windows: None,
            preview: None,
            _respect_fullscreen: None,
            auto_hide: None,
            auto_hide_delay: None,
            auto_hide_wake: None,
            auto_hide_wake_delay: None,
            collapsed_hint: None,
            collapsed_hint_width: None,
            collapsed_hint_fixed_width: None,
            group_pinned: None,
            hide_taskbar: None,
        }
    }
}

impl Config {
    /// Recovers the **global** flags that landed under a `[[surface]]` because of the TOML
    /// grammar (a scalar written after a table belongs to it). Without this catch-up, a
    /// `hide_taskbar = true` added at the end of the file — the natural gesture — would be
    /// **silently ignored**. We hoist it, we warn, and the file stays as is (the next rewrite will
    /// put it back in its place, `skip_serializing` guaranteeing that it does not go back under the
    /// surface).
    fn hoist_misplaced_flags(&mut self) {
        if let Some(name) = self
            .surfaces
            .iter()
            .find(|s| s.hide_taskbar.is_some())
            .map(|s| s.name.clone())
        {
            let value = self
                .surfaces
                .iter()
                .find_map(|s| s.hide_taskbar)
                .unwrap_or(false);
            eprintln!(
                "[loof-core] `hide_taskbar` found under [[surface]] \"{name}\": in TOML a scalar placed \
                 after a table belongs to that table. Setting hoisted to the root (= {value}) — write \
                 it BEFORE the first [[surface]]."
            );
            // An explicit root `hide_taskbar` still takes precedence over this hoisting.
            self.hide_taskbar |= value;
            for s in &mut self.surfaces {
                s.hide_taskbar = None;
            }
        }
    }

    /// **Normalized** surfaces: the `[[surface]]` array (v2+) if non-empty, otherwise the synthesis
    /// of the legacy `[bar]`/`[dock]` sections (v1) — absent sections = type defaults (a minimal v1
    /// config stays valid). Names are **normalized**: empty → type name; duplicate →
    /// suffix `-2`, `-3`, … (the identity routes the IPC and the CSS, it must be unique).
    fn normalized_surfaces(&self) -> Result<Vec<SurfaceConfig>, SurfaceIdError> {
        let mut list: Vec<SurfaceConfig> = if !self.surfaces.is_empty() {
            self.surfaces.clone()
        } else {
            vec![
                SurfaceConfig::from_bar(&self.bar.clone().unwrap_or_default()),
                SurfaceConfig::from_dock(&self.dock.clone().unwrap_or_default()),
            ]
        };
        let mut seen = std::collections::HashSet::<SurfaceId>::new();
        for s in &mut list {
            let raw = if s.name.trim().is_empty() {
                s.kind.as_str()
            } else {
                &s.name
            };
            let base = SurfaceId::new_public(raw)?;
            let mut id = base.clone();
            let mut n = 2;
            while !seen.insert(id.clone()) {
                id = base.with_numeric_suffix(n);
                n += 1;
            }
            s.name = id.into_string();
        }
        Ok(list)
    }

    /// Brings a configuration read at an older schema up to [`CURRENT_CONFIG_VERSION`], in memory,
    /// with the steps `load` follows (it also writes the file and keeps a backup; this does not).
    /// That is what the layout fragment of a Setup goes through. `false` when the schema is newer
    /// than this build reads: nothing is touched.
    pub(crate) fn migrate_to_current_in_memory(&mut self) -> bool {
        if self.version > CURRENT_CONFIG_VERSION {
            return false;
        }
        self.normalize_legacy_system_menu_popup();
        if self.version < 8 {
            self.migrate_indicator_anchor_v8();
        }
        self.migrate_popup_surface_v9();
        self.migrate_start_end_v12();
        self.remove_scratchpad_modules_v10();
        self.remove_former_module_options();
        if self.version < CURRENT_CONFIG_VERSION {
            let previous = self.version;
            self.migrate_datetime_v5();
            self.migrate_applications_v6();
            self.migrate_indicator_anchor_v8();
            self.migrate_popup_surface_v9();
            self.remove_scratchpad_modules_v10();
            if previous < 11 {
                self.migrate_bar_reserved_v11();
            }
            self.migrate_start_end_v12();
            self.version = CURRENT_CONFIG_VERSION;
        }
        true
    }

    pub fn effective_surfaces(&self) -> Result<Vec<SurfaceConfig>, SurfaceIdError> {
        let mut surfaces = self.normalized_surfaces()?;
        for surface in &mut surfaces {
            self.defaults.for_kind(surface.kind).apply_to(surface);
            self.defaults.apply_module_options(surface);
        }
        Ok(surfaces)
    }

    pub(crate) fn module_default_string_list(
        &self,
        module_kind: &str,
        key: &str,
    ) -> Option<Vec<String>> {
        self.defaults
            .modules
            .get(module_kind)?
            .get(key)?
            .as_array()?
            .iter()
            .map(|value| value.as_str().map(str::to_owned))
            .collect()
    }

    /// Removes one legacy module option from defaults and every persisted occurrence without
    /// materializing inherited values. Empty detailed declarations become compact strings again.
    pub(crate) fn remove_module_option(&mut self, module_kind: &str, key: &str) -> bool {
        let mut removed = false;
        for table in [
            &mut self.defaults.modules,
            &mut self.defaults.bar.modules,
            &mut self.defaults.dock.modules,
        ] {
            if let Some(options) = table.get_mut(module_kind)
                && options.remove(key).is_some()
            {
                removed = true;
                // Only a table the removal emptied goes: one that was empty already is the user's.
                if options.is_empty() {
                    table.remove(module_kind);
                }
            }
        }
        for surface in &mut self.surfaces {
            for modules in [&mut surface.start, &mut surface.center, &mut surface.end] {
                for module in modules {
                    if module.kind() == module_kind {
                        removed |= module.remove_option(key);
                    }
                }
            }
        }
        removed
    }

    /// Removes the retired notification material option from the semantic Settings document.
    /// The semantic Notification Theme tokens now own that visual choice; startup still
    /// leaves the user's file untouched until an explicit Save.
    pub(crate) fn remove_deprecated_notification_material(&mut self) -> bool {
        self.remove_module_option("notifications", "material")
    }

    /// Takes the Module options that left the registry out of the configuration, in memory:
    /// [`FORMER_MODULE_OPTIONS`], and Gloofy's `open_settings` once its value is carried to
    /// `left_click`. A file that holds one still reads, and the next Save writes it without them.
    /// Returns whether something went.
    pub(crate) fn remove_former_module_options(&mut self) -> bool {
        let mut removed = self.migrate_brand_open_settings() > 0;
        for (kind, keys) in FORMER_MODULE_OPTIONS {
            for key in keys {
                removed |= self.remove_module_option(kind, key);
            }
        }
        removed
    }

    /// Gloofy's `open_settings` becomes the `left_click` it stood for: `false` is a left
    /// click that opens nothing, `true` one that opens Settings. Each level of the inheritance
    /// (the Module defaults, those of the Bars or of the Docks, a placed Gloofy) is settled against
    /// the levels under it as the file had them, so that every Gloofy keeps the click it had: a
    /// `left_click` always won over `open_settings`, wherever each was written. Returns how many
    /// `open_settings` went.
    pub(crate) fn migrate_brand_open_settings(&mut self) -> usize {
        /// What the levels under one say: whether one sets a left click, and their `open_settings`.
        type Below = (bool, Option<bool>);

        fn state(options: Option<&Map<String, Value>>, below: Below) -> Below {
            let Some(options) = options else {
                return below;
            };
            (
                below.0 || options.contains_key(BRAND_LEFT_CLICK),
                options
                    .get(BRAND_OPEN_SETTINGS)
                    .and_then(Value::as_bool)
                    .or(below.1),
            )
        }

        fn settle(options: &mut Map<String, Value>, below: Below) -> bool {
            let Some(former) = options.remove(BRAND_OPEN_SETTINGS) else {
                return false;
            };
            if options.contains_key(BRAND_LEFT_CLICK) || below.0 {
                return true;
            }
            let click = match former.as_bool() {
                Some(false) => Some("none"),
                // Opening Settings is the default: written only over a level that opens nothing.
                Some(true) if below.1 == Some(false) => Some("settings"),
                _ => None,
            };
            if let Some(click) = click {
                options.insert(BRAND_LEFT_CLICK.to_owned(), Value::from(click));
            }
            true
        }

        fn settle_table(table: &mut BTreeMap<String, Map<String, Value>>, below: Below) -> usize {
            let Some(options) = table.get_mut(BRAND_MODULE) else {
                return 0;
            };
            let settled = settle(options, below);
            if settled && options.is_empty() {
                table.remove(BRAND_MODULE);
            }
            usize::from(settled)
        }

        let of_type = state(self.defaults.modules.get(BRAND_MODULE), (false, None));
        let of_bars = state(self.defaults.bar.modules.get(BRAND_MODULE), of_type);
        let of_docks = state(self.defaults.dock.modules.get(BRAND_MODULE), of_type);
        let mut settled = settle_table(&mut self.defaults.modules, (false, None))
            + settle_table(&mut self.defaults.bar.modules, of_type)
            + settle_table(&mut self.defaults.dock.modules, of_type);
        for surface in &mut self.surfaces {
            let below = match surface.kind {
                SurfaceKind::Bar => of_bars,
                SurfaceKind::Dock => of_docks,
            };
            for modules in [&mut surface.start, &mut surface.center, &mut surface.end] {
                for module in modules {
                    let ModuleDecl::Detailed { kind, options } = module else {
                        continue;
                    };
                    if kind != BRAND_MODULE || !settle(options, below) {
                        continue;
                    }
                    settled += 1;
                    if options.is_empty() {
                        *module = ModuleDecl::Simple(BRAND_MODULE.to_owned());
                    }
                }
            }
        }
        settled
    }

    /// Persists the v4-compatible systray seed cleanup after the state layer has confirmed that the
    /// value is safe to remove. The dedicated backup is never overwritten.
    pub(crate) fn migrate_systray_seed_on_disk(
        &self,
        path: &Path,
    ) -> std::io::Result<Option<Self>> {
        let mut cleaned = self.clone();
        if !cleaned.remove_module_option("systray", "pinned") {
            return Ok(None);
        }
        let backup = path.with_extension("toml.systray-seed.bak");
        if !backup.exists() {
            std::fs::copy(path, &backup)?;
        }
        let document = serialize_document(&cleaned).map_err(std::io::Error::other)?;
        write_atomic(path, &document)?;
        Ok(Some(cleaned))
    }

    fn migrate_datetime_v5(&mut self) -> usize {
        let clock_defaults = self.defaults.modules.get("clock").cloned();
        let date_defaults = self.defaults.modules.get("date").cloned();
        let mut migrated = 0;
        for surface in &mut self.surfaces {
            for modules in [&mut surface.start, &mut surface.center, &mut surface.end] {
                for module in modules {
                    if module
                        .migrate_legacy_datetime(clock_defaults.as_ref(), date_defaults.as_ref())
                    {
                        migrated += 1;
                    }
                }
            }
        }
        self.defaults.modules.remove("clock");
        self.defaults.modules.remove("date");
        migrated
    }

    /// Canonicalizes legacy System menu popup options in memory. This remains a current-file
    /// adoption rather than a startup rewrite; the next explicit Settings Save writes the new
    /// Popup Surface vocabulary and removes the retired material.
    pub(crate) fn normalize_legacy_system_menu_popup(&mut self) -> usize {
        let mut normalized = 0;
        for (kind, options) in self.defaults.module_tables_mut() {
            if kind == SYSTEM_MENU_MODULE && normalize_legacy_system_menu_popup_options(options) {
                normalized += 1;
            }
        }
        if let Some(bar) = &mut self.bar {
            for modules in [&mut bar.left, &mut bar.center, &mut bar.right] {
                for module in modules {
                    normalized += usize::from(module.normalize_legacy_system_menu_popup());
                }
            }
        }
        for surface in &mut self.surfaces {
            for modules in [&mut surface.start, &mut surface.center, &mut surface.end] {
                for module in modules {
                    normalized += usize::from(module.normalize_legacy_system_menu_popup());
                }
            }
        }
        normalized
    }

    /// Reads the v8 advanced vocabulary while keeping every subsequent serialization canonical.
    /// The canonical key wins when a manually edited file contains both forms.
    /// v10 removes the `scratchpad` module from the Bar and the Dock: the Scratchpad now only opens
    /// from Settings › Theme. Returns the number of occurrences removed.
    pub(crate) fn remove_scratchpad_modules_v10(&mut self) -> usize {
        let mut removed = usize::from(self.defaults.modules.remove(SCRATCHPAD_MODULE).is_some());
        let mut retain = |modules: &mut Vec<ModuleDecl>| {
            let before = modules.len();
            modules.retain(|module| module.kind() != SCRATCHPAD_MODULE);
            removed += before - modules.len();
        };
        if let Some(bar) = &mut self.bar {
            for modules in [&mut bar.left, &mut bar.center, &mut bar.right] {
                retain(modules);
            }
        }
        for surface in &mut self.surfaces {
            for modules in [&mut surface.start, &mut surface.center, &mut surface.end] {
                retain(modules);
            }
        }
        removed
    }

    /// v11: the height of a Status bar is no longer deduced from its band, it is the
    /// reverse — without a thickness, the bar fills its `reserved`. Each Bar keeps exactly its
    /// window and its v10 band: `[defaults.bar]` declares its band, and a value is only written on
    /// the Bar if the new inheritance rule does not give it back. Returns the number of keys
    /// written.
    pub(crate) fn migrate_bar_reserved_v11(&mut self) -> usize {
        let defaults = self.defaults.bar.clone();
        let mut changed = 0;
        if self.defaults.bar.reserved.is_none() {
            self.defaults.bar.reserved = Some(defaults.thickness.unwrap_or_else(default_height));
            changed += 1;
        }
        let new_defaults = self.defaults.bar.clone();
        for surface in &mut self.surfaces {
            if !matches!(surface.kind, SurfaceKind::Bar) {
                continue;
            }
            // v10: window = height; band = `reserved`, otherwise the height.
            let height = surface
                .thickness
                .or(defaults.thickness)
                .unwrap_or_else(default_height);
            let band = surface.reserved.or(defaults.reserved).unwrap_or(height);
            if surface.reserved.or(new_defaults.reserved) != Some(band) {
                surface.reserved = Some(band);
                changed += 1;
            }
            if surface.thickness.or(new_defaults.thickness).unwrap_or(band) != height {
                surface.thickness = Some(height);
                changed += 1;
            }
        }
        changed
    }

    /// v12: positions along a surface read from its start to its end, whatever its
    /// edge. `systray.chevron_side = left | right` becomes `chevron_position = start | end` and
    /// `applications.group_pinned = left | right` becomes `start | end`; the zones themselves are
    /// read by their serde aliases. Applied to every load, so a hand-written former name still
    /// reaches the surfaces; returns the number of options renamed.
    pub(crate) fn migrate_start_end_v12(&mut self) -> usize {
        let mut migrated = 0;
        for (kind, options) in self.defaults.module_tables_mut() {
            migrated += usize::from(start_end_options_v12(kind, options));
        }
        if let Some(bar) = &mut self.bar {
            for modules in [&mut bar.left, &mut bar.center, &mut bar.right] {
                for module in modules {
                    migrated += usize::from(module.migrate_start_end_v12());
                }
            }
        }
        for surface in &mut self.surfaces {
            for modules in [&mut surface.start, &mut surface.center, &mut surface.end] {
                for module in modules {
                    migrated += usize::from(module.migrate_start_end_v12());
                }
            }
        }
        migrated
    }

    pub(crate) fn migrate_popup_surface_v9(&mut self) -> usize {
        let mut migrated = 0;
        for (kind, options) in self.defaults.module_tables_mut() {
            let changed = match kind.as_str() {
                "notifications" | "system_menu" => {
                    rename_option_alias(options, "presentation", "popup_surface")
                }
                "systray" => rename_option_alias(options, "overflow_presentation", "overflow_mode"),
                _ => false,
            };
            migrated += usize::from(changed);
        }
        if let Some(bar) = &mut self.bar {
            for modules in [&mut bar.left, &mut bar.center, &mut bar.right] {
                for module in modules {
                    migrated += usize::from(module.migrate_popup_surface_v9());
                }
            }
        }
        for surface in &mut self.surfaces {
            for modules in [&mut surface.start, &mut surface.center, &mut surface.end] {
                for module in modules {
                    migrated += usize::from(module.migrate_popup_surface_v9());
                }
            }
        }
        migrated
    }

    /// v6 makes the Dock application list an explicit structural Module. Legacy Dock defaults
    /// become Module defaults; per-surface values become occurrence options. The occurrence is
    /// inserted first in the centre zone, which preserves the former implicit order: left Modules,
    /// applications, then the Modules previously configured in centre/right.
    fn migrate_applications_v6(&mut self) -> usize {
        let mut inherited = Map::new();
        if let Some(value) = self.defaults.dock.windows.take() {
            inherited.insert("windows".into(), Value::String(value));
        }
        if let Some(value) = self.defaults.dock.preview.take() {
            inherited.insert("preview".into(), Value::Bool(value));
        }
        if let Some(value) = self.defaults.dock.group_pinned.take() {
            inherited.insert("group_pinned".into(), Value::String(value));
        }
        if !inherited.is_empty() {
            let target = self
                .defaults
                .modules
                .entry(APPLICATIONS_MODULE.into())
                .or_default();
            for (key, value) in inherited {
                target.entry(key).or_insert(value);
            }
        }

        let mut added = 0;
        for surface in &mut self.surfaces {
            if !matches!(surface.kind, SurfaceKind::Dock) {
                continue;
            }
            let mut explicit = Map::new();
            if let Some(value) = surface.windows.take() {
                explicit.insert("windows".into(), Value::String(value));
            }
            if let Some(value) = surface.preview.take() {
                explicit.insert("preview".into(), Value::Bool(value));
            }
            if let Some(value) = surface.group_pinned.take() {
                explicit.insert("group_pinned".into(), Value::String(value));
            }

            let existing = surface
                .start
                .iter_mut()
                .chain(&mut surface.center)
                .chain(&mut surface.end)
                .find(|module| module.kind() == APPLICATIONS_MODULE);
            if let Some(module) = existing {
                if explicit.is_empty() {
                    continue;
                }
                match module {
                    ModuleDecl::Simple(kind) => {
                        *module = ModuleDecl::Detailed {
                            kind: kind.clone(),
                            options: explicit,
                        };
                    }
                    ModuleDecl::Detailed { options, .. } => {
                        for (key, value) in explicit {
                            options.entry(key).or_insert(value);
                        }
                    }
                }
                continue;
            }

            let module = if explicit.is_empty() {
                ModuleDecl::Simple(APPLICATIONS_MODULE.into())
            } else {
                ModuleDecl::Detailed {
                    kind: APPLICATIONS_MODULE.into(),
                    options: explicit,
                }
            };
            surface.center.insert(0, module);
            added += 1;
        }
        added
    }

    /// v8 removes physical indicator placement from the Applications Module. The renderer anchors
    /// both indicators on the screen-facing icon edge and Theme offsets own their composition.
    /// Removing the retired keys instead of translating them avoids preserving a
    /// physical direction that changes meaning when the Dock moves.
    fn migrate_indicator_anchor_v8(&mut self) -> usize {
        ["window_counter_side", "open_indicator_side"]
            .into_iter()
            .map(|key| usize::from(self.remove_module_option(APPLICATIONS_MODULE, key)))
            .sum()
    }

    /// Applies the loader's surface-name normalization in place — synthesize an empty name from the
    /// type, deduplicate with `-2`/`-3` suffixes — WITHOUT materializing type defaults (the saved file
    /// stays inheritance-based). Lets Settings adopt any file the resident shell already runs instead
    /// of rejecting a runnable-but-not-canonical one (F37, option A). A non-empty invalid name leaves
    /// the surfaces untouched so validation reports it.
    pub(crate) fn canonicalize_surface_names(&mut self) {
        if let Ok(surfaces) = self.normalized_surfaces() {
            self.surfaces = surfaces;
        }
    }
}

/// Layout of a surface as consumed by the UI: geometry + **normalized** modules per zone
/// (`{ type, options }`). Decouples the disk schema (short or detailed form) from the UI contract.
/// The surfaces that see only the windows of their screen, as [`crate::dock::set_window_scopes`]
/// takes them: `(surface, screen, the core filters)`. A Dock is filtered by the core; a Bar scopes
/// its Active window itself.
pub fn window_scopes(surfaces: &[SurfaceConfig]) -> Vec<(String, String, bool)> {
    surfaces
        .iter()
        .filter(|s| s.only_this_monitor() || s.active_window_monitor_exclusive())
        .map(|s| {
            (
                s.name.clone(),
                s.monitor_or_default(),
                matches!(s.kind, SurfaceKind::Dock),
            )
        })
        .collect()
}

/// The geometry of a surface as its host seats it: the edge, the thickness of the window and the band
/// it keeps free of maximized windows when it reserves one. A declaration carries it twice: at
/// its root, where the window shows (a Settings preview included), and under `reservation`, what the
/// running configuration reserves, which only a Save changes.
pub fn surface_geometry(s: &SurfaceConfig) -> Value {
    json!({
        "edge": s.edge_or_default(),
        "thickness": s.thickness_or_default(),
        "reserved": s.reserved_or_default(),
        "reserves_space": s.reserves_space_or_default(),
    })
}

/// The key of a declaration that holds the geometry the surface reserves ([`surface_geometry`]).
pub const RESERVATION_KEY: &str = "reservation";
/// The key under which a declaration carries the geometry a preview of Settings would reserve: the
/// host negotiates that band once the gesture has settled, and gives it back when the
/// preview ends. Absent outside a preview, and while the preview reserves what runs.
pub const RESERVATION_PREVIEW_KEY: &str = "reservation_preview";
/// The key under which a declaration says a preview of Settings removes the surface or puts it in
/// standby: the host hides its window and gives its band back until the preview ends.
/// Absent otherwise.
pub const PUT_AWAY_KEY: &str = "put_away";

pub fn surface_payload(s: &SurfaceConfig) -> Value {
    let zone = |mods: &[ModuleDecl]| mods.iter().map(ModuleDecl::normalized).collect::<Vec<_>>();
    let mut payload = json!({
        "edge": s.edge_or_default(),
        "thickness": s.thickness_or_default(),
        "reserved": s.reserved_or_default(),
        "reserves_space": s.reserves_space_or_default(),
        "on_top": s.on_top_or_default(),
        // What this configuration reserves once it runs; `ws::show_modules` puts there what the
        // running one reserves while Settings previews another.
        RESERVATION_KEY: surface_geometry(s),
        "start": zone(&s.start),
        "center": zone(&s.center),
        "end": zone(&s.end),
    });
    if let Some(payload) = payload.as_object_mut() {
        // The auto-hide the surface applies, as `host_surfaces_json` passes it at launch.
        payload.insert("auto_hide".into(), json!(s.auto_hide_effective()));
        payload.insert(
            "auto_hide_delay".into(),
            json!(s.auto_hide_delay_or_default()),
        );
        payload.insert(
            "auto_hide_wake".into(),
            json!(s.auto_hide_wake_or_default()),
        );
        payload.insert(
            "auto_hide_wake_delay".into(),
            json!(s.auto_hide_wake_delay_or_default()),
        );
    }
    if let (SurfaceKind::Dock, Some(payload)) = (s.kind, payload.as_object_mut()) {
        // The handle of a retracted Dock: a Bar has none.
        payload.insert(
            "collapsed_hint".into(),
            json!(s.collapsed_hint_or_default()),
        );
        payload.insert(
            "collapsed_hint_width".into(),
            json!(s.collapsed_hint_width_or_default()),
        );
        payload.insert(
            "collapsed_hint_fixed_width".into(),
            json!(s.collapsed_hint_fixed_width_or_default()),
        );
    }
    payload
}

/// The keys of a surface declaration (`surface_payload`) a running surface applies without a restart:
/// the zones, the auto-hide and handle of a Dock and the geometry of a Bar or a Dock, with the
/// band it reserves. The registry flags them `live = true` (`reserves_space` of a Bar follows
/// its `reserved`, `reservation` is the core's) and a test keeps both in step; `ws::show_modules` and
/// the handshake copy them.
pub const LIVE_DECLARATION_KEYS: [&str; 16] = [
    "start",
    "center",
    "end",
    "auto_hide",
    "auto_hide_delay",
    "auto_hide_wake",
    "auto_hide_wake_delay",
    "collapsed_hint",
    "collapsed_hint_width",
    "collapsed_hint_fixed_width",
    "edge",
    "thickness",
    "reserved",
    "reserves_space",
    "on_top",
    RESERVATION_KEY,
];

fn default_version() -> u32 {
    1
}

fn default_edge() -> String {
    "top".into()
}
/// Bounds (px) of a fixed collapsed handle, those of `dock.collapsed-hint-fixed-width` in the
/// registry.
pub(crate) const COLLAPSED_HINT_FIXED_WIDTH: (u32, u32) = (8, 4096);

/// A trimmed, ASCII-lowercased enum value, the way the configuration boundary reads it.
fn normalized(value: Option<&str>) -> Option<String> {
    value.map(|value| value.trim().to_ascii_lowercase())
}

fn default_height() -> f32 {
    44.0
}
fn default_css() -> Option<String> {
    Some("bar.css".into())
}
fn default_dock_edge() -> String {
    "bottom".into()
}
fn default_dock_height() -> f32 {
    110.0
}
fn default_dock_reserved() -> f32 {
    64.0
}
fn default_dock_reserves_space() -> bool {
    false
}
fn default_dock_css() -> Option<String> {
    Some("dock.css".into())
}
fn default_left() -> Vec<ModuleDecl> {
    vec!["brand".into()]
}
fn default_center() -> Vec<ModuleDecl> {
    vec!["datetime".into()]
}

fn legacy_clock_blocks(options: &Map<String, Value>) -> Vec<String> {
    let twelve_hour = options.get("format").and_then(Value::as_str) == Some("12h");
    let seconds = options
        .get("seconds")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let mut blocks = vec![
        if twelve_hour { "hour_12" } else { "hour_24" }.into(),
        "separator_colon".into(),
        "minute_2".into(),
    ];
    if seconds {
        blocks.extend(["separator_colon".into(), "second_2".into()]);
    }
    if twelve_hour {
        blocks.extend(["space".into(), "period".into()]);
    }
    blocks
}

fn legacy_date_blocks(options: &Map<String, Value>) -> Vec<String> {
    let weekday = options
        .get("weekday")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let mut blocks = Vec::new();
    if weekday {
        blocks.extend([
            "weekday_short".into(),
            "separator_comma".into(),
            "space".into(),
        ]);
    }
    blocks.extend(["day_2".into(), "space".into(), "month_short".into()]);
    blocks
}
fn default_right() -> Vec<ModuleDecl> {
    [
        "cpu",
        "ram",
        "net",
        "bat",
        "vol",
        "notifications",
        "systray",
    ]
    .iter()
    .map(|s| ModuleDecl::from(*s))
    .collect()
}

impl Default for Config {
    fn default() -> Self {
        // Default = current schema: a bar + a dock declared as `[[surface]]` (same settings as the
        // v1 defaults, synthesis reused). `default_version()` stays 1: it is the FIELD's default
        // (a v1 file without `version` is indeed v1) — the default config carries the current
        // version.
        Self {
            version: CURRENT_CONFIG_VERSION,
            hide_taskbar: true,
            developer_mode: false,
            fullscreen_saving: None,
            customize_modifier: None,
            launcher: LauncherConfig::default(),
            bar: None,
            dock: None,
            defaults: SurfaceDefaults::default(),
            surfaces: vec![
                SurfaceConfig::from_bar(&BarConfig::default()),
                SurfaceConfig::from_dock(&DockConfig::default()),
            ],
        }
    }
}

/// Values of `fullscreen_saving`, default first.
pub const FULLSCREEN_SAVING_VALUES: [&str; 3] = ["economy", "normal", "standby"];

/// Values of `customize_modifier`, default first. No `alt`: Alt + right-click on an icon of the tray
/// inspects it.
pub const CUSTOMIZE_MODIFIER_VALUES: [&str; 2] = ["shift", "ctrl"];

/// Values of `launcher.presentation`, default first.
pub const LAUNCHER_PRESENTATIONS: [&str; 2] = ["flyout", "fullscreen"];
/// Values of `launcher.fullscreen`, default first.
pub const LAUNCHER_FULLSCREEN_POLICIES: [&str; 2] = ["ignore", "open"];
/// Bounds of `launcher.width`, in logical pixels, and its default.
pub const LAUNCHER_WIDTH_RANGE: std::ops::RangeInclusive<u32> = 400..=960;
pub const LAUNCHER_DEFAULT_WIDTH: u32 = 560;

/// The `[launcher]` table. Every key may be missing; an unknown `presentation` or
/// `fullscreen` reads as its default (the Settings validator reports it), a `width` outside its
/// bounds is clamped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LauncherConfig {
    pub enabled: bool,
    /// Canonical text of the global shortcut, empty for none (`Ctrl+Alt+Space`).
    pub shortcut: String,
    pub presentation: String,
    pub width: u32,
    pub fullscreen: String,
}

impl Default for LauncherConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            shortcut: String::new(),
            presentation: LAUNCHER_PRESENTATIONS[0].to_owned(),
            width: LAUNCHER_DEFAULT_WIDTH,
            fullscreen: LAUNCHER_FULLSCREEN_POLICIES[0].to_owned(),
        }
    }
}

impl LauncherConfig {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The presentation to use: the declared one when known, the Flyout otherwise.
    pub fn presentation(&self) -> loof_ipc::launcher::Presentation {
        match self.presentation.as_str() {
            "fullscreen" => loof_ipc::launcher::Presentation::Fullscreen,
            _ => loof_ipc::launcher::Presentation::Flyout,
        }
    }

    /// What the shortcut does under a fullscreen application: `ignore` unless `open` is declared.
    pub fn fullscreen_policy(&self) -> loof_ipc::launcher::FullscreenPolicy {
        match self.fullscreen.as_str() {
            "open" => loof_ipc::launcher::FullscreenPolicy::Open,
            _ => loof_ipc::launcher::FullscreenPolicy::Ignore,
        }
    }

    /// The card width inside its bounds.
    pub fn effective_width(&self) -> u32 {
        self.width
            .clamp(*LAUNCHER_WIDTH_RANGE.start(), *LAUNCHER_WIDTH_RANGE.end())
    }
}

impl Config {
    /// Effective `fullscreen_saving`: the declared value if it is known, otherwise `economy`.
    pub fn fullscreen_saving(&self) -> &str {
        self.fullscreen_saving
            .as_deref()
            .filter(|value| FULLSCREEN_SAVING_VALUES.contains(value))
            .unwrap_or(FULLSCREEN_SAVING_VALUES[0])
    }

    /// Effective `customize_modifier`: the declared value if it is known, otherwise `shift`.
    pub fn customize_modifier(&self) -> &str {
        self.customize_modifier
            .as_deref()
            .filter(|value| CUSTOMIZE_MODIFIER_VALUES.contains(value))
            .unwrap_or(CUSTOMIZE_MODIFIER_VALUES[0])
    }

    /// Safety fallback when the configuration cannot be interpreted. It is deliberately
    /// distinct from the factory default: a fresh install replaces the taskbar, but an invalid
    /// or future config must never hide it.
    fn safe_defaults() -> Self {
        Self {
            hide_taskbar: false,
            ..Self::default()
        }
    }
}

impl Default for DockConfig {
    fn default() -> Self {
        Self {
            edge: default_dock_edge(),
            height: default_dock_height(),
            reserved: default_dock_reserved(),
            reserves_space: default_dock_reserves_space(),
            css: default_dock_css(),
            pinned: Vec::new(),
        }
    }
}

impl Default for BarConfig {
    fn default() -> Self {
        Self {
            edge: default_edge(),
            height: default_height(),
            css: default_css(),
            left: default_left(),
            center: default_center(),
            right: default_right(),
        }
    }
}

/// Single path of the config: `%APPDATA%\gloof\gloof.toml`, inside the root of the session profile
/// ([`loof_profile::Profile::config_file`]). **Centralized resolution point** — the portable mode
/// (deferred) would plug in here.
pub fn config_path() -> Option<PathBuf> {
    loof_profile::Profile::current().ok()?.config_file()
}

/// Root of the installed Effect library. Effects keep their own state and package directories;
/// they never share or rewrite the Theme profile library.
pub fn effects_dir() -> Option<PathBuf> {
    config_path().and_then(|path| path.parent().map(|root| root.join("effects")))
}

/// Root of the installed Module library. Packages are owned and validated by the core; renderers
/// receive their source text in the semantic surface payload and never read this directory.
pub fn modules_dir() -> Option<PathBuf> {
    config_path().and_then(|path| path.parent().map(|root| root.join("modules")))
}

/// The configuration the core runs, and whether it is the file on disk.
pub struct Loaded {
    pub config: Config,
    /// Set when `config` is the safe fallback for a file that could not be read or understood
    /// (invalid, newer schema, unreadable). The file is preserved: nothing may write that fallback
    /// over it.
    pub fallback: Option<String>,
    /// Values of the file that could not be read, each with the reason. Every one took
    /// its default and the rest of the file applies. The file still holds them: nothing may write
    /// the configuration in memory over it without first backing it up.
    pub set_aside: Vec<String>,
    /// Why this process keeps the schema of the file and writes nothing over it: a
    /// development build on the default profile would otherwise raise the schema of the installed
    /// release's configuration past what that release reads.
    pub read_only: Option<String>,
}

impl Loaded {
    fn from_disk(config: Config, set_aside: Vec<String>, read_only: Option<String>) -> Self {
        Self {
            config,
            fallback: None,
            set_aside,
            read_only,
        }
    }

    fn fallback(reason: String) -> Self {
        Self {
            config: Config::safe_defaults(),
            fallback: Some(reason),
            set_aside: Vec::new(),
            read_only: None,
        }
    }

    /// Must the file be left as it is, the configuration in memory being written nowhere?
    pub fn preserves_file(&self) -> bool {
        self.fallback.is_some() || !self.set_aside.is_empty() || self.read_only.is_some()
    }
}

/// Whether this process may write `gloof.toml` at a newer schema than the file holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SchemaWrites {
    /// An installation of gloof, or a named profile: the file follows this build's schema.
    Upgrade,
    /// A development build on the default profile, whose configuration belongs to the installed
    /// release: an older file is migrated in memory only and never written.
    KeepFileSchema,
}

impl SchemaWrites {
    pub fn of_this_process() -> Self {
        let default_profile = loof_profile::Profile::current()
            .is_ok_and(|profile| *profile == loof_profile::Profile::DEFAULT);
        let installed = std::env::current_exe()
            .is_ok_and(|exe| loof_profile::install::runs_from_installation(&exe));
        if default_profile && !installed {
            Self::KeepFileSchema
        } else {
            Self::Upgrade
        }
    }

    /// Why the file stays as it is, for a file at `file_version` (`None`: no file yet).
    fn keeps(self, file_version: Option<u32>) -> Option<String> {
        if self == Self::Upgrade {
            return None;
        }
        match file_version {
            Some(version) if version >= CURRENT_CONFIG_VERSION => None,
            Some(version) => Some(format!(
                "gloof.toml is at schema v{version} and this development build would write v{CURRENT_CONFIG_VERSION}, which the installed gloof may not read"
            )),
            None => Some(format!(
                "gloof.toml does not exist and this development build would create it at schema v{CURRENT_CONFIG_VERSION}, which the installed gloof may not read"
            )),
        }
    }
}

/// Reads `text` as a configuration, setting aside each value the typed read rejects:
/// that value takes its default and the rest of the document still applies. Only what prevents
/// reading the document at all fails: malformed TOML, a root that is not a table, or an unreadable
/// `version`, since the schema the other values follow is then unknown.
pub(crate) fn read_tolerant(text: &str) -> Result<(Config, Vec<String>), String> {
    let table: toml::Table = text
        .parse()
        .map_err(|error: toml::de::Error| error.to_string())?;
    let mut document = toml::Value::Table(table);
    let mut set_aside = Vec::new();
    // TOML reads `nan` and `inf`, JSON has no such numbers: a surface would reach the host with a
    // `null` thickness, which the host refuses before showing any surface.
    remove_non_finite(&mut document, "", &mut set_aside);
    // Path and reason of the last value removed: removing a required value (a surface `type`)
    // makes its parent fail next, and that parent is then reported once, with the first reason.
    let mut last: Option<(String, String)> = None;
    loop {
        let error = match serde_path_to_error::deserialize::<_, Config>(document.clone()) {
            Ok(cfg) => return Ok((cfg, set_aside)),
            Err(error) => error,
        };
        let path = error.path();
        let mut reason = error.inner().to_string();
        let first = path.iter().next();
        if matches!(first, Some(serde_path_to_error::Segment::Map { key }) if key == "version") {
            return Err(format!("unreadable `version`: {reason}"));
        }
        let raw = path.to_string();
        if let Some((previous, previous_reason)) = last.take()
            && previous
                .strip_prefix(&raw)
                .is_some_and(|rest| rest.starts_with(['.', '[']))
        {
            set_aside.pop();
            reason = previous_reason;
        }
        let entry = format!("{}: {reason}", describe_path(&document, path));
        if !remove_at(&mut document, path) {
            return Err(reason);
        }
        set_aside.push(entry);
        last = Some((raw, reason));
    }
}

/// Removes every float of `value` that is not finite (`nan`, `inf`) or that a configuration number
/// (`f32`) cannot hold, which would read as an infinity: each one is set aside with its path and
/// takes its default like any other unreadable value.
fn remove_non_finite(value: &mut toml::Value, path: &str, set_aside: &mut Vec<String>) {
    let reason = "not a finite number";
    let unreadable = |value: &toml::Value| {
        value
            .as_float()
            .is_some_and(|number| number.is_nan() || number.abs() > f64::from(f32::MAX))
    };
    match value {
        toml::Value::Table(table) => {
            table.retain(|key, child| {
                let child_path = if path.is_empty() {
                    key.to_string()
                } else {
                    format!("{path}.{key}")
                };
                // The root `version` stays: unreadable, it makes the whole document unreadable.
                if unreadable(child) && child_path != "version" {
                    set_aside.push(format!("{child_path}: {reason}"));
                    return false;
                }
                remove_non_finite(child, &child_path, set_aside);
                true
            });
        }
        toml::Value::Array(items) => {
            let mut index = 0;
            items.retain_mut(|child| {
                let child_path = format!("{path}[{index}]");
                index += 1;
                if unreadable(child) {
                    set_aside.push(format!("{child_path}: {reason}"));
                    return false;
                }
                remove_non_finite(child, &child_path, set_aside);
                true
            });
        }
        _ => {}
    }
}

/// `path` as written by `serde_path_to_error`, followed by the name of the `[[surface]]` it lies
/// in: removing a whole surface shifts the index of the next ones.
fn describe_path(document: &toml::Value, path: &serde_path_to_error::Path) -> String {
    use serde_path_to_error::Segment;
    let mut segments = path.iter();
    let surface_name = match (segments.next(), segments.next()) {
        (Some(Segment::Map { key }), Some(Segment::Seq { index })) if key == "surface" => document
            .get("surface")
            .and_then(|surfaces| surfaces.get(*index))
            .and_then(|surface| surface.get("name"))
            .and_then(toml::Value::as_str),
        _ => None,
    };
    match surface_name {
        Some(name) => format!("{path} (surface \"{name}\")"),
        None => path.to_string(),
    }
}

/// Removes the value at `path` from `document`; `false` when the path designates no removable
/// value (the root, or a segment the document does not hold).
fn remove_at(document: &mut toml::Value, path: &serde_path_to_error::Path) -> bool {
    use serde_path_to_error::Segment;
    let segments: Vec<&Segment> = path.iter().collect();
    let Some((last, parents)) = segments.split_last() else {
        return false;
    };
    let mut node = document;
    for segment in parents {
        let child = match (segment, node) {
            (Segment::Map { key }, toml::Value::Table(table)) => table.get_mut(key.as_str()),
            (Segment::Seq { index }, toml::Value::Array(items)) => items.get_mut(*index),
            _ => None,
        };
        let Some(child) = child else {
            return false;
        };
        node = child;
    }
    match (last, node) {
        (Segment::Map { key }, toml::Value::Table(table)) => table.remove(key.as_str()).is_some(),
        (Segment::Seq { index }, toml::Value::Array(items)) if *index < items.len() => {
            items.remove(*index);
            true
        }
        _ => false,
    }
}

/// Loads the config. Absent → writes the current defaults; unreadable value → discarded alone, its
/// default applies and the file is not rewritten; unreadable document (malformed TOML,
/// unreadable `version`) → defaults + logged error;
/// **schema v1** (`[bar]`/`[dock]`, no `[[surface]]`) → current schema on disk with `.bak`;
/// v2 to v8 → v9 with a versioned backup. The returned value is already migrated.
pub fn load() -> Loaded {
    let Some(path) = config_path() else {
        eprintln!("[loof-core] no configuration directory available → defaults");
        return Loaded::fallback("no configuration directory".to_owned());
    };
    load_outcome_with(&path, SchemaWrites::of_this_process())
}

#[cfg(test)]
fn load_path(path: &Path) -> Config {
    load_outcome(path).config
}

#[cfg(test)]
pub(crate) fn load_outcome(path: &Path) -> Loaded {
    load_outcome_with(path, SchemaWrites::Upgrade)
}

fn load_outcome_with(path: &Path, writes: SchemaWrites) -> Loaded {
    match std::fs::read_to_string(path) {
        Ok(text) => match read_tolerant(&text) {
            Ok((mut cfg, mut set_aside)) => {
                if cfg.version > CURRENT_CONFIG_VERSION {
                    eprintln!(
                        "[loof-core] config version {} is newer than supported version {} — file preserved, safe defaults used: {}",
                        cfg.version,
                        CURRENT_CONFIG_VERSION,
                        path.display()
                    );
                    return Loaded::fallback(format!(
                        "configuration version {} is newer than supported version {}",
                        cfg.version, CURRENT_CONFIG_VERSION
                    ));
                }
                eprintln!("[loof-core] config loaded: {}", path.display());
                let read_only = writes.keeps(Some(cfg.version));
                if let Some(reason) = &read_only {
                    eprintln!("[loof-core] gloof.toml is read-only for this process: {reason}");
                }
                // A surface name that is no valid identity is set aside like any other value: the
                // surface takes the name of its type instead of the whole file being dropped.
                for (index, surface) in cfg.surfaces.iter_mut().enumerate() {
                    if surface.name.trim().is_empty() {
                        continue;
                    }
                    if let Err(error) = SurfaceId::new_public(&surface.name) {
                        set_aside.push(format!(
                            "surface[{index}].name (surface \"{}\"): {error}",
                            surface.name
                        ));
                        surface.name.clear();
                    }
                }
                for entry in &set_aside {
                    eprintln!(
                        "[loof-core] gloof.toml: value set aside, its default applies — {entry}"
                    );
                }
                // Catches the global flags that fell under a `[[surface]]` (TOML grammar).
                cfg.hoist_misplaced_flags();
                let normalized_popups = cfg.normalize_legacy_system_menu_popup();
                if normalized_popups > 0 {
                    eprintln!(
                        "[loof-core] {normalized_popups} legacy `system_menu` configuration(s) normalized in memory"
                    );
                }
                if cfg.version < 8 {
                    cfg.migrate_indicator_anchor_v8();
                }
                let migrated_popup_surfaces = cfg.migrate_popup_surface_v9();
                if migrated_popup_surfaces > 0 {
                    eprintln!(
                        "[loof-core] {migrated_popup_surfaces} legacy Popup Surface option(s) normalized in memory"
                    );
                }
                let renamed = cfg.migrate_start_end_v12();
                if renamed > 0 {
                    eprintln!(
                        "[loof-core] {renamed} `left`/`right` option(s) read as `start`/`end` in memory"
                    );
                }
                // Even without a version change, a hand-rewritten `scratchpad` module
                // never reaches the surfaces.
                let removed_scratchpads = cfg.remove_scratchpad_modules_v10();
                if removed_scratchpads > 0 {
                    eprintln!(
                        "[loof-core] {removed_scratchpads} `scratchpad` module(s) removed: the Scratchpad opens from Settings › Theme"
                    );
                }
                // Gloofy's former `open_settings` is read as the left click it stood
                // for. The other options that left the registry stay in memory as the file has
                // them: nothing reads them, `module_designs` still moves `design`, and the next
                // Save of Settings writes the file without them.
                let former_clicks = cfg.migrate_brand_open_settings();
                if former_clicks > 0 {
                    eprintln!(
                        "[loof-core] {former_clicks} `open_settings` of Gloofy read as `left_click` in memory"
                    );
                }
                let effective = match cfg.effective_surfaces() {
                    Ok(surfaces) => surfaces,
                    Err(e) => {
                        eprintln!(
                            "[loof-core] invalid surface identity ({e}) → defaults: {}",
                            path.display()
                        );
                        return Loaded::fallback(format!("invalid surface identity: {e}"));
                    }
                };
                if cfg.surfaces.is_empty() {
                    // Schema v1 → migration: synthesized surfaces, legacy sections removed,
                    // version bumped, old file backed up.
                    let mut migrated = Config {
                        version: CURRENT_CONFIG_VERSION,
                        // User setting: the schema migration carries it over as is.
                        hide_taskbar: cfg.hide_taskbar,
                        developer_mode: false,
                        fullscreen_saving: cfg.fullscreen_saving.clone(),
                        customize_modifier: cfg.customize_modifier.clone(),
                        launcher: cfg.launcher.clone(),
                        bar: None,
                        dock: None,
                        defaults: SurfaceDefaults::default(),
                        surfaces: effective,
                    };
                    migrated.migrate_datetime_v5();
                    migrated.migrate_applications_v6();
                    migrated.migrate_indicator_anchor_v8();
                    migrated.migrate_bar_reserved_v11();
                    migrated.migrate_start_end_v12();
                    let bak = backup_path(path, "toml.bak");
                    if read_only.is_some() || !set_aside.is_empty() {
                        eprintln!(
                            "[loof-core] migration v{CURRENT_CONFIG_VERSION} kept in memory: gloof.toml is not rewritten"
                        );
                    } else if std::fs::copy(path, &bak).is_ok() {
                        write_default(path, &migrated);
                        eprintln!(
                            "[loof-core] config migrated v1 → v{CURRENT_CONFIG_VERSION} ([[surface]] + defaults) — previous file: {}",
                            bak.display()
                        );
                    } else {
                        eprintln!(
                            "[loof-core] migration v{CURRENT_CONFIG_VERSION} not written (.bak copy failed) — v1 read in memory"
                        );
                    }
                    Loaded::from_disk(migrated, set_aside, read_only)
                } else {
                    cfg.surfaces = match cfg.normalized_surfaces() {
                        Ok(surfaces) => surfaces,
                        Err(_) => unreachable!("effective surface validation already succeeded"),
                    };
                    if cfg.version < CURRENT_CONFIG_VERSION {
                        let previous = cfg.version;
                        cfg.migrate_datetime_v5();
                        cfg.migrate_applications_v6();
                        cfg.migrate_indicator_anchor_v8();
                        cfg.migrate_popup_surface_v9();
                        cfg.remove_scratchpad_modules_v10();
                        // The v11 rule reads v10 semantics: replayed on a v11 file it would move
                        // a bar that declares its thickness without a band.
                        if previous < 11 {
                            cfg.migrate_bar_reserved_v11();
                        }
                        // After v6, which moves the former Dock keys into the module.
                        cfg.migrate_start_end_v12();
                        cfg.version = CURRENT_CONFIG_VERSION;
                        let bak = backup_path(path, &format!("toml.v{previous}.bak"));
                        if read_only.is_some() || !set_aside.is_empty() {
                            eprintln!(
                                "[loof-core] migration v{previous} → v{CURRENT_CONFIG_VERSION} kept in memory: gloof.toml is not rewritten"
                            );
                        } else if std::fs::copy(path, &bak).is_ok() {
                            write_default(path, &cfg);
                            eprintln!(
                                "[loof-core] config migrated v{previous} → v{CURRENT_CONFIG_VERSION} (`datetime` + Dock `applications` module + canonical indicator anchor + Popup Surfaces + `scratchpad` module removal + Status bar band only + `height` renamed `thickness`, `start`/`end` zones and positions) — previous file: {}",
                                bak.display()
                            );
                        } else {
                            eprintln!(
                                "[loof-core] migration v{CURRENT_CONFIG_VERSION} not written (backup copy failed) — v{previous} migrated in memory"
                            );
                        }
                    }
                    Loaded::from_disk(cfg, set_aside, read_only)
                }
            }
            Err(e) => {
                eprintln!(
                    "[loof-core] invalid config ({e}) → defaults: {}",
                    path.display()
                );
                Loaded::fallback(format!("invalid configuration: {e}"))
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let cfg = Config::default();
            let read_only = writes.keeps(None);
            match &read_only {
                Some(reason) => eprintln!("[loof-core] defaults kept in memory: {reason}"),
                None => write_default(path, &cfg),
            }
            Loaded::from_disk(cfg, Vec::new(), read_only)
        }
        Err(error) => {
            eprintln!(
                "[loof-core] could not read the config ({error}) → safe defaults: {}",
                path.display()
            );
            Loaded::fallback(format!("configuration unreadable: {error}"))
        }
    }
}

/// Where a migration backs up `path`: `<path>.<extension>`, or, when that backup already exists, a
/// dated sibling. A backup is never overwritten: the older one may be the only copy of the user's
/// configuration.
pub(crate) fn backup_path(path: &Path, extension: &str) -> PathBuf {
    let plain = path.with_extension(extension);
    if !plain.exists() {
        return plain;
    }
    let stem = extension.strip_suffix(".bak").unwrap_or(extension);
    let stamp = utc_stamp(std::time::SystemTime::now());
    let mut dated = path.with_extension(format!("{stem}.{stamp}.bak"));
    let mut n = 1;
    while dated.exists() {
        n += 1;
        dated = path.with_extension(format!("{stem}.{stamp}-{n}.bak"));
    }
    dated
}

/// `YYYYMMDD-HHMMSS` in UTC.
fn utc_stamp(at: std::time::SystemTime) -> String {
    let secs = at
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let (days, rest) = (secs / 86_400, secs % 86_400);
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}{:02}",
        rest / 3_600,
        rest % 3_600 / 60,
        rest % 60
    )
}

/// Writes a file **atomically**: serializes into a neighboring temporary (same folder → same
/// volume) then `rename`s over the target. `std::fs::rename` atomically **replaces** the file
/// (Windows as well as Unix) — a crash in the middle of a write always leaves either the old file
/// intact, or the new one complete, **never a truncated file**. Essential for MIGRATIONS: a
/// half-written `gloof.toml` or state JSON = lost config (release-blocking).
pub(crate) fn write_atomic(path: &Path, contents: &str) -> std::io::Result<()> {
    crate::state_store::write_atomic(path, contents.as_bytes())
}

/// Guarantees that the **reference doc** (`gloof-reference.md`) lives next to `gloof.toml`: copy
/// **embedded in the binary** (the source of truth remains the repo's `docs/loof-reference.md`),
/// written if absent
/// and **rewritten as soon as the content differs** — each update of the binary brings the user doc
/// up to date, with no version number to maintain. Not meant to be edited (any touch-up is
/// overwritten at the next update). `docs/loof-reference.md`, generated from
/// `crates/loof-registry/registry/*.toml`
/// (`Registry::reference_markdown()`), is the sole reference doc for the config as for the
/// Theme from now on. The legacy CSS schema is no longer copied next to the user files
/// `crates/loof-registry/registry/*.toml` is the sole source of
/// the parameters, Settings included. The old `config-schema.toml` and `css-schema.toml`
/// that earlier builds had generated there, and that nothing reads, are deleted.
pub fn ensure_schemas() {
    let Some(dir) = config_path().and_then(|p| p.parent().map(Path::to_path_buf)) else {
        return;
    };
    remove_obsolete_generated_files(&dir);
    let path = dir.join(loof_profile::REFERENCE_FILE);
    let body = loof_reference_text();
    if std::fs::read_to_string(&path).is_ok_and(|cur| cur == body) {
        return; // up to date → intact
    }
    match write_atomic(&path, body) {
        Ok(()) => eprintln!("[loof-core] reference doc written: {}", path.display()),
        Err(e) => eprintln!("[loof-core] could not write {} ({e})", path.display()),
    }
}

/// Generated files that older builds wrote next to `gloof.toml` and that nothing reads any more: the
/// flat config schema and the CSS schema, both replaced by `loof-reference.md`. A file that is
/// already gone is the normal case; any other failure is logged and left alone.
const OBSOLETE_GENERATED_FILES: [&str; 2] = ["config-schema.toml", "css-schema.toml"];

fn remove_obsolete_generated_files(dir: &Path) {
    for name in OBSOLETE_GENERATED_FILES {
        let path = dir.join(name);
        match std::fs::remove_file(&path) {
            Ok(()) => eprintln!(
                "[loof-core] obsolete generated file removed: {}",
                path.display()
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => eprintln!(
                "[loof-core] obsolete generated file {} could not be removed ({error})",
                path.display()
            ),
        }
    }
}

pub fn loof_reference_text() -> &'static str {
    include_str!("../../../docs/loof-reference.md")
}

/// Writes the default config (minimal header: the doc lives in the generated reference).
pub(crate) fn serialize_document(cfg: &Config) -> Result<String, toml::ser::Error> {
    let header = "\
# gloof config — edit then relaunch.
# Docs for EVERY parameter: loof-reference.md (next to this file, kept up to date automatically).
# Theme/appearance parameters: crates/loof-registry/registry/*.toml, edited from Settings.
# NB: global settings (hide_taskbar...) go BEFORE the first [[surface]].

";
    toml::to_string_pretty(cfg).map(|body| format!("{header}{body}"))
}

fn write_default(path: &Path, cfg: &Config) {
    match serialize_document(cfg) {
        Ok(document) => match write_atomic(path, &document) {
            Ok(()) => eprintln!("[loof-core] config written: {}", path.display()),
            Err(e) => eprintln!("[loof-core] could not write the config ({e})"),
        },
        Err(e) => eprintln!("[loof-core] could not serialize the config ({e})"),
    }
}

/// Rewrites `gloof.toml` (with the commented header). Serves the migrations that modify the config
/// on disk (v1→v2, removal of `pinned` to the JSON state).
pub fn save(cfg: &Config) {
    if let Err(error) = save_checked(cfg) {
        eprintln!("[loof-core] could not write the config ({error})");
    }
}

pub fn save_checked(cfg: &Config) -> std::io::Result<()> {
    let path = config_path().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "configuration directory not found",
        )
    })?;
    let document = serialize_document(cfg).map_err(std::io::Error::other)?;
    write_atomic(&path, &document)?;
    eprintln!("[loof-core] config written: {}", path.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bug logged on 2026-07-16: `edge = "left"` placed a dock **at the top, silently**
    /// (binary parsing of the host, no validation in the core). Now: a value outside
    /// `top`/`bottom` → fallback to the **type's default** + detection for the warning;
    /// trim + lowercase normalization (`windows`/`group_pinned` policy).
    #[test]
    fn fullscreen_saving_defaults_to_economy_and_keeps_known_values() {
        let mut cfg = Config::default();
        assert_eq!(cfg.fullscreen_saving(), "economy");
        cfg.fullscreen_saving = Some("standby".into());
        assert_eq!(cfg.fullscreen_saving(), "standby");
        cfg.fullscreen_saving = Some("turbo".into());
        assert_eq!(cfg.fullscreen_saving(), "economy");
        let parsed: Config = toml::from_str("fullscreen_saving = \"normal\"").unwrap();
        assert_eq!(parsed.fullscreen_saving(), "normal");
    }

    /// The key that opens a module's Customize menu is Shift unless the file says Ctrl; an
    /// absent key needs no migration and is never written back.
    #[test]
    fn customize_modifier_defaults_to_shift_and_keeps_known_values() {
        let mut cfg = Config::default();
        assert_eq!(cfg.customize_modifier(), "shift");
        cfg.customize_modifier = Some("ctrl".into());
        assert_eq!(cfg.customize_modifier(), "ctrl");
        cfg.customize_modifier = Some("alt".into());
        assert_eq!(cfg.customize_modifier(), "shift", "Alt is the tray's");
        let parsed: Config = toml::from_str("customize_modifier = \"ctrl\"").unwrap();
        assert_eq!(parsed.customize_modifier(), "ctrl");
        let text = toml::to_string(&Config::default()).unwrap();
        assert!(!text.contains("customize_modifier"), "{text}");
    }

    /// `enabled` of a surface is on the desktop when absent, reads back `false`, and only the
    /// standby is ever written.
    #[test]
    fn a_surface_in_standby_reads_back_and_only_the_standby_is_written() {
        let cfg: Config = toml::from_str(
            r#"
            version = 12
            [[surface]]
            type = "bar"
            name = "main"
            [[surface]]
            type = "dock"
            name = "dock-main"
            enabled = false
            [[surface]]
            type = "dock"
            name = "side"
            enabled = true
            "#,
        )
        .unwrap();
        let enabled: Vec<bool> = cfg.surfaces.iter().map(SurfaceConfig::is_enabled).collect();
        assert_eq!(enabled, [true, false, true]);
        assert_eq!(cfg.surfaces[1].enabled, Some(false));

        let written = serialize_document(&cfg).unwrap();
        assert_eq!(written.matches("enabled").count(), 1, "{written}");
        assert!(written.contains("enabled = false"), "{written}");
        let back: Config = toml::from_str(&written).unwrap();
        let enabled: Vec<bool> = back
            .surfaces
            .iter()
            .map(SurfaceConfig::is_enabled)
            .collect();
        assert_eq!(enabled, [true, false, true]);
        // The surface keeps everything else: the defaults still reach it.
        let effective = back.effective_surfaces().unwrap();
        assert_eq!(effective.len(), 3);
        assert!(!effective[1].is_enabled());
    }

    #[test]
    fn an_unknown_edge_falls_back_to_the_type_default_and_is_flagged() {
        let cfg: Config = toml::from_str(
            r#"
            version = 2
            [[surface]]
            type = "dock"
            name = "dock"
            edge = "sideways"
            [[surface]]
            type = "bar"
            name = "bar"
            edge = "  BOTTOM  "
            [[surface]]
            type = "bar"
            name = "bar-2"
            [[surface]]
            type = "dock"
            name = "dock-left"
            edge = " Left "
            [[surface]]
            type = "bar"
            name = "bar-right"
            edge = "right"
            "#,
        )
        .unwrap();
        let dock = &cfg.surfaces[0];
        assert_eq!(
            dock.edge_or_default(),
            "bottom",
            "fallback = the TYPE default"
        );
        assert!(dock.edge_is_unknown(), "the unknown value is reported");

        // A Dock rests against a side; a Status bar does not yet.
        let lateral = &cfg.surfaces[3];
        assert_eq!(lateral.edge_or_default(), "left");
        assert!(!lateral.edge_is_unknown());
        let bar_right = &cfg.surfaces[4];
        assert_eq!(bar_right.edge_or_default(), "top");
        assert!(bar_right.edge_is_unknown());

        let bar = &cfg.surfaces[1];
        assert_eq!(bar.edge_or_default(), "bottom", "trimmed, in lowercase");
        assert!(!bar.edge_is_unknown());

        let bar2 = &cfg.surfaces[2];
        assert_eq!(bar2.edge_or_default(), "top", "absent = the type default");
        assert!(!bar2.edge_is_unknown(), "absent is not \"unknown\"");
    }

    /// The trap that cost a false "it doesn't work": `hide_taskbar` written **after** a
    /// `[[surface]]` belongs, in TOML, to that table — not to the root. Without the catch-up, serde
    /// silently ignores it and the hiding never starts.
    #[test]
    fn hide_taskbar_after_a_surface_table_is_hoisted_to_the_root() {
        let mut cfg: Config = toml::from_str(
            r#"
            version = 2
            [[surface]]
            type = "bar"
            name = "bar"
            [[surface]]
            type = "dock"
            name = "dock"
            hide_taskbar = true
            "#,
        )
        .expect("parse");

        // As is, the flag is lost for the root and lodged in the last surface.
        assert!(!cfg.hide_taskbar);
        assert_eq!(cfg.surfaces.last().unwrap().hide_taskbar, Some(true));

        cfg.hoist_misplaced_flags();

        assert!(cfg.hide_taskbar, "the flag must be hoisted to the root");
        assert!(
            cfg.surfaces.iter().all(|s| s.hide_taskbar.is_none()),
            "and removed from the surfaces"
        );
    }

    /// Well placed (before any table), the flag reads normally — and the catch-up is inert.
    #[test]
    fn hide_taskbar_at_the_root_is_read_and_hoisting_is_a_noop() {
        let mut cfg: Config = toml::from_str(
            r#"
            version = 2
            hide_taskbar = true
            [[surface]]
            type = "dock"
            name = "dock"
            "#,
        )
        .expect("parse");
        assert!(cfg.hide_taskbar);
        cfg.hoist_misplaced_flags();
        assert!(cfg.hide_taskbar);
    }

    /// Absent, empty or blank → `primary`: a surface always has a target screen.
    #[test]
    fn monitor_defaults_to_primary_when_absent_or_blank() {
        let mut s = SurfaceConfig::from_bar(&BarConfig::default());
        assert_eq!(s.monitor_or_default(), "primary");
        s.monitor = Some("  ".into());
        assert_eq!(s.monitor_or_default(), "primary");
        s.monitor = Some("\\\\.\\DISPLAY2".into());
        assert_eq!(s.monitor_or_default(), "\\\\.\\DISPLAY2");
    }

    /// A device name reads as is — and **survives a disk round trip**. The trap: in TOML a basic
    /// string treats `\D` as an invalid escape (parse error), hence the literal form
    /// `'\\.\DISPLAY2'` documented in the header; the rewrite, for its part, must re-escape.
    #[test]
    fn monitor_device_name_survives_a_toml_round_trip() {
        let cfg: Config = toml::from_str(
            r#"
            version = 2
            [[surface]]
            type = "bar"
            name = "bar-right"
            monitor = '\\.\DISPLAY2'
            "#,
        )
        .expect("a literal string carries backslashes unescaped");
        assert_eq!(cfg.surfaces[0].monitor_or_default(), r"\\.\DISPLAY2");

        let text = toml::to_string_pretty(&cfg).expect("serialization");
        let back: Config = toml::from_str(&text).expect("re-reading what we write");
        assert_eq!(back.surfaces[0].monitor_or_default(), r"\\.\DISPLAY2");
    }

    #[test]
    fn physical_monitor_identity_survives_a_toml_round_trip() {
        let cfg: Config = toml::from_str(
            r#"
            version = 2
            [[surface]]
            type = "bar"
            name = "bar-main"
            monitor = "edid:LEN:68C7:UTP03B6C"
            "#,
        )
        .expect("parse physical monitor target");
        assert_eq!(
            cfg.surfaces[0].monitor_or_default(),
            "edid:LEN:68C7:UTP03B6C"
        );

        let text = toml::to_string_pretty(&cfg).expect("serialize");
        let back: Config = toml::from_str(&text).expect("parse serialized config");
        assert_eq!(
            back.surfaces[0].monitor_or_default(),
            "edid:LEN:68C7:UTP03B6C"
        );
    }

    /// `windows`: `all` by default, `this_monitor` recognized, unknown value reported
    /// then brought back to the default — a misspelled setting must never cost the shell.
    #[test]
    fn windows_scope_defaults_to_all_and_survives_a_typo() {
        let mut d = SurfaceConfig::from_dock(&DockConfig::default());
        assert_eq!(d.windows_or_default(), "all");
        assert!(!d.windows_is_unknown());
        assert!(!d.only_this_monitor());

        d.windows = Some("  This_Monitor ".into());
        assert_eq!(d.windows_or_default(), "this_monitor");
        assert!(!d.windows_is_unknown());
        assert!(d.only_this_monitor());

        d.windows = Some("this-monitor".into()); // dash, not underscore
        assert_eq!(d.windows_or_default(), "all");
        assert!(d.windows_is_unknown(), "the typo must be reportable");
        assert!(!d.only_this_monitor());
    }

    #[test]
    fn active_window_is_monitor_exclusive_by_default_and_honors_module_defaults() {
        let enabled: Config = toml::from_str(
            r#"
            version = 6
            [[surface]]
            type = "bar"
            name = "top"
            center = ["active_window"]
            "#,
        )
        .unwrap();
        assert!(enabled.effective_surfaces().unwrap()[0].active_window_monitor_exclusive());

        let disabled: Config = toml::from_str(
            r#"
            version = 6
            [defaults.modules.active_window]
            monitor_exclusive = false

            [[surface]]
            type = "bar"
            name = "top"
            center = ["active_window"]
            "#,
        )
        .unwrap();
        assert!(!disabled.effective_surfaces().unwrap()[0].active_window_monitor_exclusive());
    }

    /// `windows` also drives the Applications Module of a bar; its local default avoids
    /// duplicating the windows of the other screens, but `all` remains explicitly available.
    #[test]
    fn windows_scope_is_honored_on_a_bar() {
        let mut b = SurfaceConfig::from_bar(&BarConfig::default());
        assert!(b.only_this_monitor());
        b.windows = Some("all".into());
        assert!(!b.only_this_monitor());
    }

    /// The scopes a declaration applied without a restart sets again: a Dock limited to its
    /// screen is filtered by the core, a Bar's Active window scopes itself.
    #[test]
    fn window_scopes_list_the_surfaces_limited_to_their_screen() {
        let config: Config = toml::from_str(
            r#"
            version = 6
            [[surface]]
            type = "dock"
            name = "left"
            monitor = "primary"
            center = [{ type = "applications", windows = "this_monitor" }]
            [[surface]]
            type = "dock"
            name = "every"
            center = [{ type = "applications", windows = "all" }]
            [[surface]]
            type = "bar"
            name = "top"
            center = [{ type = "active_window", monitor_exclusive = true }]
            "#,
        )
        .unwrap();
        let scopes = window_scopes(&config.effective_surfaces().unwrap());
        assert_eq!(
            scopes,
            [
                ("left".to_owned(), "primary".to_owned(), true),
                ("top".to_owned(), "primary".to_owned(), false),
            ]
        );
    }

    /// A launcher (`show = "pinned"`) sees the windows of every screen, even with a scope kept
    /// from before.
    #[test]
    fn a_launcher_ignores_the_windows_scope() {
        let surfaces = |show: &str| {
            let config: Config = toml::from_str(&format!(
                r#"
                version = 6
                [[surface]]
                type = "dock"
                name = "left"
                center = [{{ type = "applications", show = "{show}", windows = "this_monitor" }}]
                "#
            ))
            .unwrap();
            config.effective_surfaces().unwrap()[0].only_this_monitor()
        };
        assert!(surfaces("all"));
        assert!(!surfaces("pinned"));
    }

    /// A surface must **never** rewrite `hide_taskbar`: otherwise the migration rewrite
    /// would recreate the trap that has just been defused.
    #[test]
    fn hide_taskbar_is_never_serialized_under_a_surface() {
        let mut s = SurfaceConfig::from_dock(&DockConfig::default());
        s.hide_taskbar = Some(true);
        let cfg = Config {
            version: CURRENT_CONFIG_VERSION,
            hide_taskbar: true,
            developer_mode: false,
            fullscreen_saving: None,
            customize_modifier: None,
            launcher: LauncherConfig::default(),
            bar: None,
            dock: None,
            defaults: SurfaceDefaults::default(),
            surfaces: vec![s],
        };
        let text = toml::to_string(&cfg).expect("serialize");
        // A single occurrence: the root's.
        assert_eq!(text.matches("hide_taskbar").count(), 1, "{text}");
    }

    #[test]
    fn the_launcher_table_is_optional_and_written_only_when_it_differs() {
        // Off by default, no shortcut, nothing written back for a document that never set it.
        let cfg: Config = toml::from_str("").expect("parse");
        assert!(cfg.launcher.is_default() && !cfg.launcher.enabled);
        assert_eq!(cfg.launcher.effective_width(), 560);
        assert!(
            !toml::to_string(&cfg)
                .expect("serialize")
                .contains("launcher")
        );
        // A partial table keeps the defaults of the other keys, and round-trips.
        let cfg: Config = toml::from_str(
            "[launcher]
enabled = true
shortcut = \"Ctrl+Alt+Space\"
width = 640
",
        )
        .expect("parse");
        assert!(cfg.launcher.enabled);
        assert_eq!(cfg.launcher.shortcut, "Ctrl+Alt+Space");
        assert_eq!(cfg.launcher.effective_width(), 640);
        assert_eq!(cfg.launcher.presentation, "flyout");
        assert_eq!(cfg.launcher.fullscreen, "ignore");
        let text = toml::to_string(&cfg).expect("serialize");
        let again: Config = toml::from_str(&text).expect("reparse");
        assert_eq!(again.launcher, cfg.launcher);
    }

    #[test]
    fn retired_developer_mode_is_read_then_dropped_on_rewrite() {
        let enabled: Config = toml::from_str("developer_mode = true").expect("parse");
        let text = toml::to_string(&enabled).expect("serialize");
        assert!(!text.contains("developer_mode"), "{text}");
    }

    /// `group_pinned` is normalized, case-insensitive, and **never makes** startup
    /// **fail**: an unknown value falls back to the default (robust loading).
    #[test]
    fn group_pinned_is_normalised_and_never_fatal() {
        let mut s = SurfaceConfig::from_dock(&DockConfig::default());
        assert_eq!(s.group_pinned_or_default(), "ungrouped"); // absent → default
        assert!(!s.group_pinned_is_unknown());

        for (raw, expected) in [
            ("start", "start"),
            (" END ", "end"),
            // Their names up to v11.
            ("left", "start"),
            (" RIGHT ", "end"),
            ("Ungrouped", "ungrouped"),
        ] {
            s.group_pinned = Some(raw.into());
            assert_eq!(s.group_pinned_or_default(), expected, "raw value: {raw:?}");
            assert!(!s.group_pinned_is_unknown());
        }

        s.group_pinned = Some("centre".into()); // typo
        assert_eq!(s.group_pinned_or_default(), "ungrouped");
        assert!(s.group_pinned_is_unknown(), "must be reported to the user");
    }

    #[test]
    fn the_removed_fullscreen_option_is_read_then_dropped() {
        let cfg: Config = toml::from_str(
            r#"
            version = 9

            [defaults.dock]
            respect_fullscreen = false

            [[surface]]
            type = "dock"
            name = "dock"
            respect_fullscreen = false
            "#,
        )
        .expect("parse removed option");
        let serialized = toml::to_string_pretty(&cfg).expect("serialize");
        assert!(!serialized.contains("respect_fullscreen"));
        assert!(
            !serialized.contains("[defaults.dock]"),
            "no empty table left"
        );
    }

    /// Both declaration forms (short and detailed with options) parse — validates the
    /// `serde(untagged)` + `flatten` combo on TOML (via a legacy v1 config).
    #[test]
    fn module_decl_parses_short_and_detailed() {
        let cfg: Config = toml::from_str(
            r#"
            [bar]
            left = ["brand", { type = "clock", format = "12h", seconds = false }]
            "#,
        )
        .unwrap();
        let bar = cfg.bar.as_ref().unwrap();
        assert_eq!(bar.left[0], ModuleDecl::Simple("brand".into()));
        match &bar.left[1] {
            ModuleDecl::Detailed { kind, options } => {
                assert_eq!(kind, "clock");
                assert_eq!(options.get("format").and_then(|v| v.as_str()), Some("12h"));
                assert_eq!(
                    options.get("seconds").and_then(|v| v.as_bool()),
                    Some(false)
                );
            }
            other => panic!("expected Detailed, got {other:?}"),
        }
    }

    #[test]
    fn system_menu_preserves_popup_and_action_options_for_the_ui_host() {
        let cfg: Config = toml::from_str(
            r#"
            [bar]
            left = [{ type = "system_menu", mode = "fullscreen", material = "acrylic", actions = ["lock", "restart"], confirm = ["restart"], labels = { restart = "Restart" }, descriptions = { restart = "Restarts Windows" } }]
            "#,
        )
        .unwrap();
        let ModuleDecl::Detailed { kind, options } = &cfg.bar.as_ref().unwrap().left[0] else {
            panic!("expected detailed system_menu module");
        };
        assert_eq!(kind, "system_menu");
        assert_eq!(options["mode"], serde_json::json!("fullscreen"));
        assert_eq!(options["material"], serde_json::json!("acrylic"));
        assert_eq!(options["actions"], serde_json::json!(["lock", "restart"]));
        assert_eq!(options["confirm"], serde_json::json!(["restart"]));
        assert_eq!(
            options["labels"],
            serde_json::json!({ "restart": "Restart" })
        );
        assert_eq!(
            options["descriptions"],
            serde_json::json!({ "restart": "Restarts Windows" })
        );
    }

    #[test]
    fn nested_system_menu_popup_options_are_canonicalized_without_hiding_unknown_keys() {
        let mut cfg: Config = toml::from_str(
            r#"
            version = 6

            [defaults.modules.system_menu.popup]
            mode = "menu"
            placement = "center"

            [[surface]]
            type = "bar"
            name = "bar"

            [[surface.start]]
            type = "system_menu"
            mode = "fullscreen"

            [surface.start.popup]
            mode = "panel"
            placement = "auto"

            [[surface.end]]
            type = "system_menu"

            [surface.end.popup]
            typo = true
            "#,
        )
        .unwrap();

        assert_eq!(cfg.normalize_legacy_system_menu_popup(), 2);
        let defaults = &cfg.defaults.modules[SYSTEM_MENU_MODULE];
        assert_eq!(defaults["popup_surface"], json!("flyout"));
        assert_eq!(defaults["alignment"], json!("center"));
        assert!(!defaults.contains_key("popup"));

        let left = cfg.surfaces[0].start[0].options().unwrap();
        assert_eq!(left["popup_surface"], json!("overlay"), "flat options win");
        assert!(!left.contains_key("popup"));
        assert!(
            cfg.surfaces[0].end[0]
                .options()
                .unwrap()
                .contains_key("popup"),
            "an unknown nested key must remain visible to strict validation"
        );
    }

    #[test]
    fn notifications_preserves_panel_options_for_the_ui_host() {
        let cfg: Config = toml::from_str(
            r#"
            [bar]
            right = [{ type = "notifications", width = 520, height = 840, material = "opaque" }]
            "#,
        )
        .unwrap();
        let ModuleDecl::Detailed { kind, options } = &cfg.bar.as_ref().unwrap().right[0] else {
            panic!("expected detailed notifications module");
        };
        assert_eq!(kind, "notifications");
        assert_eq!(options["width"], serde_json::json!(520));
        assert_eq!(options["height"], serde_json::json!(840));
        assert_eq!(options["material"], serde_json::json!("opaque"));
    }

    #[test]
    fn deprecated_notification_material_is_removed_without_touching_system_menu() {
        let mut cfg: Config = toml::from_str(
            r#"
            [defaults.modules.notifications]
            material = "acrylic"

            [[surface]]
            type = "bar"
            name = "bar-main"
            right = [
              { type = "notifications", material = "acrylic" },
              { type = "system_menu", material = "acrylic" },
            ]
            "#,
        )
        .unwrap();

        assert!(cfg.remove_deprecated_notification_material());
        assert!(!cfg.remove_deprecated_notification_material());
        assert!(!cfg.defaults.modules.contains_key("notifications"));
        assert_eq!(
            cfg.surfaces[0].end[0],
            ModuleDecl::Simple("notifications".to_owned())
        );
        assert_eq!(
            cfg.surfaces[0].end[1].options().unwrap()["material"],
            serde_json::json!("acrylic"),
            "the compatibility rule is scoped to Notifications"
        );
    }

    /// Legacy v1 config without `[dock]` → effective surfaces = bar + dock with the type defaults
    /// (floating, bottom, 110/64). A minimal v1 config stays fully valid.
    #[test]
    fn legacy_v1_synthesizes_bar_and_dock() {
        let cfg: Config = toml::from_str("[bar]\nheight = 40\n").unwrap();
        let surfaces = cfg.effective_surfaces().unwrap();
        assert_eq!(surfaces.len(), 2);
        let bar = &surfaces[0];
        assert_eq!(bar.kind, SurfaceKind::Bar);
        assert_eq!(bar.name, "bar");
        assert_eq!(bar.thickness_or_default(), 40.0);
        assert!(bar.reserves_space_or_default()); // a bar always reserves
        let dock = &surfaces[1];
        assert_eq!(dock.kind, SurfaceKind::Dock);
        assert_eq!(dock.name, "dock");
        assert_eq!(dock.edge_or_default(), "bottom");
        assert_eq!(dock.thickness_or_default(), 110.0);
        assert_eq!(dock.reserved_or_default(), 64.0);
        assert!(!dock.reserves_space_or_default());
        assert!(dock.preview_or_default()); // hover preview enabled by default on the dock
        // A list without thumbnails by default.
        assert_eq!(dock.preview_layout_or_default(), "list");
        assert!(!dock.preview_thumbnails_or_default());
    }

    /// An explicit legacy `[dock]` is carried over into the synthesized surface (reserving
    /// included).
    #[test]
    fn legacy_dock_carries_over() {
        let cfg: Config = toml::from_str(
            r#"
            [dock]
            edge = "top"
            height = 90
            reserved = 50
            reserves_space = true
            "#,
        )
        .unwrap();
        let surfaces = cfg.effective_surfaces().unwrap();
        let dock = surfaces
            .iter()
            .find(|s| s.kind == SurfaceKind::Dock)
            .unwrap();
        assert_eq!(dock.edge_or_default(), "top");
        assert_eq!(dock.thickness_or_default(), 90.0);
        assert_eq!(dock.reserved_or_default(), 50.0);
        assert!(dock.reserves_space_or_default());
    }

    /// Schema v2: several surfaces declared as `[[surface]]`, free types and names, type
    /// defaults for the absent settings.
    #[test]
    fn v2_multiple_surfaces_parse() {
        let cfg: Config = toml::from_str(
            r#"
            version = 2
            [[surface]]
            type = "bar"
            name = "bar-top"
            reserved = 34
            center = ["clock"]

            [[surface]]
            type = "dock"
            name = "dock-principal"
            reserves_space = true

            [[surface]]
            type = "dock"
            name = "dock-secondary"
            edge = "top"
            "#,
        )
        .unwrap();
        let surfaces = cfg.effective_surfaces().unwrap();
        assert_eq!(surfaces.len(), 3);
        assert_eq!(surfaces[0].kind, SurfaceKind::Bar);
        assert_eq!(surfaces[0].name, "bar-top");
        assert_eq!(surfaces[0].thickness_or_default(), 34.0);
        assert_eq!(surfaces[1].kind, SurfaceKind::Dock);
        assert!(surfaces[1].reserves_space_or_default());
        assert_eq!(surfaces[2].edge_or_default(), "top");
        assert_eq!(surfaces[2].thickness_or_default(), 110.0); // type default
    }

    /// Names are normalized: empty → type name; duplicates → suffixes (the identity must be
    /// unique, it routes the IPC and the CSS).
    #[test]
    fn v2_names_normalized_and_deduped() {
        let cfg: Config = toml::from_str(
            r#"
            [[surface]]
            type = "bar"

            [[surface]]
            type = "bar"
            name = "bar"

            [[surface]]
            type = "dock"
            name = "bar"
            "#,
        )
        .unwrap();
        let names: Vec<String> = cfg
            .effective_surfaces()
            .unwrap()
            .iter()
            .map(|s| s.name.clone())
            .collect();
        assert_eq!(names, vec!["bar", "bar-2", "bar-3"]);
    }

    #[test]
    fn surface_names_are_canonicalized_before_case_insensitive_deduplication() {
        let cfg: Config = toml::from_str(
            r#"
            [[surface]]
            type = "dock"
            name = " Dock-LEFT "

            [[surface]]
            type = "dock"
            name = "dock-left"
            "#,
        )
        .unwrap();
        let names: Vec<_> = cfg
            .effective_surfaces()
            .unwrap()
            .into_iter()
            .map(|surface| surface.name)
            .collect();
        assert_eq!(names, ["dock-left", "dock-left-2"]);
    }

    #[test]
    fn unsafe_surface_names_are_rejected_instead_of_reaching_paths() {
        for name in ["../dock", "a/b", "con", "__loof_internal_popup__", "café"] {
            let cfg: Config =
                toml::from_str(&format!("[[surface]]\ntype = \"dock\"\nname = {name:?}\n"))
                    .unwrap();
            assert!(cfg.effective_surfaces().is_err(), "{name}");
        }
    }

    /// The DEFAULT config is at the current version: two surfaces (bar + dock), and it
    /// serializes/reparses as TOML (guarantees the migration and the writing of the default).
    #[test]
    fn default_is_current_and_roundtrips() {
        let cfg = Config::default();
        assert_eq!(cfg.version, CURRENT_CONFIG_VERSION);
        assert!(
            cfg.hide_taskbar,
            "a fresh install must replace the native taskbar"
        );
        assert!(cfg.bar.is_none() && cfg.dock.is_none());
        assert_eq!(cfg.surfaces.len(), 2);
        let text = toml::to_string_pretty(&cfg).expect("TOML serialization");
        let back: Config = toml::from_str(&text).expect("re-parse");
        let surfaces = back.effective_surfaces().unwrap();
        assert_eq!(surfaces.len(), 2);
        assert_eq!(surfaces[0].kind, SurfaceKind::Bar);
        assert_eq!(surfaces[1].kind, SurfaceKind::Dock);
        assert_eq!(surfaces[0].thickness_or_default(), 44.0);
        assert_eq!(surfaces[1].center[0].kind(), APPLICATIONS_MODULE);
        assert!(surfaces[1].applications_module().is_some());

        let existing_without_flag: Config = toml::from_str("version = 8").expect("parse");
        assert!(
            !existing_without_flag.hide_taskbar,
            "an existing document without the flag keeps the historical opt-in behavior"
        );
        assert!(
            !Config::safe_defaults().hide_taskbar,
            "error recovery must keep the native taskbar visible"
        );
    }

    #[test]
    fn fresh_install_writes_taskbar_replacement_as_the_factory_default() {
        let dir = std::env::temp_dir().join(format!(
            "loof-fresh-config-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("gloof.toml");

        let loaded = load_path(&path);
        assert!(loaded.hide_taskbar);

        let written: Config =
            toml::from_str(&std::fs::read_to_string(&path).unwrap()).expect("parse factory config");
        assert!(written.hide_taskbar);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_dock_stays_above_windows_unless_it_says_otherwise_and_auto_hide_wins() {
        let cfg: Config = toml::from_str(
            r#"
            version = 6

            [defaults.dock]
            on_top = false

            [[surface]]
            type = "bar"
            name = "bar"

            [[surface]]
            type = "dock"
            name = "under"
            reserves_space = true

            [[surface]]
            type = "dock"
            name = "above"
            on_top = true

            [[surface]]
            type = "dock"
            name = "hiding"
            reserves_space = true
            auto_hide = true
            "#,
        )
        .expect("parse on_top");
        let surfaces = cfg.effective_surfaces().expect("effective surfaces");
        assert!(surfaces[0].on_top_or_default(), "a Bar always stays above");
        // The type's default puts it under the windows; it still reserves its strip.
        assert!(!surfaces[1].on_top_or_default());
        assert!(surfaces[1].reserves_space_or_default());
        assert_eq!(surface_payload(&surfaces[1])["on_top"], false);
        assert!(surfaces[2].on_top_or_default(), "its own value wins");
        // Auto-hide wins: no reservation, above the windows, whatever the other two say.
        assert!(surfaces[3].auto_hide_effective());
        assert!(!surfaces[3].reserves_space_or_default());
        assert!(surfaces[3].on_top_or_default());
        assert_eq!(surface_payload(&surfaces[3])["reserves_space"], false);
        assert_eq!(
            surface_payload(&surfaces[3])["reservation"]["reserves_space"],
            false
        );
        assert!(
            cfg.surfaces[1].on_top.is_none(),
            "defaults are not materialized"
        );
    }

    #[test]
    fn type_defaults_apply_only_to_missing_surface_values() {
        let cfg: Config = toml::from_str(
            r#"
            version = 6

            [defaults.bar]
            edge = "bottom"
            height = 38

            [defaults.dock]
            height = 96
            reserved = 52
            reserves_space = false
            respect_fullscreen = false
            auto_hide = true
            auto_hide_delay = 900
            auto_hide_wake = 6
            auto_hide_wake_delay = 80

            [defaults.modules.applications]
            windows = "this_monitor"
            preview = false
            preview_layout = "grid"
            group_pinned = "left"

            [[surface]]
            type = "bar"
            name = "bar"
            height = 41

            [[surface]]
            type = "dock"
            name = "dock"
            auto_hide_delay = 300
            center = [{ type = "applications", preview = true }]
            "#,
        )
        .expect("parse v6 defaults");

        let surfaces = cfg.effective_surfaces().expect("effective surfaces");
        assert_eq!(surfaces[0].edge_or_default(), "bottom");
        assert_eq!(surfaces[0].thickness_or_default(), 41.0, "explicit wins");
        assert_eq!(surfaces[1].thickness_or_default(), 96.0);
        assert_eq!(surfaces[1].reserved_or_default(), 52.0);
        assert!(!surfaces[1].reserves_space_or_default());
        assert_eq!(surfaces[1].windows_or_default(), "this_monitor");
        assert!(surfaces[1].preview_or_default(), "explicit wins");
        assert_eq!(surfaces[1].preview_layout_or_default(), "grid");
        assert_eq!(surfaces[1].group_pinned_or_default(), "start");
        assert!(surfaces[1].auto_hide_effective());
        assert_eq!(
            surfaces[1].auto_hide_delay_or_default(),
            300,
            "explicit wins"
        );
        assert_eq!(surfaces[1].auto_hide_wake_or_default(), 6);
        assert_eq!(surfaces[1].auto_hide_wake_delay_or_default(), 80);

        assert!(cfg.surfaces[0].edge.is_none(), "inheritance stays semantic");
        assert!(
            cfg.surfaces[1].thickness.is_none(),
            "defaults are not materialized"
        );
        assert!(
            cfg.surfaces[1].auto_hide.is_none(),
            "behaviour defaults stay semantic"
        );
        let serialized = toml::to_string_pretty(&cfg).expect("serialize v6 defaults");
        assert!(serialized.contains("[defaults.bar]"));
        assert!(serialized.contains("[defaults.dock]"));
        assert!(serialized.contains("[defaults.modules.applications]"));
    }

    #[test]
    fn the_collapsed_hint_defaults_to_a_handle_as_long_as_the_dock() {
        let cfg: Config = toml::from_str(
            r#"
            version = 6

            [defaults.dock]
            auto_hide = true
            collapsed_hint_width = "fixed"

            [[surface]]
            type = "dock"
            name = "dock"

            [[surface]]
            type = "dock"
            name = "quiet"
            collapsed_hint = " None "

            [[surface]]
            type = "dock"
            name = "odd"
            collapsed_hint = "line"
            collapsed_hint_width = "wide"
            collapsed_hint_fixed_width = 5
            "#,
        )
        .expect("parse collapsed hint");
        let surfaces = cfg.effective_surfaces().expect("effective surfaces");
        // Inherited from `[defaults.dock]`, and the registry defaults where nothing is written.
        assert_eq!(surfaces[0].collapsed_hint_or_default(), "handle");
        assert_eq!(surfaces[0].collapsed_hint_width_or_default(), "fixed");
        assert_eq!(surfaces[0].collapsed_hint_fixed_width_or_default(), 36);
        // An explicit value wins, normalized like the other enums.
        assert_eq!(surfaces[1].collapsed_hint_or_default(), "none");
        assert!(!surfaces[1].collapsed_hint_is_unknown());
        // An unknown value reads as the default and is announced; the fixed width stays in bounds.
        assert_eq!(surfaces[2].collapsed_hint_or_default(), "handle");
        assert!(surfaces[2].collapsed_hint_is_unknown());
        assert_eq!(surfaces[2].collapsed_hint_width_or_default(), "dock");
        assert!(surfaces[2].collapsed_hint_width_is_unknown());
        assert_eq!(surfaces[2].collapsed_hint_fixed_width_or_default(), 8);
        // Nothing is written back unless the user chose it.
        assert!(cfg.surfaces[0].collapsed_hint.is_none());
        let serialized = toml::to_string_pretty(&cfg).expect("serialize");
        assert!(serialized.contains("collapsed_hint_width = \"fixed\""));
    }

    #[test]
    fn only_a_bar_that_lists_applications_keeps_pinned_applications() {
        let cfg: Config = toml::from_str(
            r#"
            [[surface]]
            type = "bar"
            name = "plain"
            left = [{ type = "clock" }]

            [[surface]]
            type = "bar"
            name = "tasks"
            right = ["systray", { type = "applications", show = "pinned" }]

            [[surface]]
            type = "bar"
            name = "short"
            center = ["applications"]

            [[surface]]
            type = "bar"
            name = "twice"
            left = [{ type = "applications" }]
            right = [{ type = "applications", windows = "all" }]
            "#,
        )
        .expect("parse bars");
        let surfaces = cfg.effective_surfaces().expect("effective surfaces");
        let holds = |name: &str| {
            surfaces
                .iter()
                .find(|surface| surface.name == name)
                .expect(name)
                .holds_applications_module()
        };
        assert!(!holds("plain"));
        assert!(holds("tasks"));
        assert!(holds("short"), "the short form is a Module too");
        assert!(holds("twice"), "several occurrences share one state");
    }

    #[test]
    fn v11_keeps_each_bar_window_and_band() {
        // v10: window = `height` (Defaults, otherwise 44); band = `reserved`, otherwise the height.
        // v11: without `height`, the Bar fills its band; each Bar keeps its two values.
        let mut cfg: Config = toml::from_str(
            r#"
            version = 10

            [defaults.bar]
            height = 36

            [[surface]]
            type = "bar"
            name = "main"
            height = 14
            reserved = 50

            [[surface]]
            type = "bar"
            name = "second"
            height = 30

            [[surface]]
            type = "bar"
            name = "third"

            [[surface]]
            type = "dock"
            name = "dock"
            height = 100
            "#,
        )
        .expect("parse v10 bars");
        let before: Vec<(f32, f32)> = vec![(14., 50.), (30., 30.), (36., 36.)];
        cfg.migrate_bar_reserved_v11();
        assert_eq!(
            cfg.defaults.bar.reserved,
            Some(36.0),
            "the default is written"
        );
        let effective = cfg.effective_surfaces().unwrap();
        let after: Vec<(f32, f32)> = effective[..3]
            .iter()
            .map(|bar| (bar.thickness_or_default(), bar.reserved_or_default()))
            .collect();
        assert_eq!(after, before);
        assert_eq!(
            cfg.surfaces[2].thickness, None,
            "nothing written when inheritance is enough"
        );
        assert_eq!(cfg.surfaces[2].reserved, None);
        assert_eq!(
            cfg.surfaces[3].thickness,
            Some(100.0),
            "the Dock does not change"
        );
        assert_eq!(surface_payload(&effective[0])["thickness"], 14.0);
        assert_eq!(surface_payload(&effective[0])["reserved"], 50.0);

        // A band from the Defaults took precedence over a Bar's own height.
        let mut cfg: Config = toml::from_str(
            r#"
            version = 10

            [defaults.bar]
            reserved = 30

            [[surface]]
            type = "bar"
            name = "main"
            height = 60
            "#,
        )
        .unwrap();
        cfg.migrate_bar_reserved_v11();
        let bar = &cfg.effective_surfaces().unwrap()[0];
        assert_eq!(
            (bar.thickness_or_default(), bar.reserved_or_default()),
            (60., 30.)
        );
    }

    #[test]
    fn a_bar_without_band_floats_at_its_height() {
        let cfg: Config = toml::from_str(
            r#"
            version = 11

            [[surface]]
            type = "bar"
            name = "floating"
            reserved = 0
            "#,
        )
        .unwrap();
        let bar = &cfg.effective_surfaces().unwrap()[0];
        assert!(!bar.reserves_space_or_default());
        assert_eq!(bar.thickness_or_default(), 44.0, "the default thickness");
    }

    #[test]
    fn a_v10_file_is_rewritten_without_ghost_keys() {
        let dir = std::env::temp_dir().join(format!(
            "loof-v11-bar-reserved-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("gloof.toml");
        std::fs::write(
            &path,
            "version = 10\nghost_key = 1\n\n[defaults.bar]\nheight = 36\n\n[[surface]]\ntype = \"bar\"\nname = \"main\"\nheight = 14\nreserved = 50\n",
        )
        .unwrap();
        let loaded = load_path(&path);
        assert_eq!(loaded.version, CURRENT_CONFIG_VERSION);
        let written = std::fs::read_to_string(&path).unwrap();
        assert!(!written.contains("ghost_key"), "{written}");
        assert!(written.contains("reserved = 36.0"), "{written}");
        assert!(written.contains("reserved = 50.0"), "{written}");
        assert!(written.contains("thickness = 14.0"), "{written}");
        assert!(!written.contains("height"), "{written}");
        assert!(path.with_extension("toml.v10.bak").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// v12: zones and positions read from the start of a surface to its end. `left` and
    /// `right` zones, `chevron_side` and the `group_pinned` values are rewritten under their new
    /// names, in the same order.
    #[test]
    fn a_v11_file_is_rewritten_with_start_and_end() {
        let dir = std::env::temp_dir().join(format!(
            "loof-v12-start-end-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("gloof.toml");
        let source = r#"version = 11

[defaults.modules.systray]
chevron_side = "left"

[[surface]]
type = "bar"
name = "main"
left = ["start"]
right = [{ type = "systray", chevron_side = "right" }, "datetime"]

[[surface]]
type = "dock"
name = "dock"
center = [{ type = "applications", group_pinned = "right" }]
"#;
        std::fs::write(&path, source).unwrap();
        let loaded = load_path(&path);
        assert_eq!(loaded.version, CURRENT_CONFIG_VERSION);
        let bar = &loaded.surfaces[0];
        assert_eq!(bar.start[0].kind(), "start");
        assert_eq!(bar.end[0].options().unwrap()["chevron_position"], "end");
        assert_eq!(bar.end[1].kind(), "datetime");
        assert_eq!(
            loaded.defaults.modules["systray"]["chevron_position"],
            "start"
        );
        assert_eq!(loaded.surfaces[1].group_pinned_or_default(), "end");
        let written = std::fs::read_to_string(&path).unwrap();
        for gone in ["chevron_side", "left", "right"] {
            assert!(!written.contains(gone), "{gone}: {written}");
        }
        for kept in [
            "start = [",
            "end = [",
            "chevron_position = \"end\"",
            "group_pinned = \"end\"",
        ] {
            assert!(written.contains(kept), "{kept}: {written}");
        }
        assert_eq!(
            std::fs::read_to_string(path.with_extension("toml.v11.bak")).unwrap(),
            source
        );
        // A hand-written former name still reaches the surfaces of a current file.
        let current: Config = toml::from_str(
            "version = 12
[[surface]]
type = \"bar\"
name = \"b\"
right = [{ type = \"systray\", chevron_side = \"right\" }]
",
        )
        .unwrap();
        let mut current = current;
        assert_eq!(current.migrate_start_end_v12(), 1);
        assert_eq!(
            current.surfaces[0].end[0].options().unwrap()["chevron_position"],
            "end"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// v12: `height` is read as `thickness` and written back under that name. No value
    /// moves: a v11 bar that declares its thickness without a band keeps the product band.
    #[test]
    fn a_v11_file_is_rewritten_with_thickness_and_keeps_every_value() {
        let dir = std::env::temp_dir().join(format!(
            "loof-v12-thickness-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("gloof.toml");
        let source = "version = 11\n\n[defaults.bar]\nheight = 30\n\n[defaults.dock]\nheight = 96\n\n[[surface]]\ntype = \"bar\"\nname = \"main\"\n\n[[surface]]\ntype = \"dock\"\nname = \"side\"\nedge = \"left\"\nheight = 120\n";
        std::fs::write(&path, source).unwrap();
        let loaded = load_path(&path);
        assert_eq!(loaded.version, CURRENT_CONFIG_VERSION);
        let surfaces = loaded.effective_surfaces().unwrap();
        assert_eq!(
            (
                surfaces[0].thickness_or_default(),
                surfaces[0].reserved_or_default()
            ),
            (30.0, 44.0)
        );
        assert_eq!(surfaces[1].thickness_or_default(), 120.0);
        assert_eq!(loaded.defaults.dock.thickness, Some(96.0));
        let written = std::fs::read_to_string(&path).unwrap();
        assert!(!written.contains("height"), "{written}");
        assert!(!written.contains("reserved"), "{written}");
        for value in ["thickness = 30.0", "thickness = 96.0", "thickness = 120.0"] {
            assert!(written.contains(value), "{value}: {written}");
        }
        assert_eq!(
            std::fs::read_to_string(path.with_extension("toml.v11.bak")).unwrap(),
            source
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bar_reserved_default_applies_without_enabling_dock_only_behaviors() {
        let cfg: Config = toml::from_str(
            r#"
            version = 5

            [defaults.bar]
            reserved = 12
            reserves_space = false
            windows = "this_monitor"
            preview = false
            respect_fullscreen = false
            group_pinned = "right"
            auto_hide = true
            auto_hide_delay = 9
            auto_hide_wake = 1
            auto_hide_wake_delay = 7

            [[surface]]
            type = "bar"
            name = "bar"
            "#,
        )
        .expect("parse misplaced Dock defaults");

        let bar = &cfg.effective_surfaces().expect("effective surfaces")[0];
        assert_eq!(bar.reserved_or_default(), 12.0);
        assert_eq!(bar.windows_or_default(), "this_monitor");
        assert!(!bar.preview_or_default());
        assert_eq!(bar.group_pinned_or_default(), "ungrouped");
        // The auto-hide is a Bar's too: it wins over the band, as on a Dock.
        assert!(bar.auto_hide_effective());
        assert!(!bar.reserves_space_or_default());
        assert_eq!(bar.auto_hide_delay_or_default(), 9);
        assert_eq!(bar.auto_hide_wake_or_default(), 1);
        assert_eq!(bar.auto_hide_wake_delay_or_default(), 7);
        assert!(surface_payload(bar).get("collapsed_hint").is_none());
    }

    #[test]
    fn type_defaults_tolerate_and_ignore_instance_only_fields() {
        // Instance-only keys (monitor/name/type) under [defaults.*] are now IGNORED, not rejected: a
        // single stray key must never fail the whole parse and nuke every surface (F7). It simply does
        // not become a shared default; a valid known default key alongside it still applies.
        let cfg = toml::from_str::<Config>(
            r#"
            version = 3
            [defaults.bar]
            monitor = "primary"
            height = 40
            "#,
        )
        .expect("a stray instance-only key must not fail the whole parse");
        assert_eq!(
            cfg.defaults.bar.thickness,
            Some(40.0),
            "the known default key still applies"
        );
    }

    #[test]
    fn module_defaults_fill_missing_options_without_materializing_the_source() {
        let cfg: Config = toml::from_str(
            r#"
            version = 4

            [defaults.modules.system_menu]
            actions = ["lock", "restart"]
            mode = "panel"
            confirm = ["restart"]

            [[surface]]
            type = "dock"
            name = "dock"
            left = [
              "system_menu",
              { type = "system_menu", mode = "menu", confirm = [] },
            ]
            "#,
        )
        .expect("parse v4 module defaults");

        let surfaces = cfg.effective_surfaces().expect("effective surfaces");
        assert_eq!(
            surface_payload(&surfaces[0])["start"],
            json!([
                {
                    "type": "system_menu",
                    "options": {
                        "actions": ["lock", "restart"],
                        "mode": "panel",
                        "confirm": ["restart"]
                    }
                },
                {
                    "type": "system_menu",
                    "options": {
                        "actions": ["lock", "restart"],
                        "mode": "menu",
                        "confirm": []
                    }
                }
            ])
        );
        assert_eq!(
            cfg.surfaces[0].start[0],
            ModuleDecl::Simple("system_menu".into()),
            "the persisted declaration remains compact"
        );
        let serialized = toml::to_string_pretty(&cfg).expect("serialize v4 defaults");
        assert!(serialized.contains("[defaults.modules.system_menu]"));
        assert!(!serialized.contains("left = [{ type = \"system_menu\""));
    }

    const PER_KIND_MODULES: &str = r#"version = 12

[defaults.dock.modules.applications]
window_counter = "number"

[defaults.bar.modules.applications]
window_counter = "off"

[defaults.modules.applications]
window_counter = "dots"
show_open_indicator = true
preview = true

[[surface]]
type = "dock"
name = "dock"
start = ["applications", { type = "applications", preview = false }]

[[surface]]
type = "bar"
name = "bar"
start = [{ type = "applications", window_counter = "dots" }, "applications"]
"#;

    fn options_of(surface: &SurfaceConfig, index: usize) -> Map<String, Value> {
        surface.start[index]
            .options()
            .cloned()
            .expect("detailed declaration")
    }

    #[test]
    fn per_kind_module_defaults_come_between_the_occurrence_and_the_generic_table() {
        let cfg: Config = toml::from_str(PER_KIND_MODULES).expect("parse per-kind module tables");
        let surfaces = cfg.effective_surfaces().expect("effective surfaces");
        let (dock, bar) = (&surfaces[0], &surfaces[1]);

        // No own value: the table of the kind of surface wins over the generic one.
        let dock_default = options_of(dock, 0);
        assert_eq!(dock_default["window_counter"], json!("number"));
        let bar_default = options_of(bar, 1);
        assert_eq!(bar_default["window_counter"], json!("off"));
        // A key absent from the per-kind table falls to the generic table.
        assert_eq!(dock_default["show_open_indicator"], json!(true));
        assert_eq!(bar_default["show_open_indicator"], json!(true));
        assert_eq!(dock_default["preview"], json!(true));
        // The occurrence's own keys beat every table.
        let dock_own = options_of(dock, 1);
        assert_eq!(dock_own["preview"], json!(false));
        assert_eq!(dock_own["window_counter"], json!("number"));
        assert_eq!(
            options_of(bar, 0)["window_counter"],
            json!("dots"),
            "an own value equal to the generic default is still its own"
        );
        // Nothing is materialized in the persisted declarations.
        assert_eq!(
            cfg.surfaces[0].start[0],
            ModuleDecl::Simple("applications".into())
        );
    }

    #[test]
    fn a_simple_declaration_takes_a_per_kind_table_alone() {
        let cfg: Config = toml::from_str(
            r#"
            version = 12

            [defaults.dock.modules.applications]
            window_counter = "number"

            [[surface]]
            type = "dock"
            name = "dock"
            start = ["applications"]

            [[surface]]
            type = "bar"
            name = "bar"
            start = ["applications"]
            "#,
        )
        .expect("parse");
        let surfaces = cfg.effective_surfaces().expect("effective surfaces");
        assert_eq!(
            surfaces[0].start[0],
            ModuleDecl::Detailed {
                kind: "applications".into(),
                options: Map::from_iter([("window_counter".into(), json!("number"))]),
            }
        );
        assert_eq!(
            surfaces[1].start[0],
            ModuleDecl::Simple("applications".into()),
            "the table of the Dock does not reach a Bar"
        );
    }

    #[test]
    fn per_kind_module_tables_round_trip_and_stay_out_of_files_without_them() {
        let cfg: Config = toml::from_str(PER_KIND_MODULES).expect("parse");
        let serialized = toml::to_string_pretty(&cfg).expect("serialize");
        assert!(serialized.contains("[defaults.dock.modules.applications]"));
        assert!(serialized.contains("[defaults.bar.modules.applications]"));
        let reread: Config = toml::from_str(&serialized).expect("reparse");
        assert_eq!(
            reread.defaults.dock.modules["applications"]["window_counter"],
            json!("number")
        );
        assert_eq!(
            reread.defaults.bar.modules["applications"]["window_counter"],
            json!("off")
        );

        let plain: Config = toml::from_str(
            r#"
            version = 12

            [defaults.dock]
            thickness = 60

            [defaults.bar]
            thickness = 30

            [defaults.modules.applications]
            preview = true
            "#,
        )
        .expect("parse");
        let serialized = toml::to_string_pretty(&plain).expect("serialize");
        assert!(!serialized.contains("defaults.dock.modules"));
        assert!(!serialized.contains("defaults.bar.modules"));
        assert!(serialized.contains("[defaults.modules.applications]"));
    }

    #[test]
    fn a_current_file_without_per_kind_module_tables_is_not_rewritten() {
        let dir = std::env::temp_dir().join(format!(
            "loof-v12-per-kind-modules-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("gloof.toml");
        let source = r#"version = 12

[defaults.modules.applications]
preview = true

[[surface]]
type = "dock"
name = "dock"
start = ["applications"]
"#;
        std::fs::write(&path, source).unwrap();
        let loaded = load_path(&path);
        assert!(loaded.defaults.dock.modules.is_empty());
        assert!(loaded.defaults.bar.modules.is_empty());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), source);

        let with_tables = PER_KIND_MODULES;
        std::fs::write(&path, with_tables).unwrap();
        let loaded = load_path(&path);
        assert_eq!(loaded.version, CURRENT_CONFIG_VERSION);
        assert_eq!(loaded.defaults.dock.modules.len(), 1);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), with_tables);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn systray_seed_is_resolved_then_removed_without_materializing_defaults() {
        let mut cfg: Config = toml::from_str(
            r#"
            version = 4

            [defaults.modules.systray]
            pinned = ["sharex", "slack"]

            [[surface]]
            type = "bar"
            name = "bar"
            right = ["systray", { type = "systray", pinned = ["powertoys"] }]
            "#,
        )
        .expect("parse systray seed");

        let effective = cfg.effective_surfaces().unwrap();
        assert_eq!(
            effective[0].end[0].string_list_option("pinned"),
            Some(vec!["sharex".into(), "slack".into()])
        );
        assert_eq!(
            effective[0].end[1].string_list_option("pinned"),
            Some(vec!["powertoys".into()])
        );

        assert!(cfg.remove_module_option("systray", "pinned"));
        assert!(!cfg.defaults.modules.contains_key("systray"));
        assert_eq!(cfg.surfaces[0].end[0], ModuleDecl::Simple("systray".into()));
        assert_eq!(cfg.surfaces[0].end[1], ModuleDecl::Simple("systray".into()));
        let serialized = toml::to_string_pretty(&cfg).unwrap();
        assert!(!serialized.contains("pinned"));
        assert!(!serialized.contains("defaults.modules.systray"));
    }

    #[test]
    fn systray_seed_disk_cleanup_keeps_an_exact_backup_and_stays_v4() {
        let dir = std::env::temp_dir().join(format!(
            "loof-systray-seed-config-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("gloof.toml");
        let source = r#"version = 4

[defaults.modules.systray]
pinned = ["sharex"]

[[surface]]
type = "bar"
name = "bar"
right = [{ type = "systray", pinned = ["slack"] }]
"#;
        std::fs::write(&path, source).unwrap();
        let cfg: Config = toml::from_str(source).unwrap();

        let cleaned = cfg
            .migrate_systray_seed_on_disk(&path)
            .unwrap()
            .expect("seed cleanup");
        assert_eq!(cleaned.version, 4);
        assert_eq!(
            std::fs::read_to_string(path.with_extension("toml.systray-seed.bak")).unwrap(),
            source
        );
        let written = std::fs::read_to_string(&path).unwrap();
        assert!(!written.contains("pinned"));
        assert_eq!(toml::from_str::<Config>(&written).unwrap().version, 4);
        assert!(
            cleaned
                .migrate_systray_seed_on_disk(&path)
                .unwrap()
                .is_none(),
            "the cleanup must be idempotent"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v3_is_migrated_to_current_with_a_versioned_backup() {
        let dir = std::env::temp_dir().join(format!(
            "loof-v3-v4-config-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("gloof.toml");
        let source = r#"version = 3

[[surface]]
type = "bar"
name = "bar"
height = 39
"#;
        std::fs::write(&path, source).unwrap();

        let loaded = load_path(&path);
        assert_eq!(loaded.version, CURRENT_CONFIG_VERSION);
        assert_eq!(loaded.surfaces[0].thickness_or_default(), 39.0);
        assert_eq!(
            std::fs::read_to_string(path.with_extension("toml.v3.bak")).unwrap(),
            source
        );
        let written: Config = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(written.version, CURRENT_CONFIG_VERSION);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v4_clock_and_date_are_migrated_separately_to_datetime_with_effective_defaults() {
        let dir = std::env::temp_dir().join(format!(
            "loof-v4-v6-datetime-config-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("gloof.toml");
        let source = r#"version = 4

[defaults.modules.clock]
format = "12h"
seconds = false

[defaults.modules.date]
weekday = false

[[surface]]
type = "bar"
name = "bar"
center = [
  "date",
  "brand",
  "clock",
  { type = "clock", format = "24h", seconds = true },
]
"#;
        std::fs::write(&path, source).unwrap();

        let loaded = load_path(&path);
        assert_eq!(loaded.version, CURRENT_CONFIG_VERSION);
        assert!(!loaded.defaults.modules.contains_key("clock"));
        assert!(!loaded.defaults.modules.contains_key("date"));
        assert_eq!(
            loaded.surfaces[0].center,
            vec![
                ModuleDecl::Detailed {
                    kind: "datetime".into(),
                    options: Map::from_iter([(
                        "blocks".into(),
                        json!(["day_2", "space", "month_short"])
                    )]),
                },
                ModuleDecl::Simple("brand".into()),
                ModuleDecl::Detailed {
                    kind: "datetime".into(),
                    options: Map::from_iter([(
                        "blocks".into(),
                        json!(["hour_12", "separator_colon", "minute_2", "space", "period"])
                    )]),
                },
                ModuleDecl::Detailed {
                    kind: "datetime".into(),
                    options: Map::from_iter([(
                        "blocks".into(),
                        json!([
                            "hour_24",
                            "separator_colon",
                            "minute_2",
                            "separator_colon",
                            "second_2"
                        ])
                    )]),
                },
            ]
        );
        assert_eq!(
            std::fs::read_to_string(path.with_extension("toml.v4.bak")).unwrap(),
            source
        );
        let written = std::fs::read_to_string(&path).unwrap();
        assert!(!written.contains("type = \"clock\""));
        assert!(!written.contains("type = \"date\""));
        assert!(!written.contains("defaults.modules.clock"));
        assert!(!written.contains("defaults.modules.date"));
        assert_eq!(
            toml::from_str::<Config>(&written).unwrap().version,
            CURRENT_CONFIG_VERSION
        );

        let second = load_path(&path);
        assert_eq!(second.surfaces[0].center, loaded.surfaces[0].center);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v5_dock_application_behavior_moves_to_a_central_structural_module() {
        let dir = std::env::temp_dir().join(format!(
            "loof-v5-v6-applications-config-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("gloof.toml");
        let source = r#"version = 5

[defaults.dock]
windows = "all"
preview = false
group_pinned = "left"

[[surface]]
type = "dock"
name = "dock"
windows = "this_monitor"
preview = true
group_pinned = "right"
center = ["start"]

[[surface]]
type = "dock"
name = "dock-secondary"
"#;
        std::fs::write(&path, source).unwrap();

        let loaded = load_path(&path);
        assert_eq!(loaded.version, CURRENT_CONFIG_VERSION);
        assert!(loaded.defaults.dock.windows.is_none());
        assert!(loaded.defaults.dock.preview.is_none());
        assert!(loaded.defaults.dock.group_pinned.is_none());
        assert_eq!(
            loaded.defaults.modules[APPLICATIONS_MODULE],
            Map::from_iter([
                ("windows".into(), json!("all")),
                ("preview".into(), json!(false)),
                ("group_pinned".into(), json!("start")),
            ])
        );
        assert_eq!(loaded.surfaces[0].center[0].kind(), APPLICATIONS_MODULE);
        assert_eq!(loaded.surfaces[0].center[1].kind(), "start");
        assert_eq!(loaded.surfaces[1].center[0].kind(), APPLICATIONS_MODULE);

        let effective = loaded.effective_surfaces().unwrap();
        assert_eq!(effective[0].windows_or_default(), "this_monitor");
        assert!(effective[0].preview_or_default());
        assert_eq!(effective[0].group_pinned_or_default(), "end");
        assert_eq!(effective[1].windows_or_default(), "all");
        assert!(!effective[1].preview_or_default());
        assert_eq!(effective[1].group_pinned_or_default(), "start");

        assert_eq!(
            std::fs::read_to_string(path.with_extension("toml.v5.bak")).unwrap(),
            source
        );
        let written: Config = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(written.surfaces.iter().all(|surface| {
            surface.windows.is_none() && surface.preview.is_none() && surface.group_pinned.is_none()
        }));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn current_config_adopts_nested_system_menu_popup_in_memory_without_startup_rewrite() {
        let dir = std::env::temp_dir().join(format!(
            "loof-v10-system-menu-popup-config-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("gloof.toml");
        let source = r#"version = 12

[[surface]]
type = "bar"
name = "main"

[[surface.start]]
type = "system_menu"

[surface.start.popup]
mode = "panel"
placement = "auto"
"#;
        std::fs::write(&path, source).unwrap();

        let loaded = load_path(&path);
        let options = loaded.surfaces[0].start[0].options().unwrap();
        assert_eq!(options["popup_surface"], json!("panel"));
        assert!(!options.contains_key("popup"));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            source,
            "starting the shell must not rewrite a current config"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v9_scratchpad_modules_are_removed_with_backup() {
        let dir = std::env::temp_dir().join(format!(
            "loof-v9-scratchpad-config-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("gloof.toml");
        let source = r#"version = 9

[[surface]]
type = "bar"
name = "main"
right = ["scratchpad", "cpu"]

[[surface]]
type = "dock"
name = "dock"

[[surface.start]]
type = "scratchpad"

[[surface.start]]
type = "start"
"#;
        std::fs::write(&path, source).unwrap();

        let loaded = load_path(&path);
        assert_eq!(loaded.version, CURRENT_CONFIG_VERSION);
        for surface in &loaded.surfaces {
            for module in surface
                .start
                .iter()
                .chain(&surface.center)
                .chain(&surface.end)
            {
                assert_ne!(module.kind(), "scratchpad");
            }
        }
        assert_eq!(loaded.surfaces[0].end[0].kind(), "cpu");
        assert_eq!(loaded.surfaces[1].start[0].kind(), "start");
        assert!(
            !std::fs::read_to_string(&path)
                .unwrap()
                .contains("scratchpad")
        );
        assert_eq!(
            std::fs::read_to_string(path.with_extension("toml.v9.bak")).unwrap(),
            source
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v8_popup_surface_options_migrate_with_backup_and_canonical_values_win() {
        let dir = std::env::temp_dir().join(format!(
            "loof-v8-popup-surface-config-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("gloof.toml");
        let source = r#"version = 8

[defaults.modules.notifications]
presentation = "flyout"
popup_surface = "panel"

[defaults.modules.systray]
overflow_presentation = "flyout"

[[surface]]
type = "bar"
name = "main"

[[surface.start]]
type = "system_menu"
presentation = "overlay"

[[surface.end]]
type = "systray"
overflow_presentation = "flyout"
overflow_mode = "inline"
"#;
        std::fs::write(&path, source).unwrap();

        let loaded = load_path(&path);
        assert_eq!(loaded.version, CURRENT_CONFIG_VERSION);
        assert_eq!(
            loaded.defaults.modules["notifications"]["popup_surface"],
            json!("panel")
        );
        assert_eq!(
            loaded.defaults.modules["systray"]["overflow_mode"],
            json!("flyout")
        );
        assert_eq!(
            loaded.surfaces[0].start[0].options().unwrap()["popup_surface"],
            json!("overlay")
        );
        assert_eq!(
            loaded.surfaces[0].end[0].options().unwrap()["overflow_mode"],
            json!("inline")
        );
        let written = std::fs::read_to_string(&path).unwrap();
        assert!(!written.contains("presentation ="));
        assert!(!written.contains("overflow_presentation"));
        assert!(written.contains("popup_surface = \"panel\""));
        assert!(written.contains("overflow_mode = \"inline\""));
        assert_eq!(
            std::fs::read_to_string(path.with_extension("toml.v8.bak")).unwrap(),
            source
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The left click every Gloofy of `cfg` ends up with, by instance, as the host reads it:
    /// `left_click` once the defaults are applied, Settings when nothing says otherwise.
    fn gloofy_clicks(cfg: &Config) -> Vec<(String, String)> {
        cfg.effective_surfaces()
            .unwrap()
            .iter()
            .flat_map(|surface| {
                surface
                    .start
                    .iter()
                    .chain(&surface.center)
                    .chain(&surface.end)
                    .filter(|module| module.kind() == "brand")
                    .map(|module| {
                        let click = module
                            .options()
                            .and_then(|options| options.get("left_click"))
                            .and_then(Value::as_str)
                            .unwrap_or("settings");
                        (surface.name.clone(), click.to_owned())
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    fn click(surface: &str, click: &str) -> (String, String) {
        (surface.to_owned(), click.to_owned())
    }

    /// Gloofy's former `open_settings` becomes the `left_click` it stood for, at the level
    /// that wrote it, and every Gloofy keeps the click it had.
    #[test]
    fn open_settings_of_gloofy_becomes_the_left_click_it_stood_for() {
        let mut cfg: Config = toml::from_str(
            r#"version = 12

[defaults.modules.brand]
open_settings = false

[defaults.dock.modules.brand]
open_settings = true

[[surface]]
type = "bar"
name = "top"
start = ["brand", { type = "brand", open_settings = true, text = "Me" }]

[[surface]]
type = "bar"
name = "second"
start = [{ type = "brand", open_settings = false, left_click = "carve" }]

[[surface]]
type = "dock"
name = "main"
center = ["brand", { type = "brand", open_settings = false }]
"#,
        )
        .unwrap();
        assert_eq!(cfg.migrate_brand_open_settings(), 5);
        let written = toml::to_string(&cfg).unwrap();
        assert!(!written.contains("open_settings"), "{written}");
        assert_eq!(
            gloofy_clicks(&cfg),
            [
                // The Module defaults said no: nothing opens.
                click("top", "none"),
                // Its own `true` won over them: Settings, written now that the default says none.
                click("top", "settings"),
                // A left click always won over `open_settings`.
                click("second", "carve"),
                // The defaults of the Docks said yes over the Module defaults.
                click("main", "settings"),
                click("main", "none"),
            ]
        );
        assert_eq!(cfg.defaults.modules["brand"]["left_click"], "none");
        assert_eq!(cfg.defaults.dock.modules["brand"]["left_click"], "settings");
        // Nothing left to settle.
        assert_eq!(cfg.migrate_brand_open_settings(), 0);
    }

    /// `open_settings` under a `left_click` written lower in the inheritance never changes
    /// the click, and one that only repeats the default leaves nothing behind.
    #[test]
    fn open_settings_writes_nothing_where_it_changed_nothing() {
        let mut cfg: Config = toml::from_str(
            r#"version = 12

[defaults.modules.brand]
left_click = "launcher"

[[surface]]
type = "bar"
name = "top"
start = [{ type = "brand", open_settings = false }]

[[surface]]
type = "dock"
name = "main"
center = [{ type = "brand", open_settings = true }]
"#,
        )
        .unwrap();
        assert_eq!(cfg.migrate_brand_open_settings(), 2);
        assert_eq!(
            gloofy_clicks(&cfg),
            [click("top", "launcher"), click("main", "launcher")]
        );
        // Reduced to its type, each goes back to the short form.
        assert!(matches!(&cfg.surfaces[0].start[0], ModuleDecl::Simple(kind) if kind == "brand"));
        assert!(matches!(&cfg.surfaces[1].center[0], ModuleDecl::Simple(kind) if kind == "brand"));

        let mut default_only: Config = toml::from_str(
            r#"version = 12

[defaults.modules.brand]
open_settings = true

[[surface]]
type = "bar"
name = "top"
start = ["brand"]
"#,
        )
        .unwrap();
        assert_eq!(default_only.migrate_brand_open_settings(), 1);
        assert!(!default_only.defaults.modules.contains_key("brand"));
        assert_eq!(gloofy_clicks(&default_only), [click("top", "settings")]);
    }

    /// The options that left the registry are read, then gone from what is written, the
    /// overrides of the System menu with them; a table that was empty before is not the removal's
    /// to drop.
    #[test]
    fn former_module_options_are_read_then_dropped_on_rewrite() {
        let mut cfg: Config = toml::from_str(
            r#"version = 12

[defaults.modules.notifications]
width = 440
height = 720
gap = 20
popup_surface = "panel"

[defaults.modules.system_menu]
gap = 8

[defaults.modules.start]

[defaults.bar.modules.system_menu]
width = 480

[[surface]]
type = "bar"
name = "top"
start = [{ type = "start", design = "gloofy" }, { type = "brand", open_settings = false }]
end = [{ type = "system_menu", design = "power", height = 720, icons = false, labels = { lock = "Seal" }, descriptions = { lock = "Seals it" } }]
"#,
        )
        .unwrap();
        assert!(cfg.remove_former_module_options());
        let written = toml::to_string(&cfg).unwrap();
        for gone in [
            "width",
            "height",
            "gap",
            "design",
            "open_settings",
            "labels",
            "descriptions",
        ] {
            assert!(!written.contains(gone), "{gone}\n{written}");
        }
        assert_eq!(
            cfg.defaults.modules["notifications"],
            json!({ "popup_surface": "panel" })
                .as_object()
                .unwrap()
                .clone()
        );
        // Emptied by the removal, they go; empty before, it stays.
        assert!(!cfg.defaults.modules.contains_key("system_menu"));
        assert!(!cfg.defaults.bar.modules.contains_key("system_menu"));
        assert!(cfg.defaults.modules["start"].is_empty());
        assert!(matches!(&cfg.surfaces[0].start[0], ModuleDecl::Simple(kind) if kind == "start"));
        assert_eq!(
            cfg.surfaces[0].start[1].options().unwrap()["left_click"],
            "none"
        );
        let menu = cfg.surfaces[0].end[0].options().unwrap();
        assert_eq!(
            menu.keys().map(String::as_str).collect::<Vec<_>>(),
            ["icons"]
        );
        // Nothing more to take.
        assert!(!cfg.remove_former_module_options());
    }

    #[test]
    fn retired_instance_css_options_are_read_then_dropped_on_rewrite() {
        let dir =
            std::env::temp_dir().join(format!("loof-retired-instance-css-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("gloof.toml");
        let source = "version = 6

[[surface]]
type = \"bar\"
name = \"bar\"
css = \"bar.css\"
css_external = \"C:/x.css\"
";
        std::fs::write(&path, source).unwrap();

        // Removed: the two options no longer make the config invalid.
        let loaded = load_path(&path);
        assert_eq!(loaded.version, CURRENT_CONFIG_VERSION);
        assert_eq!(loaded.surfaces.len(), 1);
        assert_eq!(loaded.surfaces[0].name, "bar");
        let written = std::fs::read_to_string(&path).unwrap();
        assert!(!written.contains("css ="), "{written}");
        assert!(!written.contains("css_external"), "{written}");
        assert!(!toml::to_string(&loaded).unwrap().contains("css"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v7_removes_physical_application_indicator_sides_from_defaults_and_occurrences() {
        let dir = std::env::temp_dir().join(format!(
            "loof-v7-canonical-indicator-anchor-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("gloof.toml");
        let source = r#"version = 7

[defaults.modules.applications]
window_counter = "dots"
window_counter_side = "right"
open_indicator_side = "bottom"

[[surface]]
type = "dock"
name = "dock-top"
edge = "top"

[[surface.center]]
type = "applications"
window_counter_from_one = true
window_counter_side = "left"
open_indicator_side = "top"
"#;
        std::fs::write(&path, source).unwrap();

        let loaded = load_path(&path);
        assert_eq!(loaded.version, CURRENT_CONFIG_VERSION);
        let defaults = &loaded.defaults.modules[APPLICATIONS_MODULE];
        assert_eq!(defaults["window_counter"], json!("dots"));
        assert!(!defaults.contains_key("window_counter_side"));
        assert!(!defaults.contains_key("open_indicator_side"));
        let options = loaded.surfaces[0].center[0].options().unwrap();
        assert_eq!(options["window_counter_from_one"], json!(true));
        assert!(!options.contains_key("window_counter_side"));
        assert!(!options.contains_key("open_indicator_side"));
        assert_eq!(
            std::fs::read_to_string(path.with_extension("toml.v7.bak")).unwrap(),
            source
        );
        let written = std::fs::read_to_string(&path).unwrap();
        assert!(!written.contains("window_counter_side"));
        assert!(!written.contains("open_indicator_side"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn future_config_version_is_preserved_and_rejected_before_interpretation() {
        let dir = std::env::temp_dir().join(format!("loof-future-config-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("gloof.toml");
        let source = r#"version = 999
hide_taskbar = true

[[surface]]
type = "dock"
name = "future-dock"
future_field = "must-not-be-interpreted-or-rewritten"
"#;
        std::fs::write(&path, source).unwrap();

        let outcome = load_outcome(&path);
        assert!(
            outcome.fallback.is_some(),
            "a future file must be reported as not loaded"
        );
        let loaded = outcome.config;
        assert_eq!(loaded.version, CURRENT_CONFIG_VERSION);
        assert!(
            !loaded.hide_taskbar,
            "safe defaults must not hide the taskbar"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
        assert!(!path.with_extension("toml.bak").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn invalid_config_is_a_fallback_and_a_readable_one_is_not() {
        let dir = std::env::temp_dir().join(format!("loof-fallback-config-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("gloof.toml");
        std::fs::write(&path, "version = [unclosed").unwrap();
        assert!(load_outcome(&path).fallback.is_some());

        std::fs::write(&path, serialize_document(&Config::default()).unwrap()).unwrap();
        assert!(load_outcome(&path).fallback.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// One wrong value used to drop the whole file for the safe defaults. Each level
    /// (root, type defaults, surface, module occurrence, surface type, surface name) now loses only
    /// the faulty value, which takes its default; the file itself is left as the user wrote it.
    #[test]
    fn an_invalid_value_is_set_aside_alone_at_every_level() {
        let dir = std::env::temp_dir().join(format!("loof-set-aside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("gloof.toml");
        let source = r#"version = 12
hide_taskbar = true
fullscreen_saving = 3

[defaults.bar]
edge = "bottom"
thickness = "big"

[[surface]]
type = "bar"
name = "main"
thickness = 40
monitor = 2
start = ["datetime", { blocks = ["hour_24"] }, "cpu"]

[[surface]]
type = "panel"
name = "unknown-type"

[[surface]]
type = "dock"
name = "Main Dock!"
auto_hide = "maybe"
auto_hide_delay = 500
"#;
        std::fs::write(&path, source).unwrap();

        let outcome = load_outcome(&path);
        assert!(outcome.fallback.is_none(), "{:?}", outcome.fallback);
        let set_aside = outcome.set_aside.join("\n");
        for expected in [
            "fullscreen_saving",
            "defaults.bar.thickness",
            "surface[0].monitor (surface \"main\")",
            "surface[0].start[1] (surface \"main\")",
            "(surface \"unknown-type\")",
            "auto_hide (surface \"Main Dock!\")",
            "name (surface \"Main Dock!\")",
        ] {
            assert!(
                set_aside.contains(expected),
                "{expected} missing in:\n{set_aside}"
            );
        }
        assert_eq!(outcome.set_aside.len(), 7, "{set_aside}");

        let cfg = outcome.config;
        assert!(cfg.hide_taskbar, "the readable root values still apply");
        assert_eq!(cfg.fullscreen_saving, None);
        assert_eq!(cfg.defaults.bar.edge.as_deref(), Some("bottom"));
        assert_eq!(cfg.defaults.bar.thickness, None);
        assert_eq!(
            cfg.surfaces.len(),
            2,
            "only the surface of unknown type is dropped"
        );
        let bar = &cfg.surfaces[0];
        assert_eq!(bar.name, "main");
        assert_eq!(bar.thickness, Some(40.0));
        assert_eq!(bar.monitor, None);
        let modules: Vec<&str> = bar.start.iter().map(ModuleDecl::kind).collect();
        assert_eq!(modules, ["datetime", "cpu"]);
        let dock = &cfg.surfaces[1];
        assert_eq!(
            dock.name, "dock",
            "an invalid name gives way to the name of the type"
        );
        assert_eq!(dock.auto_hide, None);
        assert_eq!(dock.auto_hide_delay, Some(500));

        assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A migration rewrites the file, which would lose the values set aside. It stays
    /// in memory until the file reads cleanly.
    #[test]
    fn a_file_with_values_set_aside_is_migrated_in_memory_only() {
        let dir = std::env::temp_dir().join(format!("loof-set-aside-v11-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("gloof.toml");
        let source = r#"version = 11
hide_taskbar = "yes"

[[surface]]
type = "bar"
name = "main"
height = 40
"#;
        std::fs::write(&path, source).unwrap();

        let outcome = load_outcome(&path);
        assert!(outcome.fallback.is_none());
        assert_eq!(outcome.set_aside.len(), 1);
        assert!(outcome.preserves_file());
        assert_eq!(outcome.config.version, CURRENT_CONFIG_VERSION);
        assert_eq!(outcome.config.surfaces[0].thickness, Some(40.0));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
        assert!(!path.with_extension("toml.v11.bak").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A development build on the default profile migrated the installed release's
    /// file to a schema that release could not read. It now keeps an older file as it is.
    #[test]
    fn a_development_build_keeps_the_schema_of_the_installed_release() {
        let dir = std::env::temp_dir().join(format!("loof-keep-schema-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("gloof.toml");
        let source = r#"version = 11

[[surface]]
type = "bar"
name = "main"
height = 40
"#;
        std::fs::write(&path, source).unwrap();

        let outcome = load_outcome_with(&path, SchemaWrites::KeepFileSchema);
        assert!(outcome.fallback.is_none());
        assert!(
            outcome
                .read_only
                .as_deref()
                .is_some_and(|reason| reason.contains("v11"))
        );
        assert!(outcome.preserves_file());
        assert_eq!(outcome.config.version, CURRENT_CONFIG_VERSION);
        assert_eq!(outcome.config.surfaces[0].thickness, Some(40.0));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
        assert!(!path.with_extension("toml.v11.bak").exists());

        // A file already at this build's schema is this build's to write.
        let current = serialize_document(&Config::default()).unwrap();
        std::fs::write(&path, &current).unwrap();
        let outcome = load_outcome_with(&path, SchemaWrites::KeepFileSchema);
        assert!(outcome.read_only.is_none());
        assert!(!outcome.preserves_file());

        // No file: the defaults stay in memory instead of creating one at this build's schema.
        std::fs::remove_file(&path).unwrap();
        let outcome = load_outcome_with(&path, SchemaWrites::KeepFileSchema);
        assert!(outcome.read_only.is_some());
        assert!(!path.exists());

        // An installation, or a named profile, migrates as before.
        std::fs::write(&path, source).unwrap();
        let outcome = load_outcome_with(&path, SchemaWrites::Upgrade);
        assert!(outcome.read_only.is_none());
        assert!(path.with_extension("toml.v11.bak").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Without a readable `version` the schema of every other value is unknown: the whole file is
    /// a fallback, as for a newer version.
    #[test]
    fn an_unreadable_version_is_a_fallback() {
        let dir = std::env::temp_dir().join(format!("loof-bad-version-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("gloof.toml");
        let source = "version = \"twelve\"\nhide_taskbar = true\n";
        std::fs::write(&path, source).unwrap();

        let outcome = load_outcome(&path);
        assert!(outcome.fallback.is_some());
        assert!(outcome.set_aside.is_empty());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A second migration from the same version overwrote the only copy of the user's
    /// configuration. An existing backup is kept and the new one is dated beside it.
    #[test]
    fn a_migration_never_overwrites_an_existing_backup() {
        let dir = std::env::temp_dir().join(format!("loof-backup-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("gloof.toml");
        let precious = "# the user's full configuration\n";
        std::fs::write(path.with_extension("toml.v11.bak"), precious).unwrap();
        let cfg = Config {
            version: 11,
            ..Config::default()
        };
        let source = serialize_document(&cfg).unwrap();
        std::fs::write(&path, &source).unwrap();

        let loaded = load_outcome(&path);
        assert!(loaded.fallback.is_none());
        assert_eq!(
            std::fs::read_to_string(path.with_extension("toml.v11.bak")).unwrap(),
            precious
        );
        let dated: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with("gloof.toml.v11.2") && name.ends_with(".bak"))
            .collect();
        assert_eq!(dated.len(), 1, "one dated backup: {dated:?}");
        assert_eq!(
            std::fs::read_to_string(dir.join(&dated[0])).unwrap(),
            source
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn utc_stamp_reads_as_a_calendar_date() {
        let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_760_448_123);
        assert_eq!(utc_stamp(at), "20251014-132203");
        assert_eq!(utc_stamp(std::time::UNIX_EPOCH), "19700101-000000");
    }

    /// Pinned apps parse in both forms (bare path, detailed table), in v1 as in v2.
    #[test]
    fn pinned_parses_short_and_detailed() {
        let cfg: Config = toml::from_str(
            r#"
            [[surface]]
            type = "dock"
            name = "dock"
            pinned = [
              "C:\\Tools\\zed.exe",
              { aumid = "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App", label = "Terminal" },
              { exe = "C:\\Apps\\foo.lnk" },
            ]
            "#,
        )
        .unwrap();
        let surfaces = cfg.effective_surfaces().unwrap();
        let pinned = &surfaces[0].pinned;
        assert_eq!(pinned.len(), 3);
        let a = pinned[0].resolved();
        assert_eq!(a.exe.as_deref(), Some("C:\\Tools\\zed.exe"));
        assert!(a.aumid.is_none());
        let b = pinned[1].resolved();
        assert_eq!(
            b.aumid.as_deref(),
            Some("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App")
        );
        assert_eq!(b.label.as_deref(), Some("Terminal"));
        let c = pinned[2].resolved();
        assert_eq!(c.exe.as_deref(), Some("C:\\Apps\\foo.lnk"));
    }

    /// The form sent to the UI is uniformly `{ type, options }`, whatever the disk form.
    #[test]
    fn surface_payload_normalizes_modules() {
        let cfg: Config = toml::from_str(
            r#"
            [bar]
            center = ["clock", { type = "cpu", label = "CPU" }]
            "#,
        )
        .unwrap();
        let surfaces = cfg.effective_surfaces().unwrap();
        let ui = surface_payload(&surfaces[0]);
        let center = ui["center"].as_array().unwrap();
        assert_eq!(center[0], json!({ "type": "clock", "options": {} }));
        assert_eq!(
            center[1],
            json!({ "type": "cpu", "options": { "label": "CPU" } })
        );
    }

    /// A module in standby (`enabled = false`) goes through to the host as it is declared, in
    /// its rank, on a Bar and on a Dock; the host is the one that hides it.
    #[test]
    fn a_module_in_standby_reaches_the_host_in_its_rank() {
        let cfg: Config = toml::from_str(
            r#"
            [[surface]]
            type = "bar"
            name = "bar"
            end = ["bat", { type = "cpu", enabled = false }, { type = "ram", label = "RAM" }]

            [[surface]]
            type = "dock"
            name = "dock"
            center = [{ type = "datetime", enabled = false }, "applications"]
            "#,
        )
        .unwrap();
        let surfaces = cfg.effective_surfaces().unwrap();
        let bar = surface_payload(&surfaces[0]);
        assert_eq!(bar["end"][0], json!({ "type": "bat", "options": {} }));
        assert_eq!(
            bar["end"][1],
            json!({ "type": "cpu", "options": { "enabled": false } })
        );
        assert_eq!(
            bar["end"][2],
            json!({ "type": "ram", "options": { "label": "RAM" } })
        );
        let dock = surface_payload(&surfaces[1]);
        assert_eq!(
            dock["center"][0],
            json!({ "type": "datetime", "options": { "enabled": false } })
        );
        assert_eq!(dock["center"][1]["type"], "applications");
    }

    #[test]
    fn start_design_is_forwarded_to_any_surface_type() {
        let cfg: Config = toml::from_str(
            r#"
            [[surface]]
            type = "dock"
            name = "dock"
            left = [{ type = "start", design = "gloof_windows" }]
            "#,
        )
        .unwrap();
        let surfaces = cfg.effective_surfaces().unwrap();
        let ui = surface_payload(&surfaces[0]);
        assert_eq!(
            ui["start"][0],
            json!({ "type": "start", "options": { "design": "gloof_windows" } })
        );
    }

    /// `write_atomic` writes the content, **fully replaces** an existing file (no append,
    /// no old residue) and leaves **no temporary**. Guarantees that a migration never
    /// truncates a state file (config anti-loss invariant).
    #[test]
    fn write_atomic_replaces_and_leaves_no_temp() {
        let dir = std::env::temp_dir().join(format!("loof-atomic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("state.json");

        write_atomic(&f, "{\"pinned\":[\"a\",\"b\"]}").unwrap();
        assert_eq!(
            std::fs::read_to_string(&f).unwrap(),
            "{\"pinned\":[\"a\",\"b\"]}"
        );
        // Shorter rewrite: complete replacement, never a remainder of the old content.
        write_atomic(&f, "{}").unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "{}");

        let temps: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains("tmp"))
            .collect();
        assert!(temps.is_empty(), "leftover temporary file: {temps:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The schema files older builds generated are removed; everything else next to `gloof.toml`,
    /// and a directory sitting under an obsolete name, are left alone without failing.
    #[test]
    fn obsolete_generated_files_are_removed_and_nothing_else() {
        let dir = std::env::temp_dir().join(format!("loof-obsolete-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config-schema.toml"), "old").unwrap();
        std::fs::write(dir.join("gloof.toml"), "kept").unwrap();
        std::fs::write(dir.join("loof-reference.md"), "kept").unwrap();

        remove_obsolete_generated_files(&dir);
        assert!(!dir.join("config-schema.toml").exists());
        assert!(!dir.join("css-schema.toml").exists());
        assert_eq!(
            std::fs::read_to_string(dir.join("gloof.toml")).unwrap(),
            "kept"
        );
        assert!(dir.join("loof-reference.md").is_file());

        // Already gone: nothing to do, no error. Not a file: logged, left in place.
        std::fs::create_dir_all(dir.join("css-schema.toml")).unwrap();
        remove_obsolete_generated_files(&dir);
        assert!(dir.join("css-schema.toml").is_dir());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
