//! Read-only Settings bootstrap and native connection-ticket ownership.
//!
//! The renderer never reads this file. `gloof-settings.exe` native code reads the short-lived ticket,
//! validates it, then injects only the dedicated Settings endpoint into its own product document.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use loof_ipc::settings::ConnectionTicket;
use loof_ipc::{RpcError, SurfaceId, ToUi};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::core::w;

use crate::config;
use crate::effects::{
    EffectArchiveImport, EffectAssignment, EffectDraft, EffectError, EffectPreviewDraft,
    EffectPreviewError, EffectRuntime, SurfaceSet, configured_surfaces,
};
use crate::instance_looks;
use crate::layer_writes::{self, LayerPlan, LayerWrite, PlanError};
use crate::module_designs;
use crate::modules::{ModuleArchiveImport, ModuleLibrary, ModuleSnapshot};
use crate::registry_config;
use crate::setups::{self, MachineScreens, SetupLibrary};
use crate::style::{LayerStack, StyleSnapshot};
use crate::themes::{
    LayerTargets, PreparedBefore, PreparedReference, PreparedThemeActivation, PreparedThemeProfile,
    PreparedThemeRemoval, ThemeLibrary, ThemeProfileKind, UpdateAnswer,
};
use crate::windows_support::windows_build;

const TICKET_NAME: &str = loof_ipc::settings::TICKET_FILE_NAME;
const DATETIME_BLOCK_LIMIT: usize = 32;
const DATETIME_LITERAL_LIMIT: usize = 32;
const MIN_WALLPAPER_BLUR_BUILD: u32 = 22_000;
const MIN_CUSTOM_BLUR_BUILD: u32 = 28_000;
const DATETIME_BLOCKS: &[&str] = &[
    "weekday_short",
    "weekday_long",
    "day_2",
    "month_2",
    "month_short",
    "month_long",
    "year_2",
    "year_4",
    "hour_24",
    "hour_12",
    "minute_2",
    "second_2",
    "period",
    "space",
    "separator_colon",
    "separator_slash",
    "separator_dash",
    "separator_comma",
    "separator_dot",
];

pub(crate) struct ConnectionTicketGuard {
    path: PathBuf,
    core_pid: u32,
}

impl ConnectionTicketGuard {
    pub(crate) fn publish(port: u16, token: &str) -> std::io::Result<Option<Self>> {
        let Some(root) = loof_profile::Profile::current()
            .ok()
            .and_then(loof_profile::Profile::local_dir)
        else {
            return Ok(None);
        };
        Self::publish_at(root.join(TICKET_NAME), port, token).map(Some)
    }

    fn publish_at(path: PathBuf, port: u16, token: &str) -> std::io::Result<Self> {
        let core_pid = std::process::id();
        let ticket = ConnectionTicket::new(port, token, core_pid, installed_app_version())
            .with_build(crate::build_info::current());
        let body = serde_json::to_string(&ticket).map_err(std::io::Error::other)?;
        config::write_atomic(&path, &body)?;
        eprintln!("[loof-core] Settings ticket published: {}", path.display());
        Ok(Self { path, core_pid })
    }
}

pub(crate) fn installed_app_version() -> String {
    velopack::UpdateManager::new(velopack::sources::NoneSource {}, None, None)
        .map(|manager| manager.get_current_version().to_string())
        .unwrap_or_else(|_| format!("{}-dev", env!("CARGO_PKG_VERSION")))
}

impl Drop for ConnectionTicketGuard {
    fn drop(&mut self) {
        let owned = std::fs::read_to_string(&self.path)
            .ok()
            .and_then(|body| serde_json::from_str::<ConnectionTicket>(&body).ok())
            .is_some_and(|ticket| ticket.core_pid == self.core_pid);
        if owned {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

#[derive(Debug, Clone, Serialize)]
struct ValidationIssue {
    path: String,
    code: &'static str,
    message: String,
}

/// How the core read `gloof.toml`, handed to Settings at startup.
#[derive(Default)]
struct ConfigReading {
    fallback: Option<String>,
    set_aside: Vec<String>,
    read_only: Option<String>,
}

struct SettingsDocument {
    revision: String,
    config: config::Config,
    /// The configuration the running shell follows: the one it started with, advanced only by a
    /// save whose changes all apply without a restart. A reload or a save that asks for a
    /// restart leaves it as it is, so the next save still compares against what runs.
    running: config::Config,
    /// Why `config` is the core's safe fallback rather than the file on disk; while set, Settings
    /// never writes the configuration. A successful reload clears it.
    config_fallback: Option<String>,
    /// Values of the file the core set aside at load: the file still holds them, so
    /// the first save backs it up before writing. A save or a successful reload clears it.
    config_set_aside: Vec<String>,
    /// Why the core leaves `gloof.toml` as it is: Settings never saves the
    /// configuration while set. It lasts as long as the process.
    config_read_only: Option<String>,
    themes: Option<ThemeLibrary>,
    themes_error: Option<String>,
    /// What the one-time move of the styles of the instances to the library could not do at start:
    /// for the diagnostics, never an obstacle.
    migration_problems: Vec<String>,
}

struct ThemePreviewSession {
    owner: u64,
    /// The pile of the composition being previewed: every real surface composes its own
    /// Theme from it, the layers that target an instance included. The style of an instance being
    /// edited stands in its layer.
    stack: LayerStack,
}

/// The surface declarations of a configuration draft that a Settings connection shows before
/// saving, as [`SettingsState::running_surfaces`] gives the running ones.
struct ConfigPreviewSession {
    owner: u64,
    surfaces: Vec<(SurfaceId, Value)>,
    /// The running surfaces the previewed configuration no longer shows: removed, or in standby.
    /// The host puts them away until the preview ends.
    put_away: Vec<SurfaceId>,
    /// The surfaces the previewed configuration shows and the running shell has not: added, or
    /// out of standby. The host opens them until the preview ends.
    arrivals: Vec<config::SurfaceConfig>,
    /// The window scopes of the previewed configuration ([`config::window_scopes`]).
    scopes: Vec<(String, String, bool)>,
    /// Its Launcher settings.
    launcher: config::LauncherConfig,
    /// Its `fullscreen_saving`, as [`config::Config::fullscreen_saving`] reads it.
    fullscreen_saving: String,
    /// Its `customize_modifier`, as [`config::Config::customize_modifier`] reads it.
    customize_modifier: String,
}

/// Candidate composition of a Theme preview (`settings.theme.preview`, `composition` field): base
/// Theme and ordered layers. An absent member stays that of the active composition.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ThemeComposition {
    #[serde(default)]
    base: Option<String>,
    #[serde(default)]
    layers: Option<Vec<String>>,
    /// The **complete** table of targets, as in [`CompositionDraft`].
    #[serde(default)]
    targets: Option<LayerTargets>,
}

/// `composition` field of `settings.save`. Each member is
/// optional; an absent member stays unchanged. `layers` is the **complete** list of active layers,
/// in application order (the last one wins). `targets` is the **complete** table of targets:
/// a layer id to the instances and types it applies to; a layer with no entry applies
/// everywhere.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CompositionDraft {
    #[serde(default)]
    base: Option<String>,
    #[serde(default)]
    layers: Option<Vec<String>>,
    #[serde(default)]
    targets: Option<LayerTargets>,
    #[serde(default)]
    effects: Option<CompositionEffects>,
}

/// Effects of the composition: the **complete** set of assignments wanted (an Effect is active if
/// it has an `enabled` assignment), under the same revision guard as the `effects` draft.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CompositionEffects {
    expected_revision: String,
    assignments: Vec<EffectAssignment>,
}

/// Mutable configuration capability owned by the core. The renderer can only submit semantic
/// drafts; it never receives a file path and never touches the filesystem directly.
pub(crate) struct SettingsState {
    path: PathBuf,
    document: Mutex<SettingsDocument>,
    effects: Option<Arc<EffectRuntime>>,
    effects_error: Option<String>,
    modules: Option<ModuleLibrary>,
    modules_error: Option<String>,
    /// The Setups of the user, `<config dir>/setups`.
    setups: SetupLibrary,
    theme_preview: Mutex<Option<ThemePreviewSession>>,
    config_preview: Mutex<Option<ConfigPreviewSession>>,
    /// The surfaces of a preview the host was told to open, with the description it got.
    seated_arrivals: Mutex<Vec<(config::SurfaceConfig, Value)>>,
    /// The `fullscreen_saving` the host was last told of: it is told again only when what the
    /// shell shows differs.
    announced_saving: Mutex<String>,
    /// The `customize_modifier` the host was last told of, likewise.
    announced_modifier: Mutex<String>,
}

impl SettingsState {
    pub(crate) fn new_with_effects(
        cfg: config::Config,
        config_fallback: Option<String>,
        config_set_aside: Vec<String>,
        config_read_only: Option<String>,
        effects: Option<Arc<EffectRuntime>>,
        effects_error: Option<String>,
    ) -> Result<Self, String> {
        let path =
            config::config_path().ok_or_else(|| "configuration path unavailable".to_owned())?;
        Self::new_at_with_effects(
            path,
            cfg,
            ConfigReading {
                fallback: config_fallback,
                set_aside: config_set_aside,
                read_only: config_read_only,
            },
            effects,
            effects_error,
        )
    }

    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "test constructor owns its isolated Effect library"
        )
    )]
    pub(crate) fn new_at(path: PathBuf, cfg: config::Config) -> Result<Self, String> {
        let effects_root = path
            .parent()
            .ok_or_else(|| "configuration parent path unavailable".to_owned())?
            .join("effects");
        let (effects, effects_error) =
            match EffectRuntime::open_or_create(effects_root, configured_surfaces(&cfg.surfaces)) {
                Ok(runtime) => (Some(Arc::new(runtime)), None),
                Err(error) => (None, Some(error.to_string())),
            };
        Self::new_at_with_effects(path, cfg, ConfigReading::default(), effects, effects_error)
    }

    fn new_at_with_effects(
        path: PathBuf,
        mut cfg: config::Config,
        reading: ConfigReading,
        effects: Option<Arc<EffectRuntime>>,
        effects_error: Option<String>,
    ) -> Result<Self, String> {
        let config_dir = path
            .parent()
            .ok_or_else(|| "configuration parent path unavailable".to_owned())?;
        let (modules, modules_error) = match ModuleLibrary::open_or_create(
            config_dir.join("modules"),
            registry_config::built_in_module_ids(&loof_registry::Registry.to_json()),
        ) {
            Ok(library) => (Some(library), None),
            Err(error) => (None, Some(error.to_string())),
        };
        let (mut themes, themes_error) =
            match ThemeLibrary::open_or_seed(config_dir.join("themes"), BTreeMap::new()) {
                Ok(themes) => (Some(themes), None),
                Err(error) => (None, Some(error)),
            };
        // A Theme that has just migrated to format 14 hands over how it made the popups move: that
        // is the Effect Popup motion's now.
        if let Some(removed) = themes.as_mut().and_then(ThemeLibrary::take_surface_motion) {
            crate::surface_motion::hand_over(effects.as_deref(), &removed);
        }
        let setups = SetupLibrary::new(config_dir.join("setups"));
        // The style of an instance, once a file of its own, is a layer of the library now.
        // The configuration is only rewritten when Settings may write it at all.
        let rewrite_config = reading.read_only.is_none()
            && reading.fallback.is_none()
            && reading.set_aside.is_empty();
        let migration_problems = match themes.as_mut() {
            Some(themes) => {
                let mut problems = instance_looks::migrate(&path, &mut cfg, themes, rewrite_config);
                // The artwork of the Start and System menu buttons is a Theme key now, in the
                // layer of the instance that holds the button. After the move above, which may
                // have made that layer already.
                problems.extend(module_designs::migrate(
                    &path,
                    &mut cfg,
                    themes,
                    rewrite_config,
                ));
                // The settings of the bundled Effects move into the active Theme
                // and the layers, once. After the moves above, which may have made those layers.
                if let Some(effects) = effects.as_deref() {
                    problems.extend(crate::effects_in_theme::migrate(effects, themes));
                }
                problems
            }
            None => {
                for surface in &mut cfg.surfaces {
                    surface.look = None;
                }
                Vec::new()
            }
        };
        for problem in &migration_problems {
            eprintln!("[loof-core] {problem}");
        }
        let announced_saving = Mutex::new(cfg.fullscreen_saving().to_owned());
        let announced_modifier = Mutex::new(cfg.customize_modifier().to_owned());
        Ok(Self {
            document: Mutex::new(SettingsDocument {
                revision: revision_at(&path, &cfg),
                running: cfg.clone(),
                config: cfg,
                config_fallback: reading.fallback,
                config_set_aside: reading.set_aside,
                config_read_only: reading.read_only,
                themes,
                themes_error,
                migration_problems,
            }),
            path,
            effects,
            effects_error,
            modules,
            modules_error,
            setups,
            theme_preview: Mutex::new(None),
            config_preview: Mutex::new(None),
            seated_arrivals: Mutex::new(Vec::new()),
            announced_saving,
            announced_modifier,
        })
    }

    /// The Effects runtime of this state, for the routing tests (`ws.rs`) that must share it with
    /// `ServerConfig::effect_runtime`, as the core does.
    #[cfg(test)]
    pub(crate) fn effect_runtime(&self) -> Option<Arc<EffectRuntime>> {
        self.effects.clone()
    }

    pub(crate) fn snapshot(&self) -> Result<ToUi, String> {
        let document = self
            .document
            .lock()
            .map_err(|_| "Settings state lock poisoned".to_owned())?;
        let mut appearance = appearance_snapshot_with_themes(
            document.themes.as_ref(),
            document.themes_error.as_deref(),
        );
        if let Some(object) = appearance.as_object_mut() {
            object.insert("material_support".to_owned(), material_support_snapshot());
            // The Setups of the library: the user's, then the ones gloof ships.
            object.insert(
                "setups".to_owned(),
                serde_json::to_value(self.setups.entries()).unwrap_or_else(|_| json!([])),
            );
            // Why the move of the old files of the instances could not be whole. The layers
            // themselves are the library's, with their values.
            object.insert(
                "instance_problems".to_owned(),
                json!(instance_problems(&document)),
            );
        }
        let effects = self.effects_snapshot(&document.config);
        let modules = self.modules_snapshot();
        let registry = self.registry_snapshot()?;
        let mut config = document.config.clone();
        config.remove_deprecated_notification_material();
        config.remove_former_module_options();
        Ok(ToUi::SettingsSnapshot {
            revision: document.revision.clone(),
            config: serde_json::to_value(config).map_err(|error| error.to_string())?,
            registry,
            appearance,
            monitors: monitor_choices(),
            effects,
            modules,
            config_load: loof_ipc::settings::ConfigLoad {
                fallback: document.config_fallback.clone(),
                set_aside: document.config_set_aside.clone(),
                read_only: document.config_read_only.clone(),
            },
        })
    }

    /// The surface declarations of the running configuration, as the handshake sends their
    /// Modules (`config::surface_payload`): what a live save pushes. `None` when its
    /// surfaces cannot be resolved.
    pub(crate) fn running_surfaces(&self) -> Option<Vec<(SurfaceId, Value)>> {
        let document = self.document.lock().ok()?;
        let surfaces = document.running.effective_surfaces().ok()?;
        Some(
            surfaces
                .iter()
                .map(|surface| (surface.surface_id(), config::surface_payload(surface)))
                .collect(),
        )
    }

    /// The effective surfaces of the running configuration, whose geometry a Save may have moved
    /// since the start: what a relaunched host seats. `None` when they cannot be resolved.
    pub(crate) fn running_surface_configs(&self) -> Option<Vec<config::SurfaceConfig>> {
        let document = self.document.lock().ok()?;
        document.running.effective_surfaces().ok()
    }

    /// The directory of the Theme library, `None` when the library is unavailable.
    pub(crate) fn themes_root(&self) -> Option<PathBuf> {
        let document = self.document.lock().ok()?;
        document
            .themes
            .as_ref()
            .map(|themes| themes.root().to_path_buf())
    }

    /// The names of the shipped Themes and layers with a new version waiting for an answer.
    pub(crate) fn theme_updates_waiting(&self) -> Option<Vec<String>> {
        let document = self.document.lock().ok()?;
        document.themes.as_ref().map(ThemeLibrary::updates_waiting)
    }

    /// The shipped Themes and layers with a new version waiting, with that version.
    pub(crate) fn theme_updates_waiting_versions(
        &self,
    ) -> Option<Vec<loof_ipc::update::ThemeWaiting>> {
        let document = self.document.lock().ok()?;
        document
            .themes
            .as_ref()
            .map(ThemeLibrary::updates_waiting_versions)
    }

    pub(crate) fn handle_command(&self, method: &str, params: &Value) -> Result<Value, RpcError> {
        use loof_ipc::settings::method;
        match method {
            method::VALIDATE => self.validate_command(params),
            method::SAVE => {
                let mut facts = save_activity::SaveFacts::default();
                let outcome = self.save_command(params, &mut facts);
                save_activity::note_save(params, &outcome, facts);
                outcome
            }
            method::RELOAD => self.reload_command(),
            method::LAYOUT_DEFAULT => default_layout_command(),
            method::MONITORS => Ok(monitor_choices()),
            method::THEME_ACTIVATE => self.activate_theme_command(params),
            method::THEME_RESTORE => self.restore_theme_command(params),
            method::THEME_BRING_BACK => self.bring_back_themes_command(params),
            method::THEME_LAYER_TOGGLE => self.toggle_theme_layer_command(params),
            method::THEME_DUPLICATE => self.duplicate_theme_command(params),
            method::THEME_DELETE => self.delete_theme_command(params),
            method::THEME_EXPORT => self.export_theme_command(params),
            method::THEME_IMPORT => self.import_theme_command(params),
            method::EFFECT_INSPECT => self.inspect_effect_command(params),
            method::EFFECT_EXPORT => self.export_effect_command(params),
            method::EFFECT_DUPLICATE => self.duplicate_effect_command(params),
            loof_ipc::setup::method::INSPECT => self.inspect_setup_command(params),
            loof_ipc::setup::method::IMPORT => self.import_setup_command(params),
            loof_ipc::setup::method::EXPORT => self.export_setup_command(params),
            loof_ipc::setup::method::DELETE => self.delete_setup_command(params),
            method::MODULE_IMPORT => self.import_module_command(params),
            method::MODULE_DELETE => self.delete_module_command(params),
            _ => Err(rpc_error(
                -32601,
                format!("unknown Settings method: {method}"),
            )),
        }
    }

    fn validate_command(&self, params: &Value) -> Result<Value, RpcError> {
        let registry = self
            .registry_snapshot()
            .map_err(|error| rpc_error(-32017, error))?;
        let (_, issues) = parse_and_validate(params.get("config").cloned(), Some(&registry));
        Ok(json!({ "valid": issues.is_empty(), "issues": issues }))
    }

    fn modules_snapshot(&self) -> Value {
        let Some(library) = &self.modules else {
            return json!({
                "available": false,
                "reason": self.modules_error.as_deref().unwrap_or("Module library unavailable")
            });
        };
        match library.snapshot() {
            Ok(snapshot) => {
                let mut value = serde_json::to_value(snapshot).unwrap_or_else(
                    |error| json!({ "available": false, "reason": error.to_string() }),
                );
                if let Some(object) = value.as_object_mut() {
                    object.insert("available".to_owned(), Value::Bool(true));
                }
                value
            }
            Err(error) => json!({ "available": false, "reason": error.to_string() }),
        }
    }

    /// The registry JSON sent to Settings, extended with every installed Module's own fragment
    /// (replaces `config_schema_snapshot`/`extend_config_schema`: there is one
    /// schema-shaped value now, not a Theme registry and a separate config schema).
    fn registry_snapshot(&self) -> Result<Value, String> {
        let registry = loof_registry::Registry.to_json();
        let Some(library) = &self.modules else {
            return Ok(registry);
        };
        let snapshot = library.snapshot().map_err(|error| error.to_string())?;
        registry_config::extend_registry_json(&registry, &snapshot)
            .map_err(|error| error.to_string())
    }

    /// What the Setup commands read: the saved configuration, the libraries, the screens of this
    /// machine. Built under the Settings lock by the caller.
    fn setup_env<'a>(
        &'a self,
        document: &'a SettingsDocument,
        registry: &'a Value,
        screens: &'a MachineScreens,
        app_version: &'a str,
        user_name: Option<&'a str>,
    ) -> setups::Env<'a> {
        setups::Env {
            library: &self.setups,
            config: &document.config,
            registry,
            themes: document.themes.as_ref(),
            effects: self.effects.as_deref(),
            screens,
            app_version,
            wallpaper: &read_wallpaper,
            user_name,
        }
    }

    /// `settings.setup.inspect`: what an archive, or a Setup of the library, holds. Writes nothing.
    fn inspect_setup_command(&self, params: &Value) -> Result<Value, RpcError> {
        let request = serde_json::from_value(params.clone())
            .map_err(|error| rpc_error(-32602, format!("invalid Setup request: {error}")))?;
        let registry = self
            .registry_snapshot()
            .map_err(|error| rpc_error(-32017, error))?;
        let screens = MachineScreens::detect();
        let app_version = installed_app_version();
        let document = self
            .document
            .lock()
            .map_err(|_| rpc_error(-32000, "Settings state lock poisoned"))?;
        let env = self.setup_env(&document, &registry, &screens, &app_version, None);
        let result = setups::inspect(&env, request).map_err(setups::Failure::into_rpc)?;
        serde_json::to_value(result).map_err(|error| rpc_error(-32000, error.to_string()))
    }

    /// `settings.setup.import`: keeps the archive in the library and installs the Themes and
    /// Effects it embeds. The desktop does not change: trying a Setup on is a draft of Settings.
    fn import_setup_command(&self, params: &Value) -> Result<Value, RpcError> {
        let request = serde_json::from_value(params.clone())
            .map_err(|error| rpc_error(-32602, format!("invalid Setup request: {error}")))?;
        let registry = self
            .registry_snapshot()
            .map_err(|error| rpc_error(-32017, error))?;
        let screens = MachineScreens::detect();
        let app_version = installed_app_version();
        let mut document = self
            .document
            .lock()
            .map_err(|_| rpc_error(-32000, "Settings state lock poisoned"))?;
        let plan = {
            let env = self.setup_env(&document, &registry, &screens, &app_version, None);
            setups::plan_import(&env, request).map_err(setups::Failure::into_rpc)?
        };
        let mut result = setups::apply_import(
            &self.setups,
            document.themes.as_mut(),
            self.effects.as_deref(),
            plan,
        )
        .map_err(setups::Failure::into_rpc)?;
        if !result.installed.is_empty() {
            result.appearance = Some(appearance_snapshot_with_themes(
                document.themes.as_ref(),
                document.themes_error.as_deref(),
            ));
            result.effects = Some(self.effects_snapshot(&document.config));
        }
        serde_json::to_value(result).map_err(|error| rpc_error(-32000, error.to_string()))
    }

    /// `settings.setup.export`: the **saved** desktop as a `.gloof-setup` archive, and in the
    /// library if asked. A draft of Settings is not part of it.
    fn export_setup_command(&self, params: &Value) -> Result<Value, RpcError> {
        let request = serde_json::from_value(params.clone())
            .map_err(|error| rpc_error(-32602, format!("invalid Setup request: {error}")))?;
        let registry = self
            .registry_snapshot()
            .map_err(|error| rpc_error(-32017, error))?;
        let screens = MachineScreens::detect();
        let app_version = installed_app_version();
        let user_name = std::env::var("USERNAME").ok();
        let document = self
            .document
            .lock()
            .map_err(|_| rpc_error(-32000, "Settings state lock poisoned"))?;
        // The configuration in memory is gloof's fallback, not the user's: it would be a Setup of
        // defaults.
        if document.config_fallback.is_some() {
            return Err(rpc_error(
                loof_ipc::setup::ERROR_CODE as i32,
                "gloof.toml was not loaded, so there is no saved desktop to share",
            ));
        }
        let env = self.setup_env(
            &document,
            &registry,
            &screens,
            &app_version,
            user_name.as_deref(),
        );
        let result = setups::export(&env, request).map_err(setups::Failure::into_rpc)?;
        serde_json::to_value(result).map_err(|error| rpc_error(-32000, error.to_string()))
    }

    /// `settings.setup.delete`: removes a Setup of the library. The Themes and Effects it
    /// installed stay.
    fn delete_setup_command(&self, params: &Value) -> Result<Value, RpcError> {
        let request = serde_json::from_value(params.clone())
            .map_err(|error| rpc_error(-32602, format!("invalid Setup request: {error}")))?;
        let result = setups::delete(&self.setups, request).map_err(setups::Failure::into_rpc)?;
        serde_json::to_value(result).map_err(|error| rpc_error(-32000, error.to_string()))
    }

    /// The safety net before a save: a copy of the files that say what the desktop is,
    /// so that a `Keep` can be undone after the save, which `Discard` cannot. Bounded and
    /// deduplicated by the library; a failure is logged and never stops the save.
    fn snapshot_state_before_save(&self) {
        let Some(directory) = self.path.parent() else {
            return;
        };
        let sources = [
            ("gloof.toml", self.path.clone()),
            ("themes.toml", directory.join("themes").join("library.toml")),
            (
                "effects.toml",
                directory.join("effects").join("library.toml"),
            ),
        ];
        if let Err(error) = self.setups.snapshot_state(&sources) {
            eprintln!("[loof-core] the snapshot before the save could not be taken: {error}");
        }
    }

    fn import_module_command(&self, params: &Value) -> Result<Value, RpcError> {
        let library = self.modules.as_ref().ok_or_else(|| {
            rpc_error(
                -32017,
                self.modules_error
                    .clone()
                    .unwrap_or_else(|| "Module library unavailable".to_owned()),
            )
        })?;
        let import = serde_json::from_value::<ModuleArchiveImport>(params.clone())
            .map_err(|error| rpc_error(-32602, format!("invalid Module archive: {error}")))?;
        let document = self
            .document
            .lock()
            .map_err(|_| rpc_error(-32000, "Settings state lock poisoned"))?;
        let snapshot = library
            .import(&import, &document.config)
            .map_err(|error| rpc_error(-32017, error.to_string()))?;
        drop(document);
        let registry =
            registry_config::extend_registry_json(&loof_registry::Registry.to_json(), &snapshot)
                .map_err(|error| rpc_error(-32017, error.to_string()))?;
        Ok(json!({
            "status": "imported",
            "restart_required": true,
            "modules": module_snapshot_value(snapshot),
            "registry": registry
        }))
    }

    fn delete_module_command(&self, params: &Value) -> Result<Value, RpcError> {
        let id = params
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| rpc_error(-32602, "missing string `id`"))?;
        let library = self.modules.as_ref().ok_or_else(|| {
            rpc_error(
                -32017,
                self.modules_error
                    .clone()
                    .unwrap_or_else(|| "Module library unavailable".to_owned()),
            )
        })?;
        let document = self
            .document
            .lock()
            .map_err(|_| rpc_error(-32000, "Settings state lock poisoned"))?;
        let snapshot = library
            .delete(id, &document.config)
            .map_err(|error| rpc_error(-32017, error.to_string()))?;
        drop(document);
        let registry =
            registry_config::extend_registry_json(&loof_registry::Registry.to_json(), &snapshot)
                .map_err(|error| rpc_error(-32017, error.to_string()))?;
        Ok(json!({
            "status": "deleted",
            "module_id": id,
            "modules": module_snapshot_value(snapshot),
            "registry": registry
        }))
    }

    /// The Effect library as Settings shows it, against the surfaces `config` declares.
    fn effects_snapshot(&self, config: &config::Config) -> Value {
        let Some(runtime) = &self.effects else {
            return json!({
                "available": false,
                "reason": self.effects_error.as_deref().unwrap_or("Effect library unavailable")
            });
        };
        match runtime.snapshot_in(&effect_surfaces(runtime, config)) {
            Ok(snapshot) => {
                let mut value = serde_json::to_value(snapshot).unwrap_or_else(
                    |error| json!({ "available": false, "reason": error.to_string() }),
                );
                if let Some(object) = value.as_object_mut() {
                    object.insert("available".to_owned(), Value::Bool(true));
                }
                value
            }
            Err(error) => json!({ "available": false, "reason": error.to_string() }),
        }
    }

    fn inspect_effect_command(&self, params: &Value) -> Result<Value, RpcError> {
        let runtime = self.effects.as_ref().ok_or_else(|| {
            rpc_error(
                -32016,
                self.effects_error
                    .clone()
                    .unwrap_or_else(|| "Effect library unavailable".to_owned()),
            )
        })?;
        let import = serde_json::from_value::<EffectArchiveImport>(params.clone())
            .map_err(|error| rpc_error(-32602, format!("invalid Effect archive: {error}")))?;
        let (effect, warnings) = runtime
            .inspect_archive(&import)
            .map_err(|error| rpc_error(-32016, error.to_string()))?;
        // A legacy `.gloof-effect` archive (`effect.toml` + CSS) is converted to the
        // values-based format on the fly; `warnings` lists whatever that conversion could not
        // translate (free selectors, non-custom properties, unknown variables) — never silently
        // dropped, surfaced through this same preview response Settings already reads.
        Ok(json!({ "status": "valid", "effect": effect, "warnings": warnings }))
    }

    fn effect_library(&self) -> Result<&EffectRuntime, RpcError> {
        self.effects.as_deref().ok_or_else(|| {
            rpc_error(
                -32016,
                self.effects_error
                    .clone()
                    .unwrap_or_else(|| "Effect library unavailable".to_owned()),
            )
        })
    }

    /// `settings.effect.export`: an installed package as the `.gloof-effect` archive
    /// `settings.effect.inspect` reads back. Nothing is written by the core.
    fn export_effect_command(&self, params: &Value) -> Result<Value, RpcError> {
        let effect_id = params
            .get("effect_id")
            .and_then(Value::as_str)
            .ok_or_else(|| rpc_error(-32602, "missing string `effect_id`"))?;
        let (filename, bytes) = self
            .effect_library()?
            .export_archive(effect_id)
            .map_err(|error| rpc_error(-32016, error.to_string()))?;
        Ok(json!({
            "status": "exported",
            "filename": filename,
            "archive_base64": BASE64_STANDARD.encode(bytes)
        }))
    }

    /// `settings.effect.duplicate`: a new package copied from an installed one, applied at
    /// once, assigned nowhere. Answers the new id and the Effect library, so Settings follows the
    /// new revision without touching its Effects draft.
    fn duplicate_effect_command(&self, params: &Value) -> Result<Value, RpcError> {
        let effect_id = params
            .get("effect_id")
            .and_then(Value::as_str)
            .ok_or_else(|| rpc_error(-32602, "missing string `effect_id`"))?;
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| rpc_error(-32602, "missing string `name`"))?;
        let duplicate_id = self
            .effect_library()?
            .duplicate(effect_id, name)
            .map_err(|error| rpc_error(-32016, error.to_string()))?;
        let document = self
            .document
            .lock()
            .map_err(|_| rpc_error(-32000, "Settings state lock poisoned"))?;
        Ok(json!({
            "status": "duplicated",
            "effect_id": duplicate_id,
            "effects": self.effects_snapshot(&document.config)
        }))
    }

    fn save_command(
        &self,
        params: &Value,
        facts: &mut save_activity::SaveFacts,
    ) -> Result<Value, RpcError> {
        let config_changed = params
            .get("config_changed")
            .and_then(Value::as_bool)
            .unwrap_or_else(|| params.get("config").is_some());
        let appearance_params = params.get("appearance");
        let effect_draft = params
            .get("effects")
            .cloned()
            .map(serde_json::from_value::<EffectDraft>)
            .transpose()
            .map_err(|error| rpc_error(-32602, format!("invalid Effects draft: {error}")))?;
        let composition = params
            .get("composition")
            .filter(|value| !value.is_null())
            .cloned()
            .map(serde_json::from_value::<CompositionDraft>)
            .transpose()
            .map_err(|error| rpc_error(-32602, format!("invalid composition: {error}")))?;
        // The layers this save writes, by identifier: the document of each, whatever it
        // targets, in the same transaction as the rest.
        let layer_writes: BTreeMap<String, LayerWrite> = params
            .get("layers")
            .filter(|value| !value.is_null())
            .cloned()
            .map(serde_json::from_value)
            .transpose()
            .map_err(|error| rpc_error(-32602, format!("invalid layers: {error}")))?
            .unwrap_or_default();
        // The answers this save gives to the updates of shipped Themes and layers (amendment
        // of 10 November 2026): the reference moves, and the document and the `before` file with it,
        // in the same transaction as the rest.
        let theme_updates: BTreeMap<String, ThemeUpdateRequest> = params
            .get("theme_updates")
            .filter(|value| !value.is_null())
            .cloned()
            .map(serde_json::from_value)
            .transpose()
            .map_err(|error| rpc_error(-32602, format!("invalid theme_updates: {error}")))?
            .unwrap_or_default();
        let touches_config = config_changed;
        if let Some(composition) = &composition {
            if composition.base.is_none()
                && composition.layers.is_none()
                && composition.targets.is_none()
                && composition.effects.is_none()
            {
                return Err(rpc_error(
                    -32602,
                    "composition is empty: give `base`, `layers`, `targets` and/or `effects`",
                ));
            }
            if composition.effects.is_some() && effect_draft.is_some() {
                return Err(rpc_error(
                    -32602,
                    "`composition.effects` and `effects` are mutually exclusive",
                ));
            }
        }
        // The composition's Effects go through the very same preflight, transaction and rollback as
        // the `effects` draft; only the path reported in issues differs.
        let effects_path = if effect_draft.is_none() {
            "$.composition.effects"
        } else {
            "$.effects"
        };
        let effect_draft = effect_draft.or_else(|| {
            composition
                .as_ref()
                .and_then(|composition| composition.effects.as_ref())
                .map(|effects| EffectDraft {
                    expected_revision: effects.expected_revision.clone(),
                    assignments: effects.assignments.clone(),
                    imports: Vec::new(),
                    deletions: Vec::new(),
                })
        });
        if !config_changed
            && appearance_params.is_none()
            && effect_draft.is_none()
            && composition.is_none()
            && layer_writes.is_empty()
            && theme_updates.is_empty()
        {
            return Err(rpc_error(-32602, "nothing to save"));
        }
        let registry = self
            .registry_snapshot()
            .map_err(|error| rpc_error(-32017, error))?;
        let (candidate, issues) = if config_changed {
            parse_and_validate(params.get("config").cloned(), Some(&registry))
        } else {
            (None, Vec::new())
        };
        if !issues.is_empty() {
            return Ok(json!({ "status": "invalid", "saved": false, "issues": issues }));
        }
        let expected_revision = if config_changed {
            Some(
                params
                    .get("expected_revision")
                    .and_then(Value::as_str)
                    .ok_or_else(|| rpc_error(-32602, "missing string `expected_revision`"))?,
            )
        } else {
            None
        };

        // Keep every preflight and write under one Settings lock. External edits remain protected by
        // per-file content revisions; two Settings windows cannot both win with one snapshot.
        let mut document = self
            .document
            .lock()
            .map_err(|_| rpc_error(-32000, "Settings state lock poisoned"))?;
        // The revision hashes the file, not the fallback in memory: without this refusal a save
        // would pass the conflict check and replace the user's file with defaults.
        if touches_config && let Some(reason) = document.config_read_only.as_ref() {
            return Ok(json!({
                "status": "invalid",
                "saved": false,
                "issues": [issue(
                    "$",
                    "read_only",
                    format!(
                        "{reason}. Settings does not save the configuration; run this build with a named profile to edit one."
                    ),
                )]
            }));
        }
        if touches_config && let Some(reason) = document.config_fallback.as_ref() {
            return Ok(json!({
                "status": "invalid",
                "saved": false,
                "issues": [issue(
                    "$",
                    "preserved",
                    format!(
                        "gloof.toml was not loaded ({reason}); it is preserved and Settings will not overwrite it. Fix or restore the file, then reload."
                    ),
                )]
            }));
        }
        // A configuration whose every change applies without a restart is pushed to the running
        // surfaces instead.
        let applies_live = candidate.as_ref().is_some_and(|candidate| {
            differs_only_by_live_options(
                &document.running,
                candidate,
                &registry_config::live_options(&registry),
            )
        });
        let current_revision = revision_at(&self.path, &document.config);
        if expected_revision.is_some_and(|expected| expected != current_revision) {
            return Ok(json!({
                "status": "conflict",
                "saved": false,
                "conflict_target": "config",
                "current_revision": current_revision,
                "issues": []
            }));
        }

        let write_config = config_changed;

        if let Some(draft) = effect_draft.as_ref() {
            let runtime = self.effects.as_ref().ok_or_else(|| {
                rpc_error(
                    -32016,
                    self.effects_error
                        .clone()
                        .unwrap_or_else(|| "Effect library unavailable".to_owned()),
                )
            })?;
            // The surfaces the same save writes, not the ones the core runs on.
            let surfaces = effect_surfaces(runtime, candidate.as_ref().unwrap_or(&document.config));
            match runtime.validate_draft_in(draft, &surfaces) {
                Ok(()) => {}
                Err(EffectError::Stale { current_revision }) => {
                    return Ok(json!({
                        "status": "conflict",
                        "saved": false,
                        "conflict_target": "effects",
                        "current_effects_revision": current_revision,
                        "issues": []
                    }));
                }
                Err(EffectError::Conflict(conflicts)) => {
                    return Ok(json!({
                        "status": "invalid",
                        "saved": false,
                        "issues": [issue(effects_path, "conflict", "Two active Effects own the same zone on one surface")],
                        "effect_conflicts": conflicts
                    }));
                }
                Err(error) => {
                    return Ok(json!({
                        "status": "invalid",
                        "saved": false,
                        "issues": [issue(effects_path, "invalid", error.to_string())]
                    }));
                }
            }
        }

        // Validate the candidate composition against the installed documents before anything is
        // written, so an incoherent one is refused whole with stable `$.composition.*` issues.
        //
        // The composition a save leaves is the base, the active layers in order and the table
        // of their targets. The client's, or the saved one; a target whose instance the saved
        // configuration no longer has is taken out of it (a deleted or renamed instance, in the same
        // transaction), and a layer left without target goes inactive and stays in the library; then
        // the styles of the instances are written in their layers, which the plan appends or removes.
        let composition_requested = composition.as_ref().is_some_and(|composition| {
            composition.base.is_some()
                || composition.layers.is_some()
                || composition.targets.is_some()
        });
        let (prepared_composition, effective_composition, layer_plan) = if composition_requested
            || !layer_writes.is_empty()
            || config_changed
        {
            let themes = document.themes.as_ref().ok_or_else(|| {
                rpc_error(
                    -32015,
                    document
                        .themes_error
                        .clone()
                        .unwrap_or_else(|| "Theme library unavailable".to_owned()),
                )
            });
            match themes {
                // Nothing in the request needs the library: a save of the configuration alone
                // does not fail because it is unavailable.
                Err(_) if !composition_requested && layer_writes.is_empty() => (None, None, None),
                Err(error) => return Err(error),
                Ok(themes) => {
                    let wanted = composition.as_ref();
                    if composition_requested {
                        let issues = composition_issues(
                            themes,
                            "$.composition",
                            wanted.and_then(|composition| composition.base.as_deref()),
                            wanted.and_then(|composition| composition.layers.as_deref()),
                            wanted.and_then(|composition| composition.targets.as_ref()),
                            &layer_writes::pending(themes, &layer_writes),
                        );
                        if !issues.is_empty() {
                            return Ok(
                                json!({ "status": "invalid", "saved": false, "issues": issues }),
                            );
                        }
                    }
                    let base = wanted
                        .and_then(|composition| composition.base.clone())
                        .unwrap_or_else(|| themes.active_id().to_owned());
                    let mut layers = wanted
                        .and_then(|composition| composition.layers.clone())
                        .unwrap_or_else(|| themes.active_layer_ids().to_vec());
                    let mut targets = wanted
                        .and_then(|composition| composition.targets.clone())
                        .unwrap_or_else(|| themes.layer_targets().clone());
                    let plan = if layer_writes.is_empty() {
                        None
                    } else {
                        match layer_writes::plan(
                            themes,
                            layers.clone(),
                            targets.clone(),
                            &layer_writes,
                        ) {
                            Ok(plan) => {
                                layers.clone_from(&plan.layers);
                                targets.clone_from(&plan.targets);
                                Some(plan)
                            }
                            Err(PlanError::Conflict { id, current }) => {
                                return Ok(json!({
                                    "status": "conflict",
                                    "saved": false,
                                    "conflict_target": "layer",
                                    "conflict_layer": id,
                                    "current_layer_revision": current,
                                    "issues": []
                                }));
                            }
                            Err(PlanError::Invalid(message)) => {
                                return Ok(json!({
                                    "status": "invalid",
                                    "saved": false,
                                    "issues": [issue("$.layers", "invalid", message)]
                                }));
                            }
                        }
                    };
                    let surfaces = surface_names_of(candidate.as_ref().unwrap_or(&document.config));
                    layer_writes::settle(&mut layers, &mut targets, &surfaces);
                    // The shipped layers this save removes are remembered as removed, in the very
                    // write of the composition.
                    let dismissed = plan
                        .as_ref()
                        .map(|plan| plan.dismissed.clone())
                        .unwrap_or_default();
                    let prepared = themes
                        .prepare_composition(&base, &layers, &targets, &dismissed)
                        .map_err(|error| rpc_error(-32015, error))?;
                    (prepared, Some((base, layers, targets)), plan)
                }
            }
        } else {
            (None, None, None)
        };

        // The ThemeProfile write **is** the persistence — no more surgical CSS
        // rewrite (`prepare_appearance`), no more separate "appearance" transactional leg. A base
        // Theme and a layer both go through `prepare_update`, whose own revision check against
        // the stored profile now covers what a CSS-content-hash conflict check used to.
        let (prepared_theme, prepared_theme_values, appearance_is_active) =
            if let Some(appearance) = appearance_params {
                let expected = appearance
                    .get("expected_revision")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        rpc_error(-32602, "missing string `appearance.expected_revision`")
                    })?;
                let themes = document.themes.as_ref().ok_or_else(|| {
                    rpc_error(
                        -32015,
                        document
                            .themes_error
                            .clone()
                            .unwrap_or_else(|| "Theme library unavailable".to_owned()),
                    )
                })?;
                // With a candidate composition, "the active Theme" is its base and "active" means
                // part of it: this save leaves the library in exactly that state.
                let (effective_base, effective_layers) = match &effective_composition {
                    Some((base, layers, _)) => (base.as_str(), layers.as_slice()),
                    None => (themes.active_id(), themes.active_layer_ids()),
                };
                let theme_id = appearance
                    .get("theme_id")
                    .and_then(Value::as_str)
                    .unwrap_or(effective_base);
                if !themes.contains(theme_id) {
                    return Err(rpc_error(-32602, format!("unknown Theme `{theme_id}`")));
                }
                // The Theme protocol is id-keyed end to end —
                // `submitted` is already canonical registry ids, no more `theme_keys` translation
                // at this boundary.
                let submitted: BTreeMap<String, String> = serde_json::from_value(
                    appearance.get("values").cloned().unwrap_or(Value::Null),
                )
                .map_err(|_| {
                    rpc_error(
                        -32602,
                        "appearance values must be an object of string tokens",
                    )
                })?;
                // A base Theme's document used to be
                // merged onto `resolved_profile_values(theme_id)` — the Theme's OWN last-saved
                // sparse document, read straight off disk — before persisting `submitted`. Any id
                // the client's draft genuinely dropped (the Simple editor's ↺ removes exactly one
                // key from `appearanceDraft`) was therefore silently restored
                // from that stale baseline, for every param kind alike (a literal foundation, an
                // alias-inherited one, an ordinary Bar param — nothing about this merge was
                // id-specific). `appearanceDraft` is the client's own continuously-maintained,
                // already-complete sparse document (every `loofThemeEngine` call rewrites it whole,
                // never a partial patch) — exactly what a layer's own `submitted` already was taken
                // to be verbatim (the `is_layer` branch this used to special-case away from). A
                // base Theme deserves the same trust: persist `submitted` as-is, the one behavior
                // that actually keeps a Theme document sparse (see
                // `ThemeLibrary::resolved_profile_values`'s own doc comment).
                let id_values = submitted;
                validate_theme_ids_against_registry(&id_values)
                    .map_err(|error| rpc_error(-32015, error))?;
                let is_active =
                    theme_id == effective_base || effective_layers.iter().any(|id| id == theme_id);
                let prepared_theme = match themes.prepare_update(
                    theme_id,
                    Some(expected),
                    appearance.get("name").and_then(Value::as_str),
                    appearance.get("description").and_then(Value::as_str),
                    id_values.clone(),
                    true,
                ) {
                    Ok(prepared_theme) => prepared_theme,
                    Err(error) if error.starts_with("conflict:") => {
                        return Ok(json!({
                            "status": "conflict",
                            "saved": false,
                            "conflict_target": "theme",
                            "current_appearance_revision": error.trim_start_matches("conflict:"),
                            "issues": []
                        }));
                    }
                    Err(error) => return Err(rpc_error(-32015, error)),
                };
                (Some(prepared_theme), Some(id_values), is_active)
            } else {
                (None, None, false)
            };

        // What the answers to the updates write: the references they move, the `before` files, the
        // documents the core prepares itself, and the version the documents this save writes take.
        let mut prepared_references: Vec<PreparedReference> = Vec::new();
        let mut prepared_befores: Vec<PreparedBefore> = Vec::new();
        let mut update_docs: Vec<PreparedThemeProfile> = Vec::new();
        let mut update_versions: BTreeMap<String, String> = BTreeMap::new();
        if !theme_updates.is_empty() {
            let themes = document.themes.as_ref().ok_or_else(|| {
                rpc_error(
                    -32015,
                    document
                        .themes_error
                        .clone()
                        .unwrap_or_else(|| "Theme library unavailable".to_owned()),
                )
            })?;
            for (id, request) in &theme_updates {
                let writes_document = prepared_theme
                    .as_ref()
                    .is_some_and(|theme| theme.id() == id)
                    || layer_plan
                        .as_ref()
                        .is_some_and(|plan| plan.written.iter().any(|doc| doc.id() == id));
                match themes.prepare_theme_update(
                    id,
                    request.answer,
                    &request.use_shipped,
                    writes_document,
                ) {
                    Ok(prepared) => {
                        prepared_references.push(prepared.reference);
                        prepared_befores.extend(prepared.before);
                        update_docs.extend(prepared.document);
                        if let Some(version) = prepared.document_version {
                            update_versions.insert(id.clone(), version);
                        }
                    }
                    Err(message) => {
                        return Ok(json!({
                            "status": "invalid",
                            "saved": false,
                            "issues": [issue("$.theme_updates", "invalid", message)]
                        }));
                    }
                }
            }
        }
        let at_the_shipped_version = |doc: PreparedThemeProfile| match update_versions.get(doc.id())
        {
            Some(version) => doc.with_version(version),
            None => Ok(doc),
        };
        let prepared_theme = prepared_theme
            .map(at_the_shipped_version)
            .transpose()
            .map_err(|error| rpc_error(-32015, error))?;
        let layer_plan = match layer_plan {
            Some(mut plan) => {
                plan.written = plan
                    .written
                    .into_iter()
                    .map(at_the_shipped_version)
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|error| rpc_error(-32015, error))?;
                Some(plan)
            }
            None => None,
        };

        let config_body = if let Some(candidate) = candidate.as_ref() {
            Some(config::serialize_document(candidate).map_err(|error| {
                rpc_error(
                    -32010,
                    format!("configuration serialization failed: {error}"),
                )
            })?)
        } else {
            None
        };
        let previous_config_body = write_config
            .then(|| std::fs::read_to_string(&self.path).ok())
            .flatten();
        // The file still holds the values the core set aside at load: keep a copy of it before the
        // save replaces them with what Settings shows.
        if write_config && !document.config_set_aside.is_empty() {
            let backup = config::backup_path(&self.path, "toml.set-aside.bak");
            if let Err(error) = std::fs::copy(&self.path, &backup) {
                return Ok(json!({
                    "status": "invalid",
                    "saved": false,
                    "issues": [issue(
                        "$",
                        "preserved",
                        format!(
                            "gloof.toml holds values the shell set aside and could not be backed up ({error}); Settings will not overwrite it."
                        ),
                    )]
                }));
            }
            eprintln!(
                "[loof-core] gloof.toml backed up before Settings replaces the values set aside: {}",
                backup.display()
            );
        }

        self.snapshot_state_before_save();
        if write_config && let Some(candidate) = candidate.as_ref() {
            facts.config = Some(save_activity::config_changes(&document.config, candidate));
        }
        // A save that takes a surface off the desktop leaves a line in the incident journal: if
        // one ever goes that nobody asked to remove, the journal says which save took it.
        if write_config
            && let Some(candidate) = candidate.as_ref()
            && let Some(details) = removed_surfaces(&document.config, candidate)
        {
            crate::diagnostics::record("save_removes_surfaces", details);
        }

        // Write order: the documents of the instance layers, the Theme document, composition
        // (`library.toml`), the removed layers, configuration, Effects. A document that goes is
        // removed after the composition stops naming it, so a cut never leaves the library naming a
        // layer that is not there. Each later failure restores every earlier write (`rollback_save`).
        let (planned_docs, planned_removals): (&[PreparedThemeProfile], &[PreparedThemeRemoval]) =
            match layer_plan.as_ref() {
                Some(plan) => (plan.written.as_slice(), plan.removed.as_slice()),
                None => (&[], &[]),
            };
        let themes_ref = document.themes.as_ref();
        if let Err(error) = write_layer_docs(themes_ref, planned_docs) {
            return Err(rpc_error(-32015, error));
        }
        if let Err(error) = write_layer_docs(themes_ref, &update_docs) {
            let failures = self.rollback_save(
                themes_ref,
                SaveUndo {
                    docs: planned_docs,
                    ..SaveUndo::default()
                },
            );
            return Err(save_failure(&error, &failures));
        }
        if let Some(theme) = prepared_theme.as_ref()
            && let Err(error) = document
                .themes
                .as_ref()
                .expect("a prepared Theme requires the library")
                .write_profile(theme)
        {
            let failures = self.rollback_save(
                themes_ref,
                SaveUndo {
                    docs: planned_docs,
                    updates: &update_docs,
                    ..SaveUndo::default()
                },
            );
            return Err(save_failure(&error, &failures));
        }
        if let Some(activation) = prepared_composition.as_ref()
            && let Err(error) = document
                .themes
                .as_ref()
                .expect("a prepared composition requires the library")
                .write_activation(activation)
        {
            let failures = self.rollback_save(
                themes_ref,
                SaveUndo {
                    theme: prepared_theme.as_ref(),
                    docs: planned_docs,
                    updates: &update_docs,
                    ..SaveUndo::default()
                },
            );
            return Err(save_failure(&error, &failures));
        }
        for removal in planned_removals {
            if let Err(error) = themes_ref
                .expect("a removal requires the library")
                .write_removal(removal)
            {
                let failures = self.rollback_save(
                    themes_ref,
                    SaveUndo {
                        theme: prepared_theme.as_ref(),
                        activation: prepared_composition.as_ref(),
                        docs: planned_docs,
                        updates: &update_docs,
                        removals: planned_removals,
                        ..SaveUndo::default()
                    },
                );
                return Err(save_failure(&error, &failures));
            }
        }
        for (written, reference) in prepared_references.iter().enumerate() {
            if let Err(error) = themes_ref
                .expect("an accepted update requires the library")
                .write_reference(reference)
            {
                let failures = self.rollback_save(
                    themes_ref,
                    SaveUndo {
                        theme: prepared_theme.as_ref(),
                        activation: prepared_composition.as_ref(),
                        docs: planned_docs,
                        updates: &update_docs,
                        removals: planned_removals,
                        references: &prepared_references[..=written],
                        ..SaveUndo::default()
                    },
                );
                return Err(save_failure(&error, &failures));
            }
        }
        for (written, before) in prepared_befores.iter().enumerate() {
            if let Err(error) = themes_ref
                .expect("an answered update requires the library")
                .write_before(before)
            {
                let failures = self.rollback_save(
                    themes_ref,
                    SaveUndo {
                        theme: prepared_theme.as_ref(),
                        activation: prepared_composition.as_ref(),
                        docs: planned_docs,
                        updates: &update_docs,
                        removals: planned_removals,
                        references: &prepared_references,
                        befores: &prepared_befores[..=written],
                        ..SaveUndo::default()
                    },
                );
                return Err(save_failure(&error, &failures));
            }
        }
        if let Some(body) = config_body.as_ref()
            && let Err(error) = config::write_atomic(&self.path, body)
        {
            let failures = self.rollback_save(
                themes_ref,
                SaveUndo {
                    theme: prepared_theme.as_ref(),
                    activation: prepared_composition.as_ref(),
                    docs: planned_docs,
                    updates: &update_docs,
                    removals: planned_removals,
                    references: &prepared_references,
                    befores: &prepared_befores,
                    ..SaveUndo::default()
                },
            );
            return Err(config_save_failure(&error.to_string(), &failures));
        }

        let effects_snapshot = if let Some(draft) = effect_draft.as_ref() {
            let runtime = self
                .effects
                .as_ref()
                .expect("an Effects draft was preflighted with an available runtime");
            let surfaces = effect_surfaces(runtime, candidate.as_ref().unwrap_or(&document.config));
            match runtime.save_draft_in(draft, &surfaces) {
                Ok(snapshot) => Some(snapshot),
                Err(error) => {
                    let failures = self.rollback_save(
                        document.themes.as_ref(),
                        SaveUndo {
                            config: write_config.then_some(previous_config_body.as_deref()),
                            theme: prepared_theme.as_ref(),
                            activation: prepared_composition.as_ref(),
                            docs: planned_docs,
                            updates: &update_docs,
                            removals: planned_removals,
                            references: &prepared_references,
                            befores: &prepared_befores,
                        },
                    );
                    if !failures.is_empty() {
                        return Err(rpc_error(
                            -32014,
                            format!(
                                "Effects save failed ({error}); rollback also failed ({})",
                                failures.join("; ")
                            ),
                        ));
                    }
                    return match error {
                        EffectError::Stale { current_revision } => Ok(json!({
                            "status": "conflict",
                            "saved": false,
                            "conflict_target": "effects",
                            "current_effects_revision": current_revision,
                            "issues": []
                        })),
                        EffectError::Conflict(conflicts) => Ok(json!({
                            "status": "invalid",
                            "saved": false,
                            "issues": [issue(effects_path, "conflict", "Two active Effects own the same zone on one surface")],
                            "effect_conflicts": conflicts
                        })),
                        error => Ok(json!({
                            "status": "invalid",
                            "saved": false,
                            "issues": [issue(effects_path, "invalid", error.to_string())]
                        })),
                    };
                }
            }
        } else {
            None
        };

        let revision = if let (Some(candidate), Some(body)) = (candidate, config_body) {
            let revision = revision_bytes(body.as_bytes());
            // A surface the Save renames keeps what the core stores under its name: its
            // pinned applications, before either the relaunched host or a restarted core reads them.
            if let Some(dir) = self.path.parent() {
                for (from, to) in crate::surface_set::renamed(&document.config, &candidate) {
                    crate::dock::carry_taskbar_state(dir, &from, &to);
                }
            }
            if applies_live {
                // The one place `hide_taskbar` is applied without a restart: the supervision
                // of the session hides or gives back the taskbar at its next poll. A preview never
                // reaches it, and a candidate session owns no taskbar.
                crate::taskbar::set_wanted(candidate.hide_taskbar);
                // A surface that comes, goes, is renamed, goes in standby or to another screen: the
                // supervision relaunches the host alone with the new set, the core stays.
                if crate::surface_set::relaunches_the_host(&document.running, &candidate) {
                    crate::surface_set::request_relaunch();
                }
                document.running = candidate.clone();
            }
            document.config = candidate;
            document.config_set_aside.clear();
            document.revision.clone_from(&revision);
            revision
        } else {
            current_revision
        };
        let appearance_revision = prepared_theme
            .as_ref()
            .map(|theme| theme.revision().to_owned());
        let appearance_name = prepared_theme.as_ref().map(|theme| theme.name().to_owned());
        let appearance_description = prepared_theme
            .as_ref()
            .and_then(|theme| theme.description().map(str::to_owned));
        if let Some(theme) = prepared_theme {
            document
                .themes
                .as_mut()
                .expect("a prepared Theme requires the library")
                .publish_profile(theme);
        }
        let composition_changed = prepared_composition.is_some();
        // The layers the save wrote, with what a client needs to refresh without a false conflict.
        let layers_response = match (layer_plan.as_ref(), document.themes.as_ref()) {
            (Some(plan), Some(themes)) => Some(layers_answer(themes, plan)),
            _ => None,
        };
        if let Some(plan) = layer_plan {
            let themes = document
                .themes
                .as_mut()
                .expect("an instance plan requires the library");
            for doc in plan.written {
                themes.publish_profile(doc);
            }
            if let Some(activation) = prepared_composition {
                themes.publish_activation(activation);
            }
            for removal in plan.removed {
                themes.publish_removal(removal);
            }
        } else if let Some(activation) = prepared_composition {
            document
                .themes
                .as_mut()
                .expect("a prepared composition requires the library")
                .publish_activation(activation);
        }
        if !prepared_references.is_empty() {
            let themes = document
                .themes
                .as_mut()
                .expect("an answered update requires the library");
            for doc in update_docs {
                themes.publish_profile(doc);
            }
            for reference in prepared_references {
                themes.publish_reference(reference);
            }
        }
        let appearance_composed_values = appearance_is_active
            .then(|| document.themes.as_ref())
            .flatten()
            .and_then(|themes| {
                themes
                    .composed_values(themes.active_id(), themes.active_layer_ids())
                    .ok()
            });
        // The library is now in the saved composition: echo it with what a client needs to refresh
        // (the composed values and the Appearance projection, as `settings.theme.activate` does). A
        // save of the style of an instance moves the composition too, and says so.
        let composition_response = (composition.is_some() || composition_changed).then(|| {
            let themes = document.themes.as_ref();
            json!({
                "base": themes.map(|themes| themes.active_id().to_owned()),
                "layers": themes.map(|themes| themes.active_layer_ids().to_vec()),
                "targets": themes.map(|themes| themes.layer_targets().clone()),
                "changed": composition_changed,
                "composed_values": themes.and_then(|themes| {
                    themes.composed_values(themes.active_id(), themes.active_layer_ids()).ok()
                }),
                "appearance": themes.map(|themes| appearance_snapshot_with_themes(Some(themes), None)),
            })
        });
        let mut response = json!({
            "status": "saved",
            "saved": true,
            "revision": revision,
            "appearance_revision": appearance_revision,
            "appearance_name": appearance_name,
            "appearance_description": appearance_description,
            "appearance_values": prepared_theme_values,
            "appearance_composed_values": appearance_composed_values,
            "effects": effects_snapshot,
            "layers": layers_response,
            "instance_problems": instance_problems(&document),
            "restart_required": config_changed && !applies_live,
            "issues": []
        });
        if let (Some(composition), Some(object)) = (composition_response, response.as_object_mut())
        {
            object.insert("composition".to_owned(), composition);
        }
        // The library once the answers are given: `update`, `before`, `values` and `version` of
        // each Theme, for Settings to read back.
        if !theme_updates.is_empty()
            && let Some(object) = response.as_object_mut()
        {
            object.insert(
                "appearance".to_owned(),
                appearance_snapshot_with_themes(document.themes.as_ref(), None),
            );
        }
        Ok(response)
    }

    /// Undoes, in reverse order of writing, what a `settings.save` has already written: the
    /// configuration (`Some(previous content)` if it was written), the removed layers, the
    /// composition (`library.toml`), the Theme document, then the layers of the instances. Returns
    /// the undo steps that failed.
    fn rollback_save(&self, themes: Option<&ThemeLibrary>, undo: SaveUndo<'_>) -> Vec<String> {
        let mut failures = Vec::new();
        if let Some(previous) = undo.config
            && let Err(rollback) = rollback_config(&self.path, previous)
        {
            failures.push(format!("configuration: {rollback}"));
        }
        if let Some(themes) = themes {
            for before in undo.befores.iter().rev() {
                if let Err(rollback) = themes.rollback_before(before) {
                    failures.push(format!("Theme update: {rollback}"));
                }
            }
            for reference in undo.references.iter().rev() {
                if let Err(rollback) = themes.rollback_reference(reference) {
                    failures.push(format!("Theme update: {rollback}"));
                }
            }
            for removal in undo.removals.iter().rev() {
                if let Err(rollback) = themes.rollback_removal(removal) {
                    failures.push(format!("instance style: {rollback}"));
                }
            }
            if let Some(activation) = undo.activation
                && let Err(rollback) = themes.rollback_activation(activation)
            {
                failures.push(format!("Theme composition: {rollback}"));
            }
            if let Some(theme) = undo.theme
                && let Err(rollback) = themes.rollback_profile(theme)
            {
                failures.push(format!("Theme: {rollback}"));
            }
            for doc in undo.updates.iter().rev() {
                if let Err(rollback) = themes.rollback_profile(doc) {
                    failures.push(format!("Theme update: {rollback}"));
                }
            }
            // The layers were written first, so they are put back last.
            for doc in undo.docs.iter().rev() {
                if let Err(rollback) = themes.rollback_profile(doc) {
                    failures.push(format!("instance style: {rollback}"));
                }
            }
        }
        failures
    }

    fn activate_theme_command(&self, params: &Value) -> Result<Value, RpcError> {
        let theme_id = params
            .get("theme_id")
            .and_then(Value::as_str)
            .ok_or_else(|| rpc_error(-32602, "missing string `theme_id`"))?;
        let mut document = self
            .document
            .lock()
            .map_err(|_| rpc_error(-32000, "Settings state lock poisoned"))?;
        let themes_error = document
            .themes_error
            .clone()
            .unwrap_or_else(|| "Theme library unavailable".to_owned());
        let themes = document
            .themes
            .as_mut()
            .ok_or_else(|| rpc_error(-32015, themes_error))?;
        if !themes.contains(theme_id) {
            return Err(rpc_error(-32602, format!("unknown Theme `{theme_id}`")));
        }
        if themes.is_layer(theme_id) {
            return Err(rpc_error(
                -32602,
                format!("Theme `{theme_id}` is a layer; toggle it instead"),
            ));
        }
        if theme_id != themes.active_id() {
            // Activating a Theme only ever rewrites `library.toml` — no more CSS
            // to compose or rewrite, so no more capture of "live manual edits" beforehand either
            // (there is nothing left to hand-edit outside Settings).
            let activation = themes
                .prepare_activation(theme_id)
                .map_err(|error| rpc_error(-32015, error))?;
            themes
                .write_activation(&activation)
                .map_err(|error| rpc_error(-32015, error))?;
            themes.publish_activation(activation);
        }
        let appearance = appearance_snapshot_with_themes(Some(themes), None);
        Ok(json!({
            "status": "activated",
            "active_theme": theme_id,
            "appearance": appearance
        }))
    }

    /// `settings.theme.restore`: puts a bundled Theme (provenance `bundled`) back to its original
    /// content, immediately (outside the draft). Refuses an unknown Theme, one that is not bundled
    /// or that is already identical to its origin (`-32602`, nothing is written). Answers with the
    /// same `appearance` projection as `settings.theme.activate`; restoring the active Theme
    /// changes the style, which the WS router rebroadcasts after any successful `settings.*`
    /// command.
    fn restore_theme_command(&self, params: &Value) -> Result<Value, RpcError> {
        let theme_id = params
            .get("theme_id")
            .and_then(Value::as_str)
            .ok_or_else(|| rpc_error(-32602, "missing string `theme_id`"))?;
        let mut document = self
            .document
            .lock()
            .map_err(|_| rpc_error(-32000, "Settings state lock poisoned"))?;
        let themes_error = document
            .themes_error
            .clone()
            .unwrap_or_else(|| "Theme library unavailable".to_owned());
        let themes = document
            .themes
            .as_mut()
            .ok_or_else(|| rpc_error(-32015, themes_error))?;
        let restored = themes
            .prepare_restore(theme_id)
            .map_err(|error| match error {
                crate::themes::RestoreError::Unknown(message)
                | crate::themes::RestoreError::Refused(message) => rpc_error(-32602, message),
                crate::themes::RestoreError::Failed(message) => rpc_error(-32015, message),
            })?;
        // Restoring takes the whole shipped document back, so the reference goes with it: no update
        // is waiting once the user has what gloof ships.
        let reference = themes
            .prepare_reference(theme_id)
            .map_err(|error| rpc_error(-32015, error))?;
        themes
            .write_profile(&restored)
            .map_err(|error| rpc_error(-32015, error))?;
        if let Some(reference) = reference {
            if let Err(error) = themes.write_reference(&reference) {
                let rollback = themes.rollback_profile(&restored);
                return Err(rpc_error(
                    -32015,
                    match rollback {
                        Ok(()) => error,
                        Err(rollback) => format!("{error}; rollback also failed ({rollback})"),
                    },
                ));
            }
            themes.publish_reference(reference);
        }
        themes.publish_profile(restored);
        let appearance = appearance_snapshot_with_themes(Some(themes), None);
        Ok(json!({
            "status": "restored",
            "theme_id": theme_id,
            "appearance": appearance
        }))
    }

    /// `settings.theme.bring_back`: reinstalls the shipped Themes (`kind: "theme"`) or
    /// layers (`kind: "layer"`) the user removed, as gloof ships them, immediately. Refused with
    /// `-32602` when `kind` is neither, or when none of that kind was removed.
    fn bring_back_themes_command(&self, params: &Value) -> Result<Value, RpcError> {
        let kind = match params.get("kind").and_then(Value::as_str) {
            Some("theme") => ThemeProfileKind::Base,
            Some("layer") => ThemeProfileKind::Layer,
            _ => return Err(rpc_error(-32602, "`kind` must be \"theme\" or \"layer\"")),
        };
        let mut document = self
            .document
            .lock()
            .map_err(|_| rpc_error(-32000, "Settings state lock poisoned"))?;
        let themes_error = document
            .themes_error
            .clone()
            .unwrap_or_else(|| "Theme library unavailable".to_owned());
        let themes = document
            .themes
            .as_mut()
            .ok_or_else(|| rpc_error(-32015, themes_error))?;
        if !themes
            .shipped_removed()
            .iter()
            .any(|profile| profile.kind == kind)
        {
            return Err(rpc_error(
                -32602,
                "no shipped Theme or layer of that kind was removed",
            ));
        }
        let brought_back = themes
            .bring_back(kind)
            .map_err(|error| rpc_error(-32015, error))?;
        let appearance = appearance_snapshot_with_themes(Some(themes), None);
        Ok(json!({
            "status": "brought_back",
            "theme_ids": brought_back,
            "appearance": appearance
        }))
    }

    fn toggle_theme_layer_command(&self, params: &Value) -> Result<Value, RpcError> {
        let theme_id = params
            .get("theme_id")
            .and_then(Value::as_str)
            .ok_or_else(|| rpc_error(-32602, "missing string `theme_id`"))?;
        let enabled = params
            .get("enabled")
            .and_then(Value::as_bool)
            .ok_or_else(|| rpc_error(-32602, "missing boolean `enabled`"))?;
        let mut document = self
            .document
            .lock()
            .map_err(|_| rpc_error(-32000, "Settings state lock poisoned"))?;
        let themes_error = document
            .themes_error
            .clone()
            .unwrap_or_else(|| "Theme library unavailable".to_owned());
        let themes = document
            .themes
            .as_mut()
            .ok_or_else(|| rpc_error(-32015, themes_error))?;
        if !themes.is_layer(theme_id) {
            return Err(rpc_error(
                -32602,
                format!("Theme `{theme_id}` is not a layer"),
            ));
        }
        let activation = themes
            .prepare_layer_toggle(theme_id, enabled)
            .map_err(|error| rpc_error(-32015, error))?;
        themes
            .write_activation(&activation)
            .map_err(|error| rpc_error(-32015, error))?;
        themes.publish_activation(activation);
        let appearance = appearance_snapshot_with_themes(Some(themes), None);
        Ok(json!({
            "status": if enabled { "enabled" } else { "disabled" },
            "theme_id": theme_id,
            "appearance": appearance
        }))
    }

    fn duplicate_theme_command(&self, params: &Value) -> Result<Value, RpcError> {
        let source_id = params
            .get("theme_id")
            .and_then(Value::as_str)
            .ok_or_else(|| rpc_error(-32602, "missing string `theme_id`"))?;
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| rpc_error(-32602, "missing string `name`"))?;
        // Optional: the copy's own description; absent keeps the source's.
        let description = params.get("description").and_then(Value::as_str);
        let mut document = self
            .document
            .lock()
            .map_err(|_| rpc_error(-32000, "Settings state lock poisoned"))?;
        let themes_error = document
            .themes_error
            .clone()
            .unwrap_or_else(|| "Theme library unavailable".to_owned());
        let themes = document
            .themes
            .as_mut()
            .ok_or_else(|| rpc_error(-32015, themes_error))?;
        let source_values = if themes.is_layer(source_id) {
            themes
                .profile(source_id)
                .ok_or_else(|| rpc_error(-32602, format!("unknown Theme `{source_id}`")))?
                .values
                .clone()
        } else {
            themes
                .resolved_profile_values(source_id)
                .map_err(|error| rpc_error(-32602, error))?
        };
        let duplicate = themes
            .prepare_duplicate(source_id, source_values, name, description)
            .map_err(|error| rpc_error(-32015, error))?;
        let duplicate_id = duplicate.id().to_owned();
        themes
            .write_profile(&duplicate)
            .map_err(|error| rpc_error(-32015, error))?;
        themes.publish_profile(duplicate);
        let appearance = appearance_snapshot_with_themes(Some(themes), None);
        Ok(json!({
            "status": "duplicated",
            "theme_id": duplicate_id,
            "appearance": appearance
        }))
    }

    fn export_theme_command(&self, params: &Value) -> Result<Value, RpcError> {
        let theme_id = params
            .get("theme_id")
            .and_then(Value::as_str)
            .ok_or_else(|| rpc_error(-32602, "missing string `theme_id`"))?;
        let document = self
            .document
            .lock()
            .map_err(|_| rpc_error(-32000, "Settings state lock poisoned"))?;
        let themes = document.themes.as_ref().ok_or_else(|| {
            rpc_error(
                -32015,
                document
                    .themes_error
                    .clone()
                    .unwrap_or_else(|| "Theme library unavailable".to_owned()),
            )
        })?;
        let values = if themes.is_layer(theme_id) {
            themes
                .profile(theme_id)
                .ok_or_else(|| rpc_error(-32602, format!("unknown Theme `{theme_id}`")))?
                .values
                .clone()
        } else {
            themes
                .resolved_profile_values(theme_id)
                .map_err(|error| rpc_error(-32602, error))?
        };
        let (filename, content) = themes
            .export_profile(theme_id, values)
            .map_err(|error| rpc_error(-32015, error))?;
        Ok(json!({
            "status": "exported",
            "filename": filename,
            "content": content
        }))
    }

    fn delete_theme_command(&self, params: &Value) -> Result<Value, RpcError> {
        let theme_id = params
            .get("theme_id")
            .and_then(Value::as_str)
            .ok_or_else(|| rpc_error(-32602, "missing string `theme_id`"))?;
        let mut document = self
            .document
            .lock()
            .map_err(|_| rpc_error(-32000, "Settings state lock poisoned"))?;
        let themes_error = document
            .themes_error
            .clone()
            .unwrap_or_else(|| "Theme library unavailable".to_owned());
        let themes = document
            .themes
            .as_mut()
            .ok_or_else(|| rpc_error(-32015, themes_error))?;
        themes
            .delete_profile(theme_id)
            .map_err(|error| rpc_error(-32015, error))?;
        let active_theme = themes.active_id().to_owned();
        let appearance = appearance_snapshot_with_themes(Some(themes), None);
        Ok(json!({
            "status": "deleted",
            "theme_id": theme_id,
            "active_theme": active_theme,
            "appearance": appearance
        }))
    }

    fn import_theme_command(&self, params: &Value) -> Result<Value, RpcError> {
        let content = params
            .get("content")
            .and_then(Value::as_str)
            .ok_or_else(|| rpc_error(-32602, "missing string `content`"))?;
        let profile =
            ThemeLibrary::decode_import(content).map_err(|error| rpc_error(-32015, error))?;
        let mut document = self
            .document
            .lock()
            .map_err(|_| rpc_error(-32000, "Settings state lock poisoned"))?;
        // `profile.values` is id-keyed (format 4) and the Theme protocol is id-keyed
        // end to end: validate it directly, no `theme_keys` round trip.
        let normalized = profile.values.clone();
        validate_theme_ids_against_registry(&normalized)
            .map_err(|error| rpc_error(-32015, format!("Theme import is invalid: {error}")))?;
        let themes_error = document
            .themes_error
            .clone()
            .unwrap_or_else(|| "Theme library unavailable".to_owned());
        let themes = document
            .themes
            .as_mut()
            .ok_or_else(|| rpc_error(-32015, themes_error))?;
        let imported = themes
            .prepare_import(profile, normalized)
            .map_err(|error| rpc_error(-32015, error))?;
        let imported_id = imported.id().to_owned();
        themes
            .write_profile(&imported)
            .map_err(|error| rpc_error(-32015, error))?;
        themes.publish_profile(imported);
        let appearance = appearance_snapshot_with_themes(Some(themes), None);
        Ok(json!({
            "status": "imported",
            "theme_id": imported_id,
            "appearance": appearance
        }))
    }

    /// Live preview of the Theme. Parameters: `theme_id` and `values` (the document being
    /// edited and its draft) and, optionally, `composition` (`{ base?, layers? }`): a candidate
    /// composition to preview in place of the active composition. Without `theme_id`,
    /// `composition` alone previews the change of base or layers. A token of `values` that the
    /// registry refuses is set aside, not fatal: the reply lists them under `discarded`
    /// (`{ id, message }`) and the rest of the draft is shown.
    pub(crate) fn preview_theme_command(
        &self,
        owner: u64,
        params: &Value,
    ) -> Result<Value, RpcError> {
        let composition = params
            .get("composition")
            .filter(|value| !value.is_null())
            .cloned()
            .map(serde_json::from_value::<ThemeComposition>)
            .transpose()
            .map_err(|error| rpc_error(-32602, format!("invalid composition: {error}")))?;
        let theme_id = params.get("theme_id").and_then(Value::as_str);
        // The layers being edited are a preview too: the Theme is then the saved one.
        let styles_only = params
            .get("layers")
            .and_then(Value::as_object)
            .is_some_and(|layers| !layers.is_empty());
        if theme_id.is_none() && composition.is_none() && !styles_only {
            return Err(rpc_error(-32602, "missing string `theme_id`"));
        }
        let submitted = match (theme_id, params.get("values")) {
            (Some(_), values) => serde_json::from_value::<BTreeMap<String, String>>(
                values.cloned().unwrap_or(Value::Null),
            )
            .map_err(|_| rpc_error(-32602, "preview values must be an object of string tokens"))?,
            (None, None | Some(Value::Null)) => BTreeMap::new(),
            (None, Some(_)) => {
                return Err(rpc_error(-32602, "`values` requires `theme_id`"));
            }
        };
        // A token the registry refuses does not stop the preview: the rest of the draft is shown and
        // the reply names what was set aside. `settings.save` stays strict.
        let (submitted, discarded) =
            discard_invalid_theme_tokens(submitted).map_err(|error| rpc_error(-32015, error))?;
        let document = self
            .document
            .lock()
            .map_err(|_| rpc_error(-32000, "Settings state lock poisoned"))?;
        let themes = document.themes.as_ref().ok_or_else(|| {
            rpc_error(
                -32015,
                document
                    .themes_error
                    .clone()
                    .unwrap_or_else(|| "Theme library unavailable".to_owned()),
            )
        })?;
        if let Some(theme_id) = theme_id
            && !themes.contains(theme_id)
        {
            return Err(rpc_error(-32602, format!("unknown Theme `{theme_id}`")));
        }
        // A refused token leaves its saved value on the surfaces, not the registry default a
        // missing key would show.
        let mut submitted = submitted;
        if let Some(theme_id) = theme_id
            && let Ok(saved) = themes.resolved_profile_values(theme_id)
        {
            for (id, _) in &discarded {
                if let Some(value) = saved.get(id) {
                    submitted.insert(id.clone(), value.clone());
                }
            }
        }
        let layer_writes: BTreeMap<String, LayerWrite> = params
            .get("layers")
            .filter(|value| !value.is_null())
            .cloned()
            .map(serde_json::from_value)
            .transpose()
            .map_err(|error| rpc_error(-32602, format!("invalid layers: {error}")))?
            .unwrap_or_default();
        let created = layer_writes::pending(themes, &layer_writes);
        if let Some(composition) = &composition {
            let issues = composition_issues(
                themes,
                "$.composition",
                composition.base.as_deref(),
                composition.layers.as_deref(),
                composition.targets.as_ref(),
                &created,
            );
            if let Some(first) = issues.first() {
                return Err(rpc_error(
                    -32602,
                    format!("invalid composition: {}: {}", first.path, first.message),
                ));
            }
        }
        // The candidate composition replaces the active one for this preview only; a member it does
        // not name stays the active one.
        let candidate_base = composition
            .as_ref()
            .and_then(|composition| composition.base.as_deref());
        let base_id = candidate_base.unwrap_or_else(|| themes.active_id());
        let listed = composition
            .as_ref()
            .and_then(|composition| composition.layers.clone())
            .unwrap_or_else(|| themes.active_layer_ids().to_vec());
        // A layer the same request creates is not in the library yet: the pile is built without it
        // and the layer goes in at the place the list gave it (below).
        let layers: Vec<String> = listed
            .iter()
            .filter(|id| !created.contains(*id))
            .cloned()
            .collect();
        let targets = composition
            .as_ref()
            .and_then(|composition| composition.targets.clone())
            .unwrap_or_else(|| themes.layer_targets().clone());
        // `submitted` is already canonical registry ids.
        let mut stack = match theme_id {
            None => themes
                .style_stack(base_id, &layers, &targets, None)
                .map_err(|error| rpc_error(-32015, error))?,
            Some(theme_id) if themes.is_layer(theme_id) => themes
                .style_stack(base_id, &layers, &targets, Some((theme_id, &submitted)))
                .map_err(|error| rpc_error(-32015, error))?,
            // Without a candidate base, the edited document is previewed as the base (even when it
            // is not the active Theme: editing an inactive Theme stays visible). With one, the
            // candidate base wins; a draft of another base is not part of the composition.
            //
            // `submitted` is the client's whole sparse document, taken verbatim as `settings.save`
            // does: merging it onto the saved document brought back every id
            // the draft dropped — a value set back to its registry default is dropped by
            // `setValue`'s normalization — so the surfaces showed the saved value while Settings
            // showed the default (an icon size of 32 px previewed at the saved 40 px).
            Some(theme_id) if candidate_base.is_none_or(|base| base == theme_id) => themes
                .style_stack_over(submitted, &layers, &targets)
                .map_err(|error| rpc_error(-32015, error))?,
            Some(_) => themes
                .style_stack(base_id, &layers, &targets, None)
                .map_err(|error| rpc_error(-32015, error))?,
        };
        let echoed = composition
            .is_some()
            .then(|| json!({ "base": base_id, "layers": listed, "targets": targets }));
        // The layers being edited: each stands in its place in the pile, an emptied one
        // takes itself out, and one the library does not have yet is last, aimed at what it names.
        for (id, write) in layer_writes {
            layer_writes::check_values(&write.values).map_err(|error| rpc_error(-32015, error))?;
            let known = themes.contains(&id);
            let targets = (!write.targets.is_empty()).then(|| write.targets.clone());
            stack.edit(|pile| {
                let at = pile.iter().position(|layer| layer.id == id);
                match (at, write.values.is_empty()) {
                    (Some(at), true) => {
                        pile.remove(at);
                    }
                    (Some(at), false) => pile[at].values = write.values,
                    (None, false) if !known && write.active => {
                        // Where the list puts it: before the first layer that comes after it.
                        let mine = listed.iter().position(|own| *own == id);
                        let at = mine
                            .and_then(|mine| {
                                pile.iter().position(|layer| {
                                    listed
                                        .iter()
                                        .position(|own| *own == layer.id)
                                        .is_some_and(|other| other > mine)
                                })
                            })
                            .unwrap_or(pile.len());
                        pile.insert(
                            at,
                            crate::style::StackLayer {
                                id,
                                targets,
                                values: write.values,
                            },
                        );
                    }
                    // A layer that is turned off styles nothing.
                    (None, _) => {}
                }
            });
        }
        let values = stack.global();
        drop(document);
        let mut preview = self
            .theme_preview
            .lock()
            .map_err(|_| rpc_error(-32000, "Theme preview lock poisoned"))?;
        if preview
            .as_ref()
            .is_some_and(|session| session.owner != owner)
        {
            return Err(rpc_error(
                -32018,
                "another Settings window already owns the live Theme preview",
            ));
        }
        // The reply carries the composed values the surfaces now show, so the Settings window that
        // asked re-derives its own tokens from the very same values, at the same moment;
        // `composed_values` is the key the snapshot's `appearance.library` already uses.
        let mut response = json!({
            "status": "previewing",
            "theme_id": theme_id,
            "composed_values": values,
            "discarded": discarded
                .iter()
                .map(|(id, message)| json!({ "id": id, "message": message }))
                .collect::<Vec<_>>()
        });
        *preview = Some(ThemePreviewSession { owner, stack });
        if let (Some(echoed), Some(object)) = (echoed, response.as_object_mut()) {
            object.insert("composition".to_owned(), echoed);
        }
        Ok(response)
    }

    pub(crate) fn end_theme_preview(&self, owner: u64) -> bool {
        let Ok(mut preview) = self.theme_preview.lock() else {
            return false;
        };
        if preview
            .as_ref()
            .is_some_and(|session| session.owner == owner)
        {
            *preview = None;
            true
        } else {
            false
        }
    }

    /// Live preview of the Effects, modelled on [`Self::preview_theme_command`]:
    /// the draft (`assignments`, and optionally `imports` / `deletions` like the `settings.save`
    /// draft) becomes the catalog that all the real surfaces read, in memory, specific to the
    /// `owner` connection, never written. A draft that does not form a valid catalog (missing
    /// Effect, zone conflict...) answers `status: "invalid"` with the `issues` of `settings.save`
    /// and leaves the previous preview in place.
    pub(crate) fn preview_effects_command(
        &self,
        owner: u64,
        params: &Value,
    ) -> Result<Value, RpcError> {
        let runtime = self.effects.as_ref().ok_or_else(|| {
            rpc_error(
                -32016,
                self.effects_error
                    .clone()
                    .unwrap_or_else(|| "Effect library unavailable".to_owned()),
            )
        })?;
        // The `immediate` hint (live edit, read by the router) is not part of the draft, which
        // still rejects any other unknown key.
        let mut draft_params = params.clone();
        if let Some(object) = draft_params.as_object_mut() {
            object.remove("immediate");
        }
        let draft = serde_json::from_value::<EffectPreviewDraft>(draft_params)
            .map_err(|error| rpc_error(-32602, format!("invalid Effects preview: {error}")))?;
        match runtime.begin_preview(owner, &draft) {
            Ok(warnings) => Ok(json!({ "status": "previewing", "import_warnings": warnings })),
            Err(EffectPreviewError::Owned) => Err(rpc_error(
                -32018,
                "another Settings window already owns the live Effects preview",
            )),
            Err(EffectPreviewError::Invalid(EffectError::Conflict(conflicts))) => Ok(json!({
                "status": "invalid",
                "previewing": false,
                "issues": [issue("$.assignments", "conflict", "Two active Effects own the same zone on one surface")],
                "effect_conflicts": conflicts
            })),
            Err(EffectPreviewError::Invalid(error)) => Ok(json!({
                "status": "invalid",
                "previewing": false,
                "issues": [issue("$.assignments", "invalid", error.to_string())]
            })),
        }
    }

    pub(crate) fn end_effects_preview(&self, owner: u64) -> bool {
        self.effects
            .as_ref()
            .is_some_and(|runtime| runtime.end_preview(owner))
    }

    /// Ends the previews that `owner` holds, for example when its connection closes. `true` if
    /// the Theme or Effects one has ended: the persisted style then has to be rebroadcast. The
    /// configuration preview ends too; the caller shows the running Modules again.
    pub(crate) fn end_previews(&self, owner: u64) -> bool {
        self.end_config_preview(owner);
        let theme = self.end_theme_preview(owner);
        let effects = self.end_effects_preview(owner);
        theme || effects
    }

    /// Preview of a configuration draft on the surfaces, before saving, modelled on
    /// [`Self::preview_theme_command`]. What a running shell applies without a restart is shown; of a
    /// draft that also needs one, its live part alone (`partial: true`), the rest waiting for
    /// Save. An invalid draft
    /// answers the `issues` of `settings.save` and leaves the previous preview in place.
    pub(crate) fn preview_config_command(
        &self,
        owner: u64,
        params: &Value,
    ) -> Result<Value, RpcError> {
        let registry = self
            .registry_snapshot()
            .map_err(|error| rpc_error(-32017, error))?;
        let (candidate, issues) =
            parse_and_validate(params.get("config").cloned(), Some(&registry));
        if !issues.is_empty() {
            return Ok(json!({ "status": "invalid", "previewing": false, "issues": issues }));
        }
        let candidate = candidate.ok_or_else(|| rpc_error(-32602, "missing object `config`"))?;
        let document = self
            .document
            .lock()
            .map_err(|_| rpc_error(-32000, "Settings state lock poisoned"))?;
        let mut preview = self
            .config_preview
            .lock()
            .map_err(|_| rpc_error(-32000, "configuration preview lock poisoned"))?;
        if preview
            .as_ref()
            .is_some_and(|session| session.owner != owner)
        {
            return Err(rpc_error(
                -32018,
                "another Settings window already owns the configuration preview",
            ));
        }
        let live = registry_config::live_options(&registry);
        // A surface the draft removes or puts in standby is put away at once:
        // read on the draft itself, before its live part is projected on what runs.
        let put_away = crate::surface_set::put_away_by(&document.running, &candidate);
        let arrivals = crate::surface_set::arrivals_by(&document.running, &candidate);
        // What else the Save applies by relaunching the host (a surface that comes or is renamed,
        // its screen) does not show before it.
        let partial = !differs_only_by_live_options(
            &document.running,
            &candidate,
            &live.shown_by_a_preview(),
        );
        let candidate = if partial {
            // The live part of the draft still shows; what a restart or the relaunch of the
            // host applies waits for Save.
            match live_projection(&document.running, &candidate, &live, &registry) {
                Some(projection) => projection,
                None => {
                    *preview = None;
                    return Ok(json!({ "status": "restart_required", "previewing": false }));
                }
            }
        } else {
            candidate
        };
        let effective = candidate
            .effective_surfaces()
            .map_err(|error| rpc_error(-32602, error.to_string()))?;
        let surfaces = effective
            .iter()
            .map(|surface| (surface.surface_id(), config::surface_payload(surface)))
            .collect();
        *preview = Some(ConfigPreviewSession {
            owner,
            surfaces,
            put_away,
            arrivals,
            scopes: config::window_scopes(&effective),
            launcher: candidate.launcher.clone(),
            fullscreen_saving: candidate.fullscreen_saving().to_owned(),
            customize_modifier: candidate.customize_modifier().to_owned(),
        });
        Ok(json!({ "status": "previewing", "previewing": true, "partial": partial }))
    }

    pub(crate) fn end_config_preview(&self, owner: u64) -> bool {
        let Ok(mut preview) = self.config_preview.lock() else {
            return false;
        };
        if preview
            .as_ref()
            .is_some_and(|session| session.owner == owner)
        {
            *preview = None;
            true
        } else {
            false
        }
    }

    /// The surface declarations of the configuration preview in progress, if any.
    pub(crate) fn config_preview_surfaces(&self) -> Option<Vec<(SurfaceId, Value)>> {
        let preview = self.config_preview.lock().ok()?;
        preview.as_ref().map(|session| session.surfaces.clone())
    }

    /// The surfaces the configuration preview in progress brings.
    pub(crate) fn config_preview_arrivals(&self) -> Vec<config::SurfaceConfig> {
        let Ok(preview) = self.config_preview.lock() else {
            return Vec::new();
        };
        preview
            .as_ref()
            .map_or_else(Vec::new, |session| session.arrivals.clone())
    }

    /// The surfaces of a preview the host was told to open, with what it was told: see
    /// `ws::seat_arrivals`.
    pub(crate) fn seated_arrivals(
        &self,
    ) -> std::sync::MutexGuard<'_, Vec<(config::SurfaceConfig, Value)>> {
        self.seated_arrivals
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The installed Modules, for the declaration of a surface a preview brings.
    pub(crate) fn module_library(&self) -> Option<&ModuleLibrary> {
        self.modules.as_ref()
    }

    /// The running surfaces the configuration preview in progress puts away.
    pub(crate) fn config_preview_put_away(&self) -> Vec<SurfaceId> {
        let Ok(preview) = self.config_preview.lock() else {
            return Vec::new();
        };
        preview
            .as_ref()
            .map_or_else(Vec::new, |session| session.put_away.clone())
    }

    /// The Launcher settings the shell shows: those of the configuration preview if there is one,
    /// otherwise those of the running configuration.
    pub(crate) fn shown_launcher(&self) -> Option<config::LauncherConfig> {
        if let Ok(preview) = self.config_preview.lock()
            && let Some(session) = preview.as_ref()
        {
            return Some(session.launcher.clone());
        }
        let document = self.document.lock().ok()?;
        Some(document.running.launcher.clone())
    }

    /// The `fullscreen_saving` the shell shows: that of the configuration preview if there is one,
    /// otherwise that of the running configuration.
    fn shown_fullscreen_saving(&self) -> Option<String> {
        if let Ok(preview) = self.config_preview.lock()
            && let Some(session) = preview.as_ref()
        {
            return Some(session.fullscreen_saving.clone());
        }
        let document = self.document.lock().ok()?;
        Some(document.running.fullscreen_saving().to_owned())
    }

    /// The `fullscreen_saving` the host must be told of now: the one the shell shows if the
    /// host was last told another. `all` tells it whatever it was last told (a host that connects).
    pub(crate) fn fullscreen_saving_to_announce(&self, all: bool) -> Option<String> {
        let shown = self.shown_fullscreen_saving()?;
        let mut announced = self.announced_saving.lock().ok()?;
        if !all && *announced == shown {
            return None;
        }
        announced.clone_from(&shown);
        Some(shown)
    }

    /// The `customize_modifier` the shell shows: that of the configuration preview if there is one,
    /// otherwise that of the running configuration.
    fn shown_customize_modifier(&self) -> Option<String> {
        if let Ok(preview) = self.config_preview.lock()
            && let Some(session) = preview.as_ref()
        {
            return Some(session.customize_modifier.clone());
        }
        let document = self.document.lock().ok()?;
        Some(document.running.customize_modifier().to_owned())
    }

    /// The `customize_modifier` the host must be told of now, as
    /// [`Self::fullscreen_saving_to_announce`] does for its own key.
    pub(crate) fn customize_modifier_to_announce(&self, all: bool) -> Option<String> {
        let shown = self.shown_customize_modifier()?;
        let mut announced = self.announced_modifier.lock().ok()?;
        if !all && *announced == shown {
            return None;
        }
        announced.clone_from(&shown);
        Some(shown)
    }

    /// The window scopes the shell shows: those of the configuration preview if there is one,
    /// otherwise those of the running configuration.
    pub(crate) fn shown_window_scopes(&self) -> Option<Vec<(String, String, bool)>> {
        if let Ok(preview) = self.config_preview.lock()
            && let Some(session) = preview.as_ref()
        {
            return Some(session.scopes.clone());
        }
        let document = self.document.lock().ok()?;
        let surfaces = document.running.effective_surfaces().ok()?;
        Some(config::window_scopes(&surfaces))
    }

    /// What the typed style of each real surface is composed from, right now: the Settings preview
    /// in progress if there is one (a single session at a time), otherwise the saved active
    /// Theme and its layers. The pile keeps the layers apart: each surface composes its
    /// own Theme from it, once per set of layers that reach it (`LayerStack::theme_for`). A single
    /// reading serves all the surfaces of a restyle. Replaces the former `preview_texts_for`: there
    /// is no longer a per-surface file to rewrite.
    pub(crate) fn style_snapshot(&self) -> Option<StyleSnapshot> {
        if let Ok(preview) = self.theme_preview.lock()
            && let Some(session) = preview.as_ref()
        {
            return Some(StyleSnapshot {
                stack: Some(session.stack.clone()),
            });
        }
        let document = self.document.lock().ok()?;
        let stack = document.themes.as_ref().and_then(|themes| {
            themes
                .style_stack(
                    themes.active_id(),
                    themes.active_layer_ids(),
                    themes.layer_targets(),
                    None,
                )
                .ok()
        });
        Some(StyleSnapshot { stack })
    }

    /// The composed Theme alone: the saved one, or the Settings preview draft in progress.
    #[cfg(test)]
    pub(crate) fn style_theme_values(&self) -> Option<BTreeMap<String, String>> {
        if let Ok(preview) = self.theme_preview.lock()
            && let Some(session) = preview.as_ref()
        {
            return Some(session.stack.global());
        }
        let document = self.document.lock().ok()?;
        let themes = document.themes.as_ref()?;
        themes
            .composed_values(themes.active_id(), themes.active_layer_ids())
            .ok()
    }

    fn reload_command(&self) -> Result<Value, RpcError> {
        // Take the document lock BEFORE reading the file so a concurrent save cannot commit between our
        // read and our install (TOCTOU): mirrors save_command's compare -> replace under one lock.
        let mut document = self
            .document
            .lock()
            .map_err(|_| rpc_error(-32000, "Settings state lock poisoned"))?;
        let bytes = std::fs::read(&self.path)
            .map_err(|error| rpc_error(-32012, format!("configuration reload failed: {error}")))?;
        let raw = String::from_utf8(bytes.clone())
            .map_err(|error| rpc_error(-32012, format!("configuration is not UTF-8: {error}")))?;
        let revision = revision_bytes(&bytes);
        // Surface the actual TOML parse error (message + location) instead of discarding it with
        // `.ok()` and reporting the nonsensical "missing object `config`" that None would trigger.
        let value = match toml::from_str::<config::Config>(&raw) {
            Ok(mut cfg) => {
                cfg.remove_deprecated_notification_material();
                cfg.remove_former_module_options();
                serde_json::to_value(cfg).ok()
            }
            Err(error) => {
                return Ok(json!({
                    "status": "invalid",
                    "reloaded": false,
                    "current_revision": revision,
                    "issues": [issue("$", "toml", error.to_string())]
                }));
            }
        };
        let registry = self
            .registry_snapshot()
            .map_err(|error| rpc_error(-32017, error))?;
        let (candidate, issues) = parse_and_validate(value, Some(&registry));
        if !issues.is_empty() {
            return Ok(json!({
                "status": "invalid",
                "reloaded": false,
                "current_revision": revision,
                "issues": issues
            }));
        }
        let candidate = candidate.expect("an issue is emitted when disk config cannot be parsed");
        let config_value = serde_json::to_value(&candidate)
            .map_err(|error| rpc_error(-32000, error.to_string()))?;
        document.config = candidate;
        document.config_fallback = None;
        document.config_set_aside.clear();
        document.revision.clone_from(&revision);
        Ok(json!({
            "status": "reloaded",
            "reloaded": true,
            "revision": revision,
            "config": config_value,
            "issues": []
        }))
    }
}

fn material_support_snapshot() -> Value {
    material_support_snapshot_for(
        windows_build(),
        transparency_effects_enabled(),
        capture_capability(),
    )
}

/// What the host requires, beyond the build, to record the screen (Custom Blur and Custom Glass,
/// 233): Windows.Graphics.Capture, the window-exclusion contract (Universal API
/// Contract 20) and a hardware Direct3D 11 device with BGRA, the one that `loof-shell-native`
/// creates. Probed once per process: the hardware does not change along the way, and creating a
/// device costs a few tens of milliseconds.
fn capture_capability() -> Result<(), String> {
    static PROBE: std::sync::OnceLock<Result<(), String>> = std::sync::OnceLock::new();
    PROBE.get_or_init(probe_capture_capability).clone()
}

fn probe_capture_capability() -> Result<(), String> {
    use windows::Foundation::Metadata::ApiInformation;
    use windows::Graphics::Capture::GraphicsCaptureSession;
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice,
    };
    if !GraphicsCaptureSession::IsSupported().unwrap_or(false) {
        return Err("Windows screen capture (Windows.Graphics.Capture) is not available.".into());
    }
    let contract = windows::core::HSTRING::from("Windows.Foundation.UniversalApiContract");
    if !ApiInformation::IsApiContractPresentByMajor(&contract, 20).unwrap_or(false) {
        return Err(
            "the window exclusion API of screen capture (Universal API Contract 20) is missing."
                .into(),
        );
    }
    let mut device = None;
    let created = unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )
    };
    match (created, device) {
        (Ok(()), Some(_)) => Ok(()),
        (Err(error), _) => Err(format!(
            "no hardware Direct3D 11 device with BGRA support ({}).",
            error.message()
        )),
        (Ok(()), None) => Err("no hardware Direct3D 11 device with BGRA support.".into()),
    }
}

fn material_support_snapshot_for(
    build: Option<u32>,
    transparency: Option<bool>,
    capture: Result<(), String>,
) -> Value {
    // `needs` is the whole sentence of what is missing; `then` says what the desktop shows instead,
    // when something stands in (the host draws Windows Blur for a capture material it cannot run).
    let compatibility = |minimum: u32, name: &str, needs: &str, then: &str| match build {
        Some(detected) if detected < minimum => json!({
            "status": "incompatible",
            "reason": format!("{needs} This PC has build {detected}{then}.")
        }),
        Some(_) => json!({ "status": "compatible" }),
        None => json!({
            "status": "unknown",
            "reason": format!("gloof could not determine the Windows build required by {name}.")
        }),
    };
    let mut wallpaper = compatibility(
        MIN_WALLPAPER_BLUR_BUILD,
        "Windows Blur",
        &format!("Windows Blur needs Windows build {MIN_WALLPAPER_BLUR_BUILD}."),
        "",
    );
    if wallpaper["status"] == "compatible" && transparency == Some(false) {
        wallpaper = json!({
            "status": "preference_off",
            "reason": "Windows transparency effects are disabled in Personalization > Colors; Windows may suppress compositor materials."
        });
    }
    let mut custom_blur = compatibility(
        MIN_CUSTOM_BLUR_BUILD,
        "Blur and Glass",
        &format!("Blur and Glass need Windows build {MIN_CUSTOM_BLUR_BUILD} (26H1)."),
        ", so this theme uses Windows Blur instead",
    );
    if custom_blur["status"] == "compatible"
        && let Err(missing) = capture
    {
        custom_blur = json!({
            "status": "incompatible",
            "reason": format!("Blur and Glass cannot record the screen on this PC: {missing}")
        });
    }
    json!({
        "windows_build": build,
        "transparency_effects": transparency,
        "wallpaper": wallpaper,
        "custom_blur": custom_blur
    })
}

fn transparency_effects_enabled() -> Option<bool> {
    let mut value = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("EnableTransparency"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut size),
        )
    };
    (status.0 == 0 && size == std::mem::size_of::<u32>() as u32).then_some(value != 0)
}

/// Registry-backed guard for id-keyed Theme values: the sole
/// validation source for `settings.theme.preview`/`settings.save`/Theme import, now that the
/// legacy pre-registry-schema-based `normalize_theme_overrides`/`normalize_theme_values` pipeline
/// is retired. Checks the three things the registry declares per param — `kind`, numeric
/// bounds/`step`, and closed `values` — tolerates ids the registry doesn't know (an Effect param,
/// a future version's key), and explicitly rejects a legacy CSS custom-
/// property name (`--foo`) sent where a canonical id is expected.
pub(crate) fn validate_theme_ids_against_registry(
    values: &BTreeMap<String, String>,
) -> Result<(), String> {
    for (id, value) in values {
        validate_theme_token(id, value)?;
    }
    Ok(())
}

/// One Theme token against the registry, with the rules (and the messages) of
/// [`validate_theme_ids_against_registry`].
pub(crate) fn validate_theme_token(id: &str, value: &str) -> Result<(), String> {
    let registry = loof_registry::Registry;
    if id.starts_with("--") {
        return Err(format!(
            "Theme key `{id}` looks like a legacy CSS custom-property name; \
             Settings now submits canonical registry ids"
        ));
    }
    let Some(param) = registry.param(id) else {
        return Ok(());
    };
    let trimmed = value.trim();
    if trimmed.starts_with("var(") {
        // A link to another Theme token: the target is validated through its own param.
        return Ok(());
    }
    if param.kind == loof_registry::Kind::Set {
        // Names of its choices joined by commas, in their order; a single name, as an
        // older Theme writes it, is a set of one.
        let choices = param.values.unwrap_or_default();
        return loof_registry::value_set::members(trimmed, choices, param.min_items.unwrap_or(0))
            .map(|_| ())
            .map_err(|error| format!("Theme token `{id}` is invalid: {error}"));
    }
    if let Some(choices) = param.values {
        if !choices.contains(&trimmed) {
            return Err(format!(
                "Theme token `{id}` must be one of its declared choices"
            ));
        }
        return Ok(());
    }
    if matches!(
        param.kind,
        loof_registry::Kind::Number
            | loof_registry::Kind::Length
            | loof_registry::Kind::Percent
            | loof_registry::Kind::Duration
            | loof_registry::Kind::Bool
    ) {
        let numeric = trimmed.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%');
        let Ok(number) = numeric.parse::<f64>() else {
            return Ok(()); // Not a bare numeric literal (e.g. calc()): out of this pass's scope.
        };
        if let Some(min) = param.min
            && number < min - 1e-9
        {
            return Err(format!(
                "Theme token `{id}` is invalid: must be at least {min}"
            ));
        }
        if let Some(max) = param.max
            && number > max + 1e-9
        {
            return Err(format!(
                "Theme token `{id}` is invalid: must be at most {max}"
            ));
        }
        if let Some(step) = param.step
            && step > 0.0
        {
            let minimum = param.min.unwrap_or(0.0);
            let steps = (number - minimum) / step;
            if (steps - steps.round()).abs() > 1e-6 {
                return Err(format!("Theme token `{id}` must use increments of {step}"));
            }
        }
    }
    Ok(())
}

/// The tokens a live preview sets aside, each with the reason it was refused.
type DiscardedTokens = Vec<(String, String)>;

/// What a live preview sets aside: the tokens of a draft that the registry refuses, with the reason
/// (the message `settings.save` would refuse the draft with). The rest of the draft is shown.
///
/// A legacy CSS key (`--foo`) is not a value problem but a client speaking the old protocol: it
/// still refuses the whole preview.
fn discard_invalid_theme_tokens(
    values: BTreeMap<String, String>,
) -> Result<(BTreeMap<String, String>, DiscardedTokens), String> {
    let mut kept = BTreeMap::new();
    let mut discarded = Vec::new();
    for (id, value) in values {
        match validate_theme_token(&id, &value) {
            Ok(()) => {
                kept.insert(id, value);
            }
            Err(message) if id.starts_with("--") => return Err(message),
            Err(message) => discarded.push((id, message)),
        }
    }
    Ok((kept, discarded))
}

/// Error of the atomic write of the configuration in `settings.save`: `-32011` if everything was
/// undone, `-32014` if an undo itself failed.
fn config_save_failure(error: &str, failures: &[String]) -> RpcError {
    if failures.is_empty() {
        rpc_error(-32011, format!("atomic configuration save failed: {error}"))
    } else {
        rpc_error(
            -32014,
            format!(
                "configuration save failed ({error}); rollback also failed ({})",
                failures.join("; ")
            ),
        )
    }
}

/// Inconsistencies of a candidate composition, in the format of the `issues` of `settings.save`,
/// under the path `prefix` (`$.composition`).
fn composition_issues(
    themes: &ThemeLibrary,
    prefix: &str,
    base: Option<&str>,
    layers: Option<&[String]>,
    targets: Option<&LayerTargets>,
    pending: &BTreeSet<String>,
) -> Vec<ValidationIssue> {
    themes
        .composition_issues(base, layers, targets, pending)
        .into_iter()
        .map(|(path, code, message)| issue(format!("{prefix}.{path}"), code, message))
        .collect()
}

/// The surfaces `saved` no longer declares and `previous` did, for the incident journal: their
/// names, kinds and how many modules each held, and the names that stay. Nothing a user typed beyond
/// those names. `None` when no surface goes.
fn removed_surfaces(previous: &config::Config, saved: &config::Config) -> Option<Value> {
    let gone: Vec<Value> = previous
        .surfaces
        .iter()
        .filter(|before| !saved.surfaces.iter().any(|after| after.name == before.name))
        .map(|surface| {
            json!({
                "name": surface.name,
                "kind": surface.kind.as_str(),
                "modules": surface.start.len() + surface.center.len() + surface.end.len(),
            })
        })
        .collect();
    if gone.is_empty() {
        return None;
    }
    let kept: Vec<&str> = saved
        .surfaces
        .iter()
        .map(|surface| surface.name.as_str())
        .collect();
    Some(json!({ "removed": gone, "kept": kept }))
}

/// What a save answers of the layers it touched, by identifier: the revision, the name and the
/// values it has now, or `removed`.
fn layers_answer(themes: &ThemeLibrary, plan: &LayerPlan) -> Value {
    let mut answer = serde_json::Map::new();
    for (id, outcome) in &plan.touched {
        let entry = match outcome {
            layer_writes::Outcome::Written => {
                let document = plan.document_of(id);
                // A shipped layer that already was its original is not rewritten: the library's
                // document is the answer.
                let stored = themes.profile(id);
                json!({
                    "revision": plan.revision_of(themes, id),
                    "name": document
                        .map(|prepared| prepared.name())
                        .or_else(|| stored.map(|profile| profile.name.as_str())),
                    "values": document
                        .map(|prepared| prepared.values())
                        .or_else(|| stored.map(|profile| &profile.values)),
                })
            }
            layer_writes::Outcome::Removed => json!({ "removed": true }),
        };
        answer.insert(id.clone(), entry);
    }
    Value::Object(answer)
}

/// What is wrong with the move of the old styles of the instances, for the diagnostics. Never blocks
/// anything: an instance whose style could not move follows its type.
fn instance_problems(document: &SettingsDocument) -> Vec<String> {
    document.migration_problems.clone()
}

/// The answer of `settings.save` to the update of one shipped Theme or layer (`theme_updates`).
#[derive(Debug, Deserialize)]
struct ThemeUpdateRequest {
    answer: UpdateAnswer,
    /// The conflicts the user settled with gloof's value (`Update` only).
    #[serde(default)]
    use_shipped: Vec<String>,
}

/// What a failed step of `settings.save` puts back, in the order it was written (see
/// [`SettingsState::rollback_save`]).
#[derive(Default)]
struct SaveUndo<'a> {
    /// The configuration, `Some(previous content)` if it was written.
    config: Option<Option<&'a str>>,
    /// The documents of the layers removed.
    removals: &'a [PreparedThemeRemoval],
    /// The references the answers to updates moved.
    references: &'a [PreparedReference],
    /// The `before` files the answers to updates wrote or removed.
    befores: &'a [PreparedBefore],
    /// The documents the core prepared for the answers to updates.
    updates: &'a [PreparedThemeProfile],
    activation: Option<&'a PreparedThemeActivation>,
    theme: Option<&'a PreparedThemeProfile>,
    /// The documents of the layers created or rewritten.
    docs: &'a [PreparedThemeProfile],
}

/// The error of a save step that failed, with the undo steps that failed too.
fn save_failure(error: &str, failures: &[String]) -> RpcError {
    if failures.is_empty() {
        rpc_error(-32015, error)
    } else {
        rpc_error(
            -32014,
            format!("{error}; rollback also failed ({})", failures.join("; ")),
        )
    }
}

/// Writes the documents of the layers of a save in order; one that fails puts back the ones already
/// written and the failing one.
fn write_layer_docs(
    themes: Option<&ThemeLibrary>,
    docs: &[PreparedThemeProfile],
) -> Result<(), String> {
    let Some(themes) = themes else {
        return Ok(());
    };
    for (written, doc) in docs.iter().enumerate() {
        if let Err(error) = themes.write_profile(doc) {
            let failures: Vec<String> = docs[..=written]
                .iter()
                .rev()
                .filter_map(|done| themes.rollback_profile(done).err())
                .collect();
            return Err(if failures.is_empty() {
                error
            } else {
                format!("{error}; rollback also failed ({})", failures.join("; "))
            });
        }
    }
    Ok(())
}

/// The names of the instances a configuration declares (what a target can name besides a type).
fn surface_names_of(config: &config::Config) -> std::collections::BTreeSet<String> {
    match config.effective_surfaces() {
        Ok(surfaces) => surfaces.into_iter().map(|surface| surface.name).collect(),
        Err(_) => config
            .surfaces
            .iter()
            .map(|surface| surface.name.clone())
            .collect(),
    }
}

fn rollback_config(path: &Path, previous: Option<&str>) -> Result<(), String> {
    if let Some(previous) = previous {
        config::write_atomic(path, previous).map_err(|error| error.to_string())
    } else if path.exists() {
        std::fs::remove_file(path).map_err(|error| error.to_string())
    } else {
        Ok(())
    }
}

/// The `appearance` object of `ToUi::SettingsSnapshot` — id-keyed on the wire:
/// `ThemeLibrary`'s own API is already id-native, so this is a direct
/// passthrough, no `crate::theme_keys` translation at this boundary anymore. "Available" is
/// unconditional (no more CSS files to fail to read): only a `ThemeLibrary`
/// construction failure (`themes_error`) can make it false.
fn appearance_snapshot_with_themes(
    themes: Option<&ThemeLibrary>,
    themes_error: Option<&str>,
) -> Value {
    let Some(themes) = themes else {
        return json!({
            "available": false,
            "reason": themes_error.unwrap_or("Theme library unavailable"),
            "values": {},
            "library": null,
            "library_error": themes_error
        });
    };
    let active_values = themes
        .composed_values(themes.active_id(), themes.active_layer_ids())
        .unwrap_or_default();
    let revision = revision_bytes(
        serde_json::to_vec(&active_values)
            .unwrap_or_default()
            .as_slice(),
    );
    let library = themes.snapshot(&active_values, &revision);
    json!({
        "available": true,
        "revision": revision,
        "values": active_values,
        "library": library,
        "library_error": themes_error
    })
}

fn monitor_choices() -> Value {
    monitor_choices_from(loof_monitor::list())
}

fn monitor_choices_from(monitors: Vec<loof_monitor::Monitor>) -> Value {
    let mut choices = vec![json!({
        "target": "primary",
        "label": "Primary display",
        "primary": true,
        "connected": true
    })];
    choices.extend(monitors.into_iter().map(|monitor| {
        let target = monitor
            .physical_id
            .clone()
            .unwrap_or_else(|| monitor.device.clone());
        let name = monitor.friendly_name.as_deref().unwrap_or("Display");
        let primary = if monitor.primary { " · primary" } else { "" };
        json!({
            "target": target,
            "label": format!("{name} · {}{primary}", monitor.device),
            "device": monitor.device,
            "physical_id": monitor.physical_id,
            "primary": monitor.primary,
            "connected": true,
            "bounds": {
                "x": monitor.bounds.x,
                "y": monitor.bounds.y,
                "width": monitor.bounds.width,
                "height": monitor.bounds.height
            }
        })
    }));
    Value::Array(choices)
}

fn revision_at(path: &Path, cfg: &config::Config) -> String {
    let bytes = std::fs::read(path)
        .ok()
        .or_else(|| serde_json::to_vec(cfg).ok())
        .unwrap_or_default();
    revision_bytes(&bytes)
}

fn revision_bytes(bytes: &[u8]) -> String {
    format!("sha256:{}", loof_update::lower_hex(&Sha256::digest(bytes)))
}

/// Does `candidate` differ from `running` only by Module options in `live`? A configuration
/// that does not serialize asks for a restart.
fn differs_only_by_live_options(
    running: &config::Config,
    candidate: &config::Config,
    live: &loof_ipc::live_config::LiveOptions,
) -> bool {
    match (
        serde_json::to_value(running),
        serde_json::to_value(candidate),
    ) {
        (Ok(running), Ok(candidate)) => {
            loof_ipc::live_config::differs_only_by_live_options(&running, &candidate, live)
        }
        _ => false,
    }
}

/// `running` with the live part of `candidate` alone, or `None` when it does not read back as
/// a valid configuration: the preview then shows nothing, as before.
fn live_projection(
    running: &config::Config,
    candidate: &config::Config,
    live: &loof_ipc::live_config::LiveOptions,
    registry: &Value,
) -> Option<config::Config> {
    let projection = loof_ipc::live_config::live_projection(
        &serde_json::to_value(running).ok()?,
        &serde_json::to_value(candidate).ok()?,
        live,
    );
    let (projection, issues) = parse_and_validate(Some(projection), Some(registry));
    projection.filter(|_| issues.is_empty())
}

/// The surfaces Effects are validated against for `config`: the ones it declares, which is what the
/// next start of the core runs on. Falls back to the running ones if the configuration declares
/// surfaces the core could not build.
fn effect_surfaces(runtime: &EffectRuntime, config: &config::Config) -> SurfaceSet {
    config
        .effective_surfaces()
        .map(|surfaces| configured_surfaces(&surfaces))
        .unwrap_or_else(|_| runtime.running_surfaces())
}

/// `settings.layout.default`: the layout gloof ships with, as the snapshot's `config` writes
/// it (`{ surface }`: the default Status bar and Dock, their default Modules). Settings puts it in
/// its draft for *Reset desktop layout*; nothing is read from or written to the disk.
fn default_layout_command() -> Result<Value, RpcError> {
    let mut config = config::Config::default();
    config.remove_deprecated_notification_material();
    let value =
        serde_json::to_value(config).map_err(|error| rpc_error(-32000, error.to_string()))?;
    // `config`: the whole configuration gloof ships, which `System › Reset… › Everything` puts in
    // the draft; `surface` alone is the layout.
    Ok(json!({ "surface": value["surface"].clone(), "config": value }))
}

/// The wallpaper file of this Windows session, for a Setup that embeds it.
fn read_wallpaper(
    limit: usize,
) -> Result<loof_winsys::wallpaper::WallpaperFile, loof_winsys::wallpaper::WallpaperError> {
    loof_winsys::wallpaper::read_current(limit)
}

fn rpc_error(code: i32, message: impl Into<String>) -> RpcError {
    RpcError {
        code,
        message: message.into(),
    }
}

fn module_snapshot_value(snapshot: ModuleSnapshot) -> Value {
    let mut value = serde_json::to_value(snapshot)
        .unwrap_or_else(|error| json!({ "available": false, "reason": error.to_string() }));
    if let Some(object) = value.as_object_mut() {
        object.insert("available".to_owned(), Value::Bool(true));
    }
    value
}

fn issue(
    path: impl Into<String>,
    code: &'static str,
    message: impl Into<String>,
) -> ValidationIssue {
    ValidationIssue {
        path: path.into(),
        code,
        message: message.into(),
    }
}

fn parse_and_validate(
    value: Option<Value>,
    registry: Option<&Value>,
) -> (Option<config::Config>, Vec<ValidationIssue>) {
    let Some(value) = value else {
        return (None, vec![issue("$", "missing", "missing object `config`")]);
    };
    // serde_ignored reports every key present in the draft that the typed Config does not model
    // (typos, experimental keys, instance-only fields under [defaults.*]). Without this they are
    // silently dropped and a "saved" config loses the edit; each becomes a per-path issue instead.
    // It reports only truly-unknown keys, so defaulted / skip_serializing_if fields are never
    // false-positived (F11; also the "reject unknown default keys" half of F7).
    let mut unknown: Vec<String> = Vec::new();
    let mut record = |path: serde_ignored::Path<'_>| unknown.push(path.to_string());
    let deserializer = serde_ignored::Deserializer::new(value, &mut record);
    // serde_path_to_error names the value the shape rejects, as the core's loader does.
    let mut cfg: config::Config = match serde_path_to_error::deserialize(deserializer) {
        Ok(cfg) => cfg,
        Err(error) => {
            let path = error.path().to_string();
            return (
                None,
                vec![issue(
                    if path == "." { "$".to_owned() } else { path },
                    "type",
                    format!("configuration shape is invalid: {}", error.inner()),
                )],
            );
        }
    };
    // F37 (option A): adopt any file the resident shell already runs by applying the loader's
    // surface-name normalization (empty name -> type, deduplicate) before validating, instead of
    // rejecting a runnable-but-not-canonical file. `save` then persists the canonical names.
    cfg.normalize_legacy_system_menu_popup();
    cfg.migrate_popup_surface_v9();
    // An option that left the registry never blocks a Save, which writes the file without it.
    cfg.remove_former_module_options();
    cfg.canonicalize_surface_names();
    let mut issues = validate_config(&cfg);
    if let Some(registry) = registry {
        validate_module_defaults(&cfg, registry, &mut issues);
        validate_module_occurrences(&cfg, registry, &mut issues);
    }
    for path in unknown {
        issues.push(issue(
            path.clone(),
            "unknown_field",
            format!("unknown field `{path}`"),
        ));
    }
    issues.sort_by(|left, right| left.path.cmp(&right.path).then(left.code.cmp(right.code)));
    (Some(cfg), issues)
}

fn validate_module_defaults(
    cfg: &config::Config,
    registry: &Value,
    issues: &mut Vec<ValidationIssue>,
) {
    let module_types = registry_config::built_in_module_ids(registry);

    // The generic table, then the per-kind ones (`defaults.<kind>.modules.<type>`): the
    // latter also hold a module type to the surfaces its kind allows.
    for (table, path, surface_kind) in [
        (&cfg.defaults.modules, "defaults.modules", None),
        (
            &cfg.defaults.bar.modules,
            "defaults.bar.modules",
            Some("bar"),
        ),
        (
            &cfg.defaults.dock.modules,
            "defaults.dock.modules",
            Some("dock"),
        ),
    ] {
        for (kind, options) in table {
            let base = format!("{path}.{kind}");
            if !module_types.contains(kind.as_str()) {
                issues.push(issue(
                    base,
                    "unknown_module",
                    format!("unknown module type `{kind}`"),
                ));
                continue;
            }
            if let Some(surface_kind) = surface_kind
                && registry_config::module_applies_to(registry, kind).is_some_and(|applies_to| {
                    !applies_to
                        .split(',')
                        .any(|candidate| candidate == surface_kind)
                })
            {
                issues.push(issue(
                    base,
                    "not_applicable",
                    format!("module `{kind}` does not support {surface_kind} surfaces"),
                ));
                continue;
            }
            validate_registry_module_options(kind, options, &base, registry, surface_kind, issues);
            if kind == "datetime" {
                validate_datetime_options(&base, options, false, issues);
            } else if kind == "active_window" {
                validate_active_window_options(&base, options, issues);
            }
        }
    }
}

fn validate_module_occurrences(
    cfg: &config::Config,
    registry: &Value,
    issues: &mut Vec<ValidationIssue>,
) {
    for (surface_index, surface) in cfg.surfaces.iter().enumerate() {
        for (zone, modules) in [
            ("start", &surface.start),
            ("center", &surface.center),
            ("end", &surface.end),
        ] {
            for (module_index, module) in modules.iter().enumerate() {
                let kind = module.kind();
                let base = format!("surface[{surface_index}].{zone}[{module_index}]");
                let Some(applies_to) = registry_config::module_applies_to(registry, kind) else {
                    if !kind.trim().is_empty() && !matches!(kind, "clock" | "date") {
                        issues.push(issue(
                            format!("{base}.type"),
                            "unknown_module",
                            format!("unknown module type `{kind}`"),
                        ));
                    }
                    continue;
                };
                let surface_kind = surface.kind.as_str();
                let applicable = applies_to
                    .split(',')
                    .any(|candidate| candidate == surface_kind);
                if !applicable {
                    issues.push(issue(
                        format!("{base}.type"),
                        "not_applicable",
                        format!("module `{kind}` does not support {surface_kind} surfaces"),
                    ));
                }
                if let Some(options) = module.options() {
                    validate_registry_module_options(
                        kind,
                        options,
                        &base,
                        registry,
                        Some(surface_kind),
                        issues,
                    );
                }
            }
        }
    }
}

/// A submitted Module option's value against the registry's own `document = "config"` param
/// (replaces `validate_schema_module_options`'s lookup by `scope`/`module`/
/// `key` fields off the pre-registry config schema with `registry_config::option_lookup`, which
/// finds the same param by its owning `modules.<type>` node and its real `key`).
fn validate_registry_module_options(
    kind: &str,
    options: &serde_json::Map<String, Value>,
    base: &str,
    registry: &Value,
    surface_kind: Option<&str>,
    issues: &mut Vec<ValidationIssue>,
) {
    for (key, value) in options {
        let path = format!("{base}.{key}");
        // Standby: every Module has it, and no Module declares it.
        if key == loof_ipc::live_config::STANDBY_OPTION {
            if !value.is_boolean() {
                issues.push(issue(path, "type", "expected module option type `bool`"));
            }
            continue;
        }
        let Some(parameter) = registry_config::option_lookup(registry, kind, key) else {
            issues.push(issue(
                path,
                "unknown_option",
                format!("unknown option `{key}` for module `{kind}`"),
            ));
            continue;
        };
        if surface_kind.is_some_and(|surface_kind| {
            parameter.applies_to.is_some_and(|applies_to| {
                !applies_to
                    .split(',')
                    .any(|candidate| candidate == surface_kind)
            })
        }) {
            issues.push(issue(
                path,
                "not_applicable",
                format!("option `{key}` does not support this surface"),
            ));
            continue;
        }
        let value_kind = parameter.kind;
        let type_matches = match value_kind {
            "bool" => value.is_boolean(),
            "integer" => value.as_i64().is_some() || value.as_u64().is_some(),
            "number" => value.as_f64().is_some(),
            "string" | "enum" => value.is_string(),
            "string_list" => value
                .as_array()
                .is_some_and(|items| items.iter().all(Value::is_string)),
            "string_map" => value
                .as_object()
                .is_some_and(|items| items.values().all(Value::is_string)),
            _ => true,
        };
        if !type_matches {
            issues.push(issue(
                path,
                "type",
                format!("expected module option type `{value_kind}`"),
            ));
            continue;
        }
        if value_kind == "enum" {
            let allowed = parameter.values;
            if value.as_str().is_some_and(|candidate| {
                !allowed.is_some_and(|values| {
                    values
                        .iter()
                        .any(|allowed| allowed.as_str() == Some(candidate))
                })
            }) {
                issues.push(issue(
                    path.clone(),
                    "enum",
                    "value is not declared by the schema",
                ));
            }
        }
        if let Some(number) = value.as_f64()
            && (parameter.min.is_some_and(|minimum| number < minimum)
                || parameter.max.is_some_and(|maximum| number > maximum))
        {
            issues.push(issue(path, "range", "value is outside the declared range"));
        }
    }
}

fn validate_datetime_options(
    base: &str,
    options: &serde_json::Map<String, Value>,
    report_container_type: bool,
    issues: &mut Vec<ValidationIssue>,
) {
    let Some(value) = options.get("blocks") else {
        return;
    };
    let Some(blocks) = value.as_array() else {
        if report_container_type {
            issues.push(issue(
                format!("{base}.blocks"),
                "type",
                "expected an ordered string list",
            ));
        }
        return;
    };
    if blocks.is_empty() || blocks.len() > DATETIME_BLOCK_LIMIT {
        issues.push(issue(
            format!("{base}.blocks"),
            "length",
            format!("expected between 1 and {DATETIME_BLOCK_LIMIT} blocks"),
        ));
    }
    for (index, block) in blocks.iter().enumerate() {
        let path = format!("{base}.blocks[{index}]");
        let Some(block) = block.as_str() else {
            issues.push(issue(path, "type", "expected a string block identifier"));
            continue;
        };
        if let Some(text) = block.strip_prefix("literal:") {
            if text.is_empty()
                || text.chars().count() > DATETIME_LITERAL_LIMIT
                || text.chars().any(char::is_control)
            {
                issues.push(issue(
                    path,
                    "literal",
                    format!(
                        "literal text must contain 1 to {DATETIME_LITERAL_LIMIT} printable characters"
                    ),
                ));
            }
        } else if !DATETIME_BLOCKS.contains(&block) {
            issues.push(issue(
                path,
                "unknown_block",
                format!("unknown datetime block `{block}`"),
            ));
        }
    }
}

fn validate_active_window_options(
    base: &str,
    options: &serde_json::Map<String, Value>,
    issues: &mut Vec<ValidationIssue>,
) {
    if let Some(controls) = options.get("controls").and_then(Value::as_array) {
        let mut seen = HashSet::new();
        for (index, control) in controls.iter().enumerate() {
            let Some(control) = control.as_str() else {
                continue;
            };
            let path = format!("{base}.controls[{index}]");
            if !matches!(control, "minimize" | "maximize" | "close") {
                issues.push(issue(
                    path,
                    "unknown_control",
                    format!("unknown Active window control `{control}`"),
                ));
            } else if !seen.insert(control) {
                issues.push(issue(
                    path,
                    "duplicate_control",
                    format!("duplicate Active window control `{control}`"),
                ));
            }
        }
    }
    if let Some(ellipsis) = options.get("ellipsis").and_then(Value::as_str)
        && (ellipsis.chars().count() > 8 || ellipsis.chars().any(char::is_control))
    {
        issues.push(issue(
            format!("{base}.ellipsis"),
            "length",
            "ellipsis must contain at most 8 printable characters",
        ));
    }
}

/// `[launcher]`: closed values, bounded width, and a shortcut the Launcher can register.
fn validate_launcher(launcher: &config::LauncherConfig, issues: &mut Vec<ValidationIssue>) {
    if !config::LAUNCHER_PRESENTATIONS.contains(&launcher.presentation.as_str()) {
        issues.push(issue(
            "launcher.presentation",
            "enum",
            "expected `flyout` or `fullscreen`",
        ));
    }
    if !config::LAUNCHER_FULLSCREEN_POLICIES.contains(&launcher.fullscreen.as_str()) {
        issues.push(issue(
            "launcher.fullscreen",
            "enum",
            "expected `ignore` or `open`",
        ));
    }
    if !config::LAUNCHER_WIDTH_RANGE.contains(&launcher.width) {
        issues.push(issue(
            "launcher.width",
            "range",
            format!(
                "expected {} to {} pixels",
                config::LAUNCHER_WIDTH_RANGE.start(),
                config::LAUNCHER_WIDTH_RANGE.end()
            ),
        ));
    }
    // An enabled Launcher without a shortcut is valid: the Start button can still open it.
    if !launcher.shortcut.is_empty()
        && let Err(error) = loof_ipc::launcher::Shortcut::parse(&launcher.shortcut)
    {
        issues.push(issue("launcher.shortcut", "shortcut", error.to_string()));
    }
}

fn validate_config(cfg: &config::Config) -> Vec<ValidationIssue> {
    let mut issues = Vec::new();
    if cfg.version != config::CURRENT_CONFIG_VERSION {
        issues.push(issue(
            "version",
            "unsupported_version",
            format!("expected schema version {}", config::CURRENT_CONFIG_VERSION),
        ));
    }
    if cfg.bar.is_some() || cfg.dock.is_some() {
        issues.push(issue(
            "$",
            "legacy_schema",
            "legacy `bar` and `dock` sections cannot be saved by Settings",
        ));
    }
    if cfg.surfaces.is_empty() {
        issues.push(issue(
            "surface",
            "empty",
            "at least one explicit surface is required",
        ));
    } else if !cfg.surfaces.iter().any(config::SurfaceConfig::is_enabled) {
        // A surface in standby has no window, and Settings is reached from the desktop.
        issues.push(issue(
            "surface",
            "none_on_desktop",
            "at least one Bar or Dock must stay on the desktop: turn one back on",
        ));
    }
    if cfg
        .fullscreen_saving
        .as_deref()
        .is_some_and(|value| !config::FULLSCREEN_SAVING_VALUES.contains(&value))
    {
        issues.push(issue(
            "fullscreen_saving",
            "enum",
            "expected `normal`, `economy` or `standby`",
        ));
    }
    if cfg
        .customize_modifier
        .as_deref()
        .is_some_and(|value| !config::CUSTOMIZE_MODIFIER_VALUES.contains(&value))
    {
        issues.push(issue(
            "customize_modifier",
            "enum",
            "expected `shift` or `ctrl`",
        ));
    }
    validate_launcher(&cfg.launcher, &mut issues);
    validate_type_defaults("defaults.bar", &cfg.defaults.bar, false, &mut issues);
    validate_type_defaults("defaults.dock", &cfg.defaults.dock, true, &mut issues);
    let mut names = HashSet::new();
    for (index, surface) in cfg.surfaces.iter().enumerate() {
        let base = format!("surface[{index}]");
        match SurfaceId::new_public(&surface.name) {
            Ok(id) if id.as_str() == surface.name => {
                if !names.insert(id) {
                    issues.push(issue(
                        format!("{base}.name"),
                        "duplicate",
                        "surface names must be unique",
                    ));
                }
            }
            Ok(id) => issues.push(issue(
                format!("{base}.name"),
                "not_canonical",
                format!("use the canonical identifier `{id}`"),
            )),
            Err(error) => issues.push(issue(
                format!("{base}.name"),
                "invalid_identifier",
                error.to_string(),
            )),
        }
        if surface.edge_is_unknown() {
            issues.push(issue(
                format!("{base}.edge"),
                "enum",
                format!("expected one of: {}", surface.edges().join(", ")),
            ));
        }
        for (key, present) in [
            ("windows", surface.windows.is_some()),
            ("preview", surface.preview.is_some()),
            ("group_pinned", surface.group_pinned.is_some()),
        ] {
            if present {
                issues.push(issue(
                    format!("{base}.{key}"),
                    "legacy_scope",
                    format!("{key} belongs to the Dock `applications` module since config v6"),
                ));
            }
        }
        let bar = matches!(surface.kind, config::SurfaceKind::Bar);
        for (key, value) in [
            ("thickness", surface.thickness),
            ("reserved", surface.reserved),
        ] {
            check_length(&base, key, value, bar && key == "reserved", &mut issues);
        }
        for (key, value, minimum, maximum) in [
            ("auto_hide_delay", surface.auto_hide_delay, 0, 60_000),
            ("auto_hide_wake", surface.auto_hide_wake, 1, 1_024),
            (
                "auto_hide_wake_delay",
                surface.auto_hide_wake_delay,
                0,
                60_000,
            ),
        ] {
            if value.is_some_and(|number| number < minimum || number > maximum) {
                issues.push(issue(
                    format!("{base}.{key}"),
                    "range",
                    format!("expected an integer between {minimum} and {maximum}"),
                ));
            }
        }
        if surface.collapsed_hint_fixed_width.is_some_and(|length| {
            !(config::COLLAPSED_HINT_FIXED_WIDTH.0..=config::COLLAPSED_HINT_FIXED_WIDTH.1)
                .contains(&length)
        }) {
            issues.push(issue(
                format!("{base}.collapsed_hint_fixed_width"),
                "range",
                format!(
                    "expected an integer between {} and {}",
                    config::COLLAPSED_HINT_FIXED_WIDTH.0,
                    config::COLLAPSED_HINT_FIXED_WIDTH.1
                ),
            ));
        }
        for (key, unknown, expected) in [
            (
                "collapsed_hint",
                surface.collapsed_hint_is_unknown(),
                "handle, none",
            ),
            (
                "collapsed_hint_width",
                surface.collapsed_hint_width_is_unknown(),
                "dock, fixed",
            ),
        ] {
            if unknown {
                issues.push(issue(
                    format!("{base}.{key}"),
                    "enum",
                    format!("expected one of: {expected}"),
                ));
            }
        }
        if surface
            .monitor
            .as_deref()
            .is_some_and(|value| value.trim().is_empty())
        {
            issues.push(issue(
                format!("{base}.monitor"),
                "empty",
                "monitor cannot be empty",
            ));
        }
        if !surface.pinned.is_empty() {
            issues.push(issue(
                format!("{base}.pinned"),
                "runtime_state",
                "pinned applications belong to runtime state, not gloof.toml",
            ));
        }
        if surface.hide_taskbar.is_some() {
            issues.push(issue(
                format!("{base}.hide_taskbar"),
                "wrong_scope",
                "hide_taskbar is a root setting",
            ));
        }
        let applications_count = surface
            .start
            .iter()
            .chain(&surface.center)
            .chain(&surface.end)
            .filter(|module| module.kind() == "applications")
            .count();
        if matches!(surface.kind, config::SurfaceKind::Dock) && applications_count > 1 {
            issues.push(issue(
                format!("{base}.center"),
                "duplicate_module",
                "a Dock can contain at most one `applications` module",
            ));
        }
        let active_window_count = surface
            .start
            .iter()
            .chain(&surface.center)
            .chain(&surface.end)
            .filter(|module| module.kind() == "active_window")
            .count();
        if matches!(surface.kind, config::SurfaceKind::Bar) && active_window_count > 1 {
            issues.push(issue(
                format!("{base}.center"),
                "duplicate_module",
                "a Bar can contain at most one `active_window` module",
            ));
        }
        for (zone, modules) in [
            ("start", &surface.start),
            ("center", &surface.center),
            ("end", &surface.end),
        ] {
            for (module_index, module) in modules.iter().enumerate() {
                let module_base = format!("{base}.{zone}[{module_index}]");
                if module.kind().trim().is_empty() {
                    issues.push(issue(
                        format!("{module_base}.type"),
                        "empty",
                        "module type cannot be empty",
                    ));
                }
                if matches!(module.kind(), "clock" | "date") {
                    issues.push(issue(
                        format!("{module_base}.type"),
                        "legacy_module",
                        "legacy `clock` and `date` modules must be migrated to `datetime`",
                    ));
                }
                if module.kind() == "datetime"
                    && let Some(options) = module.options()
                {
                    validate_datetime_options(&module_base, options, true, &mut issues);
                } else if module.kind() == "active_window"
                    && let Some(options) = module.options()
                {
                    validate_active_window_options(&module_base, options, &mut issues);
                }
            }
        }
    }
    issues
}

/// A surface length in px: 1 to 4096, or 0 too for a Status bar's reserved band.
fn check_length(
    base: &str,
    key: &str,
    value: Option<f32>,
    zero_allowed: bool,
    issues: &mut Vec<ValidationIssue>,
) {
    let minimum = if zero_allowed { 0.0 } else { 1.0 };
    if value.is_some_and(|number| !number.is_finite() || !(minimum..=4096.0).contains(&number)) {
        issues.push(issue(
            format!("{base}.{key}"),
            "range",
            format!("expected a finite number between {minimum} and 4096"),
        ));
    }
}

fn validate_type_defaults(
    base: &str,
    defaults: &config::SurfaceTypeDefaults,
    dock: bool,
    issues: &mut Vec<ValidationIssue>,
) {
    // A Dock rests against any edge; a Bar stays at the top or the bottom.
    let edges: &[&str] = if dock {
        &["top", "bottom", "left", "right"]
    } else {
        &["top", "bottom"]
    };
    if defaults
        .edge
        .as_deref()
        .is_some_and(|edge| !edges.contains(&edge.trim().to_ascii_lowercase().as_str()))
    {
        issues.push(issue(
            format!("{base}.edge"),
            "enum",
            format!("expected one of: {}", edges.join(", ")),
        ));
    }
    for (key, present) in [
        ("windows", defaults.windows.is_some()),
        ("preview", defaults.preview.is_some()),
        ("group_pinned", defaults.group_pinned.is_some()),
    ] {
        if present {
            issues.push(issue(
                format!("{base}.{key}"),
                "legacy_scope",
                format!("{key} belongs to defaults.modules.applications since config v6"),
            ));
        }
    }
    for (key, value) in [
        ("thickness", defaults.thickness),
        ("reserved", defaults.reserved),
    ] {
        check_length(base, key, value, !dock && key == "reserved", issues);
    }
    // A Status bar reserves its own band, 0 letting it float: the reservation mode stays
    // Dock-only.
    if !dock && defaults.reserves_space.is_some() {
        issues.push(issue(
            format!("{base}.reserves_space"),
            "not_applicable",
            "reservation mode defaults apply only to docks",
        ));
    }
    for (key, value, minimum, maximum) in [
        ("auto_hide_delay", defaults.auto_hide_delay, 0, 60_000),
        ("auto_hide_wake", defaults.auto_hide_wake, 1, 1_024),
        (
            "auto_hide_wake_delay",
            defaults.auto_hide_wake_delay,
            0,
            60_000,
        ),
    ] {
        if value.is_some_and(|number| number < minimum || number > maximum) {
            issues.push(issue(
                format!("{base}.{key}"),
                "range",
                format!("expected an integer between {minimum} and {maximum}"),
            ));
        }
    }
    if defaults.collapsed_hint_fixed_width.is_some_and(|length| {
        !(config::COLLAPSED_HINT_FIXED_WIDTH.0..=config::COLLAPSED_HINT_FIXED_WIDTH.1)
            .contains(&length)
    }) {
        issues.push(issue(
            format!("{base}.collapsed_hint_fixed_width"),
            "range",
            format!(
                "expected an integer between {} and {}",
                config::COLLAPSED_HINT_FIXED_WIDTH.0,
                config::COLLAPSED_HINT_FIXED_WIDTH.1
            ),
        ));
    }
    for (key, value, expected) in [
        (
            "collapsed_hint",
            defaults.collapsed_hint.as_deref(),
            &["handle", "none"][..],
        ),
        (
            "collapsed_hint_width",
            defaults.collapsed_hint_width.as_deref(),
            &["dock", "fixed"][..],
        ),
    ] {
        if value
            .is_some_and(|value| !expected.contains(&value.trim().to_ascii_lowercase().as_str()))
        {
            issues.push(issue(
                format!("{base}.{key}"),
                "enum",
                format!("expected one of: {}", expected.join(", ")),
            ));
        }
    }
    if !dock {
        for (key, present) in [
            ("on_top", defaults.on_top.is_some()),
            ("collapsed_hint", defaults.collapsed_hint.is_some()),
            (
                "collapsed_hint_width",
                defaults.collapsed_hint_width.is_some(),
            ),
            (
                "collapsed_hint_fixed_width",
                defaults.collapsed_hint_fixed_width.is_some(),
            ),
        ] {
            if present {
                issues.push(issue(
                    format!("{base}.{key}"),
                    "not_applicable",
                    "Dock behavior defaults apply only to docks",
                ));
            }
        }
    }
}

mod save_activity;

#[cfg(test)]
mod instance_save_tests;

#[cfg(test)]
mod removed_surface_tests {
    use super::*;

    fn config_of(text: &str) -> config::Config {
        toml::from_str(text).expect("a configuration")
    }

    #[test]
    fn a_save_that_drops_surfaces_names_them_with_their_modules_and_a_save_that_keeps_them_says_nothing()
     {
        let before = config_of(
            r#"
            version = 12
            [[surface]]
            type = "bar"
            name = "main"
            start = ["clock"]
            [[surface]]
            type = "dock"
            name = "dock-main"
            center = ["applications", "clock", "battery"]
            "#,
        );
        assert_eq!(removed_surfaces(&before, &before), None);
        let after = config_of(
            r#"
            version = 12
            [[surface]]
            type = "bar"
            name = "main"
            start = ["clock"]
            "#,
        );
        let details = removed_surfaces(&before, &after).expect("a surface goes");
        assert_eq!(
            details,
            json!({
                "removed": [{ "name": "dock-main", "kind": "dock", "modules": 3 }],
                "kept": ["main"],
            })
        );
        // An added surface is not a removal.
        assert_eq!(removed_surfaces(&after, &before), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};

    use base64::Engine;
    use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir()
            .join(format!("loof-settings-{name}-{}", std::process::id()))
            .join("gloof.toml")
    }

    #[test]
    fn the_default_layout_is_the_surfaces_of_the_default_configuration() {
        let layout = default_layout_command().unwrap();
        let surfaces = layout["surface"].as_array().unwrap();
        let types: Vec<_> = surfaces
            .iter()
            .map(|surface| surface["type"].as_str().unwrap_or_default())
            .collect();
        assert_eq!(types, ["bar", "dock"]);
        // Put into a configuration, it is valid: Settings can save it as it is.
        let mut config = serde_json::to_value(config::Config::default()).unwrap();
        config["surface"] = layout["surface"].clone();
        let (_, issues) = parse_and_validate(Some(config), None);
        assert!(issues.is_empty(), "{issues:?}");
    }

    #[test]
    fn the_launcher_table_is_validated_and_never_reported_as_unknown() {
        let mut config = serde_json::to_value(config::Config::default()).unwrap();
        // The defaults are valid, and a `[launcher]` table is a known key.
        let (_, issues) = parse_and_validate(Some(config.clone()), None);
        assert!(issues.is_empty(), "{issues:?}");
        config["launcher"] = json!({
            "enabled": true,
            "shortcut": "Ctrl+Alt+Space",
            "presentation": "fullscreen",
            "width": 640,
            "fullscreen": "open",
        });
        let (cfg, issues) = parse_and_validate(Some(config.clone()), None);
        assert!(issues.is_empty(), "{issues:?}");
        assert!(cfg.unwrap().launcher.enabled);
        // An enabled Launcher without a shortcut is valid: the Start button can open it.
        config["launcher"] = json!({ "enabled": true });
        assert!(parse_and_validate(Some(config.clone()), None).1.is_empty());

        config["launcher"] = json!({
            "shortcut": "Space",
            "presentation": "split",
            "width": 100,
            "fullscreen": "sometimes",
        });
        let (_, issues) = parse_and_validate(Some(config), None);
        let paths: Vec<(&str, &str)> = issues
            .iter()
            .map(|issue| (issue.path.as_str(), issue.code))
            .collect();
        assert_eq!(
            paths,
            [
                ("launcher.fullscreen", "enum"),
                ("launcher.presentation", "enum"),
                ("launcher.shortcut", "shortcut"),
                ("launcher.width", "range"),
            ]
        );
    }

    #[test]
    fn material_support_explains_windows_and_transparency_gates() {
        let old = material_support_snapshot_for(Some(26_100), Some(true), Ok(()));
        assert_eq!(old["wallpaper"]["status"], "compatible");
        assert_eq!(old["custom_blur"]["status"], "incompatible");
        // The sentence says what the PC has and that the Theme stays usable.
        assert_eq!(
            old["custom_blur"]["reason"],
            "Blur and Glass need Windows build 28000 (26H1). This PC has build 26100, so this theme uses Windows Blur instead."
        );
        let older = material_support_snapshot_for(Some(19_045), Some(true), Ok(()));
        assert_eq!(
            older["wallpaper"]["reason"],
            "Windows Blur needs Windows build 22000. This PC has build 19045."
        );

        let opaque = material_support_snapshot_for(Some(28_020), Some(false), Ok(()));
        assert_eq!(opaque["wallpaper"]["status"], "preference_off");
        assert_eq!(opaque["custom_blur"]["status"], "compatible");
        assert!(
            opaque["wallpaper"]["reason"]
                .as_str()
                .unwrap()
                .contains("transparency effects are disabled")
        );

        let unknown = material_support_snapshot_for(None, None, Ok(()));
        assert_eq!(unknown["wallpaper"]["status"], "unknown");
        assert_eq!(unknown["custom_blur"]["status"], "unknown");

        // Sufficient build but capture impossible (driver, GPU): incompatible, with the cause.
        let no_device =
            material_support_snapshot_for(Some(28_020), Some(true), Err("no device.".into()));
        assert_eq!(no_device["custom_blur"]["status"], "incompatible");
        assert!(
            no_device["custom_blur"]["reason"]
                .as_str()
                .unwrap()
                .ends_with("no device.")
        );
        assert_eq!(no_device["wallpaper"]["status"], "compatible");
    }

    /// The real probe runs without panicking and without depending on an already-open COM
    /// apartment.
    #[test]
    fn the_capture_probe_runs_on_this_machine() {
        eprintln!("capture probe: {:?}", probe_capture_capability());
    }

    /// A `glow.gloof-effect` archive holding `files` (name, text).
    fn effect_archive(files: &[(&str, &str)]) -> Value {
        let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default();
        for (name, body) in files {
            archive.start_file(*name, options).unwrap();
            archive.write_all(body.as_bytes()).unwrap();
        }
        let bytes = archive.finish().unwrap().into_inner();
        json!({
            "filename": "glow.gloof-effect",
            "archive_base64": BASE64_STANDARD.encode(bytes),
        })
    }

    /// A format 3 Effect that targets the Docks and writes nothing.
    const GLOW_MANIFEST: &str = "format = 3\nid = \"glow\"\nname = \"Glow\"\nversion = \"1.0.0\"\ntargets = [\"dock\"]\nzones = [\"dock.icon.glow\"]\n";

    fn module_archive(id: &str) -> Value {
        let manifest = format!(
            "format = 1\nid = \"{id}\"\nname = \"Tides\"\nversion = \"1.0.0\"\nsurfaces = [\"bar\"]\ntopics = [\"net\"]\nview = \"view.js\"\n\n[options.compact]\nkind = \"boolean\"\nlabel = \"Compact\"\ndescription = \"Use a compact layout.\"\ndefault = false\n"
        );
        let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default();
        archive.start_file("module.toml", options).unwrap();
        archive.write_all(manifest.as_bytes()).unwrap();
        archive.start_file("view.js", options).unwrap();
        archive
            .write_all(b"({ mount(root) { root.textContent = 'Tides'; } })")
            .unwrap();
        let bytes = archive.finish().unwrap().into_inner();
        json!({
            "filename": format!("{id}.gloof-module"),
            "archive_base64": BASE64_STANDARD.encode(bytes),
        })
    }

    fn snapshot_parts(state: &SettingsState) -> (String, Value) {
        let ToUi::SettingsSnapshot {
            revision, config, ..
        } = state.snapshot().expect("snapshot")
        else {
            panic!("expected Settings snapshot")
        };
        (revision, config)
    }

    /// The Themes shipped bundled with gloof when the goldens were captured, less the two it no longer
    /// ships (`crate::themes::BUNDLED_THEME_PRESETS`), in the
    /// order the golden fixtures were captured (see
    /// `crates/loof-core/tests/fixtures/settings-snapshot-golden/`).
    const GOLDEN_BUNDLED_THEME_IDS: [&str; 6] = [
        "gloof",
        "nord",
        "catppuccin-mocha",
        "everforest",
        "windows-11-dark",
        "dark-11-unglassy",
    ];

    /// Fresh install, `theme_id` made active, `SettingsSnapshot.appearance` extracted and its
    /// volatile fields neutralized (see `neutralize_golden_appearance`). The golden fixtures under
    /// `crates/loof-core/tests/fixtures/settings-snapshot-golden/*.json` were captured from an
    /// equivalent harness in a temporary worktree pinned at b306473f,
    /// built straight from `ThemeLibrary::composed_values` there too rather than through
    /// `SettingsState`/its 4 legacy CSS files: at b306473f, `SettingsSnapshot.appearance` is
    /// actually re-read from those CSS files on every snapshot (`read_appearance`), and a truly
    /// fresh install's `theme.css` et al. (the starter CSS of that commit) had quietly drifted from the
    /// bundled `GLOOF_THEME_OVERRIDES` table it otherwise matches once a Theme is (re-)activated
    /// through the normal path — an unrelated, pre-existing inconsistency that predates this whole
    /// migration. Driving both captures from the Theme *document* instead of any CSS text is what
    /// isolates the comparison to what this change touched.
    fn golden_appearance_snapshot_for(theme_id: &str) -> Value {
        let path = temp_path(&format!("golden-{theme_id}"));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let state = SettingsState::new_at(path, config::Config::default()).unwrap();
        if theme_id != "gloof" {
            state
                .handle_command(
                    loof_ipc::settings::method::THEME_ACTIVATE,
                    &json!({ "theme_id": theme_id }),
                )
                .expect("activate bundled Theme");
        }
        let ToUi::SettingsSnapshot { mut appearance, .. } = state.snapshot().expect("snapshot")
        else {
            panic!("expected Settings snapshot")
        };
        neutralize_golden_appearance(&mut appearance);
        appearance
    }

    /// Blanks out or removes the fields that are out of this golden's scope — Theme rendering —
    /// or depend only on internal storage/hashing details, never on the Theme's actual rendered
    /// content, listed explicitly per the coordinator's instruction:
    /// - `appearance.revision` (sha256 of the active composed values' JSON serialization) — the
    ///   only field it is allowed to change here (a stored profile's on-disk byte
    ///   layout changed shape, CSS-name keys became ids, so its content hash changed too, which is
    ///   expected and not a rendering regression)
    /// - `appearance.library.themes[].revision` — same reasoning, per stored Theme
    /// - `appearance.material_support` — Windows build/transparency introspection `snapshot()`
    ///   appends to `appearance` for an unrelated reason; the b306473f golden fixtures were built
    ///   straight from `ThemeLibrary` (see the long comment above `golden_appearance_snapshot_for`)
    ///   and never had this field to begin with
    fn neutralize_golden_appearance(appearance: &mut Value) {
        if let Some(object) = appearance.as_object_mut() {
            object.insert("revision".to_owned(), json!("<revision>"));
            object.remove("material_support");
        }
        if let Some(themes) = appearance
            .get_mut("library")
            .and_then(|library| library.get_mut("themes"))
            .and_then(Value::as_array_mut)
        {
            for theme in themes {
                if let Some(object) = theme.as_object_mut() {
                    object.insert("revision".to_owned(), json!("<revision>"));
                }
            }
        }
    }

    /// Every JSON object in `value` whose keys are *all* legacy CSS custom-property names
    /// (`--foo`) has those keys translated in place to their canonical registry id
    /// (`crate::theme_keys::id_for_css_name`, a name the registry doesn't know is kept as-is).
    /// Recurses through every object/array otherwise. Used only to adapt
    /// the pre-3B golden fixtures (still CSS-named) for comparison against the now id-keyed
    /// snapshot, never on live data.
    fn translate_golden_fixture_keys_to_ids(value: &mut Value) {
        match value {
            Value::Object(map) => {
                if !map.is_empty() && map.keys().all(|key| key.starts_with("--")) {
                    let translated: serde_json::Map<String, Value> = std::mem::take(map)
                        .into_iter()
                        .map(|(name, entry)| {
                            let id = crate::theme_keys::id_for_css_name(&name)
                                .map(str::to_owned)
                                .unwrap_or(name);
                            (id, entry)
                        })
                        .collect();
                    *map = translated;
                } else {
                    for entry in map.values_mut() {
                        translate_golden_fixture_keys_to_ids(entry);
                    }
                }
            }
            Value::Array(items) => {
                for item in items {
                    translate_golden_fixture_keys_to_ids(item);
                }
            }
            _ => {}
        }
    }

    /// A handful of ids whose *value* legitimately diverges from the b306473f golden for reasons
    /// already true before this step's own changes,
    /// so out of this golden's scope (it only guards "nothing changed but the key space"):
    /// - `{bar,dock}.modules.applications.icons.*`: an earlier change gave the Bar/Dock
    ///   Applications icon-treatment params a pure alias default to their shared Modules
    ///   parent (a Module present on several objects inherits by
    ///   alias) — the golden predates that consolidation, when Bar and Dock each carried an
    ///   independent literal. Now they follow their object (`bar.app-icons.*`), whose
    ///   defaults are the same.
    /// - The colours that carried a sibling opacity before the merge of opacities into colours, and
    ///   the opacities of the
    ///   seven layers: the alpha is the colour's now, the golden holds the colour without it and the
    ///   opacity apart. What the renderer draws did not change, and that is proved by
    ///   `crate::effective_golden` against a golden of the drawn colours.
    fn golden_value_divergence_is_known(id: &str) -> bool {
        (id.starts_with("bar.modules.applications.icons.")
            || id.starts_with("dock.modules.applications.icons."))
            || crate::effective_golden::alpha_moved(id)
            || id.starts_with("dock.frame.composed.")
    }

    /// `current` is now a Theme's own SPARSE document (no more registry-defaults
    /// merge), while the golden fixture was captured from a DENSE one — so a golden id absent
    /// from `current` is no longer automatically a divergence, the way it would have been under
    /// a byte-for-byte key/value comparison. Instead: does `current`, resolved
    /// through the registry's own inheritance chain (`crate::style::LegacyResolution`, the exact
    /// typed comparison the real render pipeline and `strip_redundant_keys` both use), actually
    /// produce the golden's value for that id? This subsumes the old `golden_values_match`
    /// string-formatting tolerance for free (the evaluator parses `".82"`/`"0.82"`,
    /// `"rgba(0,0,0,1)"`/`"rgba(0, 0, 0, 1)"` etc. as the same typed `Value`) — an explicit sparse
    /// override is still checked exactly the same way, since `changes` compares against `current`
    /// WITH that id's golden value substituted in, either way.
    fn assert_values_match_golden(
        theme_id: &str,
        label: &str,
        current: &BTreeMap<String, String>,
        golden: &Value,
        resolution: &crate::style::LegacyResolution,
    ) {
        let Some(golden) = golden.as_object() else {
            panic!("Theme `{theme_id}`, {label}: golden is not an object");
        };
        for (id, golden_value) in golden {
            if golden_value_divergence_is_known(id) {
                continue;
            }
            let golden_value = golden_value.as_str().unwrap_or_default();
            match resolution.changes(current, id, golden_value) {
                Some(true) => panic!(
                    "Theme `{theme_id}`, {label}: `{id}` diverged from the pre-3b/3c golden \
                     (golden={golden_value:?}, current resolves to a different typed value)"
                ),
                Some(false) => {}
                None => {}
            }
        }
    }

    /// For every bundled Theme, every OTHER bundled Theme/layer's own document must still *resolve* to
    /// the same values, id for id, as the earlier capture. Two things changed the comparison
    /// itself needs to account for, on top of the id-keying already handled:
    /// - a later change made every document sparse (no more registry-defaults merge) — the golden was
    ///   captured dense, so a golden id absent from `current` is expected, not a divergence, as
    ///   long as `current`'s own inheritance chain still resolves it to the golden's value
    ///   (`assert_values_match_golden`'s own doc comment);
    /// - the top-level `appearance.values` (the active Theme's *composed* stack, distinct from any
    ///   one stored document) is no longer meaningfully comparable against a per-Theme golden
    ///   fixture at all — dropped from this golden, which now only checks each Theme's own
    ///   document, since the equivalence is about own documents.
    ///
    /// The highlight opacities left the fixtures (the diagonal reflection over a material is
    /// gone, nothing reads them, their keys are retired); no other line was touched.
    ///
    /// The fixtures themselves are not regenerated: this test translates their keys via the
    /// registry's own aliases (the same table `crate::theme_keys` uses) before comparing, tolerates
    /// the two hash fields `neutralize_golden_appearance` blanks, and the pre-existing divergences
    /// `golden_value_divergence_is_known` names explicitly. The registry having grown new params
    /// since this golden was captured is not a divergence: only every id the golden itself declares
    /// is checked.
    #[test]
    fn settings_snapshot_appearance_matches_the_pre_3b_3c_golden_for_every_bundled_theme() {
        let resolution = crate::style::LegacyResolution::new();
        for theme_id in GOLDEN_BUNDLED_THEME_IDS {
            let golden_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/settings-snapshot-golden")
                .join(format!("{theme_id}.json"));
            let mut golden: Value = serde_json::from_str(
                &std::fs::read_to_string(&golden_path).unwrap_or_else(|error| {
                    panic!(
                        "golden fixture `{}` unreadable: {error}",
                        golden_path.display()
                    )
                }),
            )
            .unwrap();
            translate_golden_fixture_keys_to_ids(&mut golden);
            let current = golden_appearance_snapshot_for(theme_id);
            // The golden predates the bundled layers: it only covers Themes.
            let current_themes: Vec<&Value> = current["library"]["themes"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|theme| theme["kind"] != "layer")
                // A Theme shipped after the golden has nothing to be compared with.
                .filter(|theme| {
                    !theme["id"]
                        .as_str()
                        .is_some_and(|id| crate::themes::BORN_AFTER_THE_GOLDENS.contains(&id))
                })
                .collect();
            let golden_themes = golden["library"]["themes"].as_array().unwrap();
            assert_eq!(
                current_themes.len(),
                golden_themes.len(),
                "Theme `{theme_id}`: bundled Theme/layer count diverged from the golden"
            );
            for (current_theme, golden_theme) in current_themes.iter().zip(golden_themes) {
                let current_values: BTreeMap<String, String> =
                    serde_json::from_value(current_theme["values"].clone()).unwrap();
                assert_values_match_golden(
                    theme_id,
                    &format!("stored Theme `{}`", current_theme["id"]),
                    &current_values,
                    &golden_theme["values"],
                    &resolution,
                );
            }
        }
    }

    /// A user whose Theme (format 13) customised how the popups enter opens gloof after the update:
    /// the Theme sheds those keys (format 14) and Popup motion, adopted at its defaults, takes the
    /// choices over, once. The Panel was set to neither enter nor leave, so it leaves
    /// the Effect's "Applies to".
    #[test]
    fn a_format_13_theme_hands_its_popup_motion_to_surface_motion_at_the_first_open() {
        let path = temp_path("popup-motion-hand-over");
        let root = path.parent().unwrap().to_owned();
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("themes")).unwrap();
        std::fs::write(
            root.join("themes/library.toml"),
            "format = 13\nactive_theme = \"my-theme\"\nactive_layers = []\n",
        )
        .unwrap();
        std::fs::write(
            root.join("themes/my-theme.toml"),
            "format = 13
id = \"my-theme\"
name = \"My theme\"
version = \"1.0.0\"

[values]
\"surfaces.common.animation.enter.preset\" = \"popup-enter-slide-trigger\"
\"surfaces.common.animation.enter.duration\" = \"260ms\"
\"surfaces.common.animation.exit.preset\" = \"popup-exit-zoom-center\"
\"surfaces.panel.animation.enter.preset\" = \"none\"
\"surfaces.panel.animation.exit.preset\" = \"none\"
\"surfaces.panel.frame.radius\" = \"10px\"
",
        )
        .unwrap();

        let state = SettingsState::new_at(path.clone(), config::Config::default()).unwrap();
        let effects = state.effect_runtime().expect("the Effect library opens");
        // The motion went on to the Theme at the start: the popups read it there.
        let theme = state.style_theme_values().unwrap();
        let css = effects
            .effect_css(&loof_ipc::SurfaceId::internal_popup(), Some(&theme))
            .expect("Popup motion styles the popups");
        for declaration in [
            // A slide of the Theme is no zoom and a travel, from where it came.
            "--gloof-effect-surface-motion-zoom: 0;",
            "--gloof-effect-surface-motion-slide: 1;",
            "--gloof-effect-surface-motion-slide-distance: 32px;",
            "--gloof-effect-surface-motion-origin: trigger;",
            "--gloof-effect-surface-motion-enter-duration: 260;",
            // Its zoom out, on the exit's own curve of then.
            "--gloof-effect-surface-motion-exit-mirror: 0;",
            "--gloof-effect-surface-motion-exit-zoom: 1;",
            "--gloof-effect-surface-motion-exit-zoom-from: 0.96;",
            "--gloof-effect-surface-motion-exit-zoom-curve-x1: 0.4;",
            "--gloof-effect-surface-motion-exit-fade: 1;",
            "--gloof-effect-surface-motion-flyout: 1;",
            "--gloof-effect-surface-motion-panel: 0;",
            "--gloof-effect-surface-motion-overlay: 1;",
        ] {
            assert!(css.contains(declaration), "{declaration}\n{css}");
        }
        // The Theme keeps the rest, and no motion.
        let themes = std::fs::read_to_string(root.join("themes/my-theme.toml")).unwrap();
        assert!(
            themes.contains(&format!("format = {}", crate::themes::FORMAT_VERSION)),
            "{themes}"
        );
        assert!(themes.contains("surfaces.panel.frame.radius"), "{themes}");
        assert!(!themes.contains("animation"), "{themes}");
        assert!(root.join("themes/my-theme.toml.v13.bak").exists());
        // A second open hands over nothing and changes nothing.
        let first = std::fs::read_to_string(root.join("effects/library.toml")).unwrap();
        drop(state);
        let reopened = SettingsState::new_at(path, config::Config::default()).unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join("effects/library.toml")).unwrap(),
            first
        );
        drop(reopened);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn snapshot_contains_semantic_config_and_the_registry() {
        let path = temp_path("snapshot");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let state = SettingsState::new_at(path.clone(), config::Config::default()).unwrap();
        let message = state.snapshot().expect("snapshot");
        let ToUi::SettingsSnapshot {
            revision,
            config,
            registry,
            appearance,
            monitors,
            effects,
            modules,
            config_load,
        } = message
        else {
            panic!("expected Settings snapshot")
        };
        assert!(config_load.is_clean());
        assert!(revision.starts_with("sha256:"));
        assert!(appearance["material_support"]["windows_build"].is_number());
        assert!(matches!(
            appearance["material_support"]["wallpaper"]["status"].as_str(),
            Some("compatible" | "preference_off" | "incompatible" | "unknown")
        ));
        assert_eq!(config["version"], config::CURRENT_CONFIG_VERSION);
        // The Module catalog is a `modules.<type>` node now (as a type, `active_window`'s real type
        // carried on `key` since its id segment is kebab.
        assert!(registry["nodes"].as_array().unwrap().iter().any(|node| {
            node["id"] == "modules.active-window"
                && node["label"] == "Active window"
                && node["key"] == "active_window"
                && node["applies_to"] == "bar"
        }));
        for (id, module_type) in [
            ("modules.spacer", "spacer"),
            ("modules.separator", "separator"),
        ] {
            assert!(registry["nodes"].as_array().unwrap().iter().any(|node| {
                node["id"] == id
                    && node["key"].as_str().unwrap_or(module_type) == module_type
                    && node["applies_to"] == "bar,dock"
            }));
        }
        assert!(
            registry["params"]
                .as_array()
                .unwrap()
                .iter()
                .any(|param| param["id"] == "modules.tray.overflow-mode"
                    && param["document"] == "config"
                    && param["key"] == "overflow_mode")
        );
        // The registry is the sole source of
        // Theme AND config parameter metadata now — the legacy CSS schema, the config schema, and
        // the separate snapshot field that used to carry the latter are all retired.
        assert!(!registry["params"].as_array().unwrap().is_empty());
        assert!(!registry["nodes"].as_array().unwrap().is_empty());
        assert!(!registry["roots"].as_array().unwrap().is_empty());
        assert!(
            registry["params"]
                .as_array()
                .unwrap()
                .iter()
                .any(|param| param["id"] == "dock.frame.radius.top-left")
        );
        assert_eq!(effects["available"], true);
        assert_eq!(modules["available"], true);
        assert_eq!(effects["effects"].as_array().unwrap().len(), 6);
        // The bundled Effects moved into the Theme at the start: none is assigned.
        assert_eq!(effects["assignments"], json!([]));
        assert!(
            effects["effects"]
                .as_array()
                .unwrap()
                .iter()
                .all(|effect| effect["protected"] == true && effect["deletable"] == false)
        );
        assert_eq!(appearance["available"], true);
        // `appearance.values` is sparse now (no more registry-defaults merge) —
        // gloof declares its own primary, and leaves `palette.plane.bg` to the registry default.
        assert_eq!(appearance["values"]["palette.primary.500"], "#7f30cd");
        assert!(appearance["values"]["palette.plane.bg"].is_null());
        // `dock.frame.border.width.top`'s own explicit `"0px"` in
        // `GLOOF_THEME_OVERRIDES` was pruned — it was exactly what the id already resolved to via
        // gloof's own `material.border.width` override, once Q8 compares typed, resolved values
        // instead of raw text — so it too is sparse, absent, now.
        assert!(appearance["values"]["dock.frame.border.width.top"].is_null());
        // A fresh library has nothing to migrate, so it activates the bundled factory Theme instead
        // of seeding a duplicate of it under "My theme" (which, being active, could not be deleted).
        assert_eq!(appearance["library"]["active_theme"], "gloof");
        assert!(
            appearance["library"]["themes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|theme| theme["id"] == "gloof" && theme["name"] == "Gloof")
        );
        assert!(
            !appearance["library"]["themes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|theme| theme["id"] == "my-theme"),
            "a fresh install must not carry a migration Theme"
        );
        assert!(monitors.as_array().is_some_and(|values| !values.is_empty()));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn snapshot_removes_deprecated_notification_material() {
        let path = temp_path("notification-material-compat");
        let root = path.parent().unwrap().to_owned();
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let initial: config::Config = toml::from_str(
            r#"
            [[surface]]
            type = "bar"
            name = "bar-main"
            right = [{ type = "notifications", material = "acrylic" }]
            "#,
        )
        .unwrap();
        config::write_atomic(&path, &config::serialize_document(&initial).unwrap()).unwrap();
        let state = SettingsState::new_at(path, initial).unwrap();

        let (_, snapshot) = snapshot_parts(&state);
        assert!(snapshot["surface"][0]["end"][0]["material"].is_null());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn module_import_enriches_validation_and_delete_updates_the_library() {
        let path = temp_path("module-library");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let state = SettingsState::new_at(path.clone(), config::Config::default()).unwrap();
        let imported = state
            .handle_command(
                loof_ipc::settings::method::MODULE_IMPORT,
                &module_archive("tides"),
            )
            .unwrap();
        assert_eq!(imported["status"], "imported");
        assert_eq!(imported["restart_required"], true);
        assert_eq!(imported["modules"]["modules"][0]["id"], "tides");
        assert!(
            imported["registry"]["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|node| node["id"] == "modules.tides")
        );

        let (_, mut candidate) = snapshot_parts(&state);
        let bar = candidate["surface"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|surface| surface["type"] == "bar")
            .unwrap();
        bar["start"] = json!([{ "type": "tides", "compact": true }]);
        let validation = state
            .handle_command(
                loof_ipc::settings::method::VALIDATE,
                &json!({ "config": candidate }),
            )
            .unwrap();
        assert_eq!(validation["valid"], true);

        let deleted = state
            .handle_command(
                loof_ipc::settings::method::MODULE_DELETE,
                &json!({ "id": "tides" }),
            )
            .unwrap();
        assert_eq!(deleted["status"], "deleted");
        assert!(deleted["modules"]["modules"].as_array().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn settings_effect_rpc_inspects_and_commits_one_global_draft() {
        let path = temp_path("effects-rpc");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let state = SettingsState::new_at(path.clone(), config::Config::default()).unwrap();
        let ToUi::SettingsSnapshot { effects, .. } = state.snapshot().unwrap() else {
            panic!("expected Settings snapshot")
        };
        let import = effect_archive(&[("effect.toml", GLOW_MANIFEST)]);
        let inspected = state
            .handle_command(loof_ipc::settings::method::EFFECT_INSPECT, &import)
            .unwrap();
        assert_eq!(inspected["effect"]["id"], "glow");
        assert!(inspected["warnings"].as_array().unwrap().is_empty());
        assert!(inspected["effect"].get("css").is_none());

        // A package that ships CSS is refused with an explicit reason.
        let legacy = effect_archive(&[
            (
                "effect.toml",
                "format = 1\nid = \"glow\"\nname = \"Glow\"\nversion = \"1.0.0\"\ncss = \"effect.css\"\ntargets = [\"dock\"]\nzones = [\"dock.icon.glow\"]\n",
            ),
            ("effect.css", ".dock-item { opacity: .5; }"),
        ]);
        let refused = state
            .handle_command(loof_ipc::settings::method::EFFECT_INSPECT, &legacy)
            .unwrap_err();
        assert!(
            refused
                .message
                .contains("legacy CSS Effects are no longer supported"),
            "{}",
            refused.message
        );

        let saved = state
            .handle_command(
                loof_ipc::settings::method::SAVE,
                &json!({
                    "config_changed": false,
                    "effects": {
                        "expected_revision": effects["revision"],
                        "assignments": effects["assignments"].clone(),
                        "imports": [import],
                        "deletions": []
                    }
                }),
            )
            .unwrap();
        assert_eq!(saved["status"], "saved");
        assert_eq!(saved["restart_required"], false);
        assert!(
            saved["effects"]["effects"]
                .as_array()
                .unwrap()
                .iter()
                .any(|effect| effect["id"] == "glow")
        );
        assert!(saved["effects"].get("import_warnings").is_none());
        assert!(
            path.parent()
                .unwrap()
                .join("effects/glow/effect.toml")
                .is_file()
        );
        // The package format is `effect.toml` alone.
        assert!(
            !path
                .parent()
                .unwrap()
                .join("effects/glow/effect.css")
                .exists()
        );
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn settings_effect_rpc_exports_and_duplicates_an_installed_package() {
        use loof_ipc::settings::method;

        let path = temp_path("effects-export-duplicate");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let state = SettingsState::new_at(path.clone(), config::Config::default()).unwrap();
        let ToUi::SettingsSnapshot { effects, .. } = state.snapshot().unwrap() else {
            panic!("expected Settings snapshot")
        };
        state
            .handle_command(
                method::SAVE,
                &json!({
                    "config_changed": false,
                    "effects": {
                        "expected_revision": effects["revision"],
                        "assignments": effects["assignments"].clone(),
                        "imports": [effect_archive(&[("effect.toml", GLOW_MANIFEST)])],
                        "deletions": []
                    }
                }),
            )
            .unwrap();

        // Export: an archive `settings.effect.inspect` takes back as the same package.
        let exported = state
            .handle_command(method::EFFECT_EXPORT, &json!({ "effect_id": "glow" }))
            .unwrap();
        assert_eq!(exported["status"], "exported");
        assert_eq!(exported["filename"], "Glow.gloof-effect");
        let inspected = state
            .handle_command(
                method::EFFECT_INSPECT,
                &json!({
                    "filename": exported["filename"],
                    "archive_base64": exported["archive_base64"]
                }),
            )
            .unwrap();
        assert_eq!(inspected["effect"]["id"], "glow");

        // Duplicate: the copy and the library that holds it, with a new revision.
        let ToUi::SettingsSnapshot { effects, .. } = state.snapshot().unwrap() else {
            panic!("expected Settings snapshot")
        };
        let duplicated = state
            .handle_command(
                method::EFFECT_DUPLICATE,
                &json!({ "effect_id": "glow", "name": "Glow copy" }),
            )
            .unwrap();
        assert_eq!(duplicated["status"], "duplicated");
        assert_eq!(duplicated["effect_id"], "glow-copy");
        assert_eq!(duplicated["effects"]["available"], true);
        assert_ne!(duplicated["effects"]["revision"], effects["revision"]);
        assert_eq!(
            duplicated["effects"]["assignments"], effects["assignments"],
            "the copy is assigned nowhere"
        );
        let copy = duplicated["effects"]["effects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|effect| effect["id"] == "glow-copy")
            .expect("the copy is in the library");
        assert_eq!(copy["name"], "Glow copy");
        assert_eq!(copy["provenance"]["source"], "duplicate");
        assert_eq!(copy["provenance"]["item"], "glow");
        assert_eq!(copy["protected"], false);

        // Refusals: a missing parameter, an unknown package.
        for (rpc, params) in [
            (method::EFFECT_EXPORT, json!({})),
            (method::EFFECT_DUPLICATE, json!({ "effect_id": "glow" })),
        ] {
            assert_eq!(state.handle_command(rpc, &params).unwrap_err().code, -32602);
        }
        let unknown = state
            .handle_command(method::EFFECT_EXPORT, &json!({ "effect_id": "absent" }))
            .unwrap_err();
        assert_eq!(unknown.code, -32016);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn monitor_choices_expose_virtual_desktop_bounds() {
        let choices = monitor_choices_from(vec![loof_monitor::Monitor {
            device: r"\\.\DISPLAY3".into(),
            primary: true,
            physical_id: Some("edid:LEN:68C7:SERIAL".into()),
            friendly_name: Some("R27qe".into()),
            bounds: loof_monitor::MonitorBounds {
                x: -2560,
                y: 1440,
                width: 2560,
                height: 1440,
            },
        }]);
        let values = choices.as_array().expect("monitor choices");
        assert_eq!(values.len(), 2, "the primary alias remains available");
        assert!(values[0].get("bounds").is_none());
        assert_eq!(values[1]["target"], "edid:LEN:68C7:SERIAL");
        assert_eq!(values[1]["device"], r"\\.\DISPLAY3");
        assert_eq!(
            values[1]["bounds"],
            json!({ "x": -2560, "y": 1440, "width": 2560, "height": 1440 })
        );
    }

    #[test]
    fn validation_reports_stable_paths_and_codes() {
        let path = temp_path("validation");
        let state = SettingsState::new_at(path, config::Config::default()).unwrap();
        let mut draft = serde_json::to_value(config::Config::default()).unwrap();
        draft["surface"][0]["name"] = json!("Dock Left");
        draft["surface"][0]["edge"] = json!("sideways");
        let result = state
            .handle_command(
                loof_ipc::settings::method::VALIDATE,
                &json!({ "config": draft }),
            )
            .unwrap();
        assert_eq!(result["valid"], false);
        let issues = result["issues"].as_array().unwrap();
        assert!(issues.iter().any(|value| {
            value["path"] == "surface[0].name" && value["code"] == "invalid_identifier"
        }));
        assert!(
            issues
                .iter()
                .any(|value| { value["path"] == "surface[0].edge" && value["code"] == "enum" })
        );
    }

    #[test]
    fn unknown_draft_fields_surface_as_issues() {
        // A typo'd key must surface as an unknown_field issue instead of being silently dropped on
        // save (F11): serde only ignores unknown fields, so without detection the edit vanishes.
        let path = temp_path("unknown-field");
        let state = SettingsState::new_at(path, config::Config::default()).unwrap();
        let mut draft = serde_json::to_value(config::Config::default()).unwrap();
        draft["hide_taskbr"] = json!(true); // typo for hide_taskbar
        let result = state
            .handle_command(
                loof_ipc::settings::method::VALIDATE,
                &json!({ "config": draft }),
            )
            .unwrap();
        assert_eq!(result["valid"], false);
        let issues = result["issues"].as_array().unwrap();
        assert!(
            issues.iter().any(|value| {
                value["code"] == "unknown_field"
                    && value["path"]
                        .as_str()
                        .is_some_and(|path| path.contains("hide_taskbr"))
            }),
            "a typo'd key must surface as unknown_field: {issues:?}"
        );
    }

    #[test]
    fn a_status_bar_takes_its_height_and_a_reserved_space_down_to_zero() {
        // Independent height and band; a zero band lets the Bar float.
        let path = temp_path("bar-height-and-band");
        let state = SettingsState::new_at(path, config::Config::default()).unwrap();
        let validate = |draft: &Value| {
            state
                .handle_command(
                    loof_ipc::settings::method::VALIDATE,
                    &json!({ "config": draft }),
                )
                .unwrap()
        };
        let mut draft = serde_json::to_value(config::Config::default()).unwrap();
        draft["defaults"]["bar"] = json!({ "thickness": 30, "reserved": 36 });
        let bar = draft["surface"]
            .as_array()
            .unwrap()
            .iter()
            .position(|surface| surface["type"] == "bar")
            .expect("default config has a bar");
        draft["surface"][bar]["thickness"] = json!(40);
        draft["surface"][bar]["reserved"] = json!(0);
        let result = validate(&draft);
        assert_eq!(result["valid"], true, "{:?}", result["issues"]);

        draft["surface"][bar]["thickness"] = json!(0);
        let issues = validate(&draft)["issues"].as_array().unwrap().clone();
        let path = format!("surface[{bar}].thickness");
        assert!(
            issues
                .iter()
                .any(|issue| issue["path"] == path && issue["code"] == "range"),
            "a bar keeps a visible height: {issues:?}"
        );
    }

    #[test]
    fn empty_surface_name_is_synthesized_not_rejected() {
        // F37 (option A): a [[surface]] without a name runs fine (the loader synthesizes it from the
        // type), so Settings must adopt it — normalized name = type — instead of rejecting the file.
        let path = temp_path("empty-name");
        let state = SettingsState::new_at(path, config::Config::default()).unwrap();
        let mut draft = serde_json::to_value(config::Config::default()).unwrap();
        draft["surface"][0]["name"] = json!(""); // as a hand-edited runnable file might leave it
        let result = state
            .handle_command(
                loof_ipc::settings::method::VALIDATE,
                &json!({ "config": draft }),
            )
            .unwrap();
        assert_eq!(
            result["valid"], true,
            "a runnable file with a synthesizable name must validate: {}",
            result["issues"]
        );
    }

    #[test]
    fn validation_covers_type_defaults() {
        let path = temp_path("validation-defaults");
        let state = SettingsState::new_at(path, config::Config::default()).unwrap();
        let mut draft = serde_json::to_value(config::Config::default()).unwrap();
        draft["defaults"] = json!({
            "bar": { "edge": "left", "reserved": 40, "reserves_space": true, "preview": false },
            "dock": {
                "edge": "sideways",
                "thickness": 0,
                "windows": "current_monitor",
                "group_pinned": "center",
                "auto_hide_wake": 0
            }
        });
        let result = state
            .handle_command(
                loof_ipc::settings::method::VALIDATE,
                &json!({ "config": draft }),
            )
            .unwrap();
        assert_eq!(result["valid"], false);
        let issues = result["issues"].as_array().unwrap();
        // A Status bar inherits a reserved band: no issue. Its reservation mode is
        // Dock-only.
        assert!(
            !issues
                .iter()
                .any(|value| value["path"] == "defaults.bar.reserved"),
            "{issues:?}"
        );
        assert!(issues.iter().any(|value| {
            value["path"] == "defaults.bar.reserves_space" && value["code"] == "not_applicable"
        }));
        // A Dock takes the four edges, a Status bar only the top and the bottom.
        for path in ["defaults.dock.edge", "defaults.bar.edge"] {
            assert!(
                issues
                    .iter()
                    .any(|value| value["path"] == path && value["code"] == "enum"),
                "{path}: {issues:?}"
            );
        }
        assert!(issues.iter().any(|value| {
            value["path"] == "defaults.dock.thickness" && value["code"] == "range"
        }));
        assert!(issues.iter().any(|value| {
            value["path"] == "defaults.bar.preview" && value["code"] == "legacy_scope"
        }));
        assert!(issues.iter().any(|value| {
            value["path"] == "defaults.dock.windows" && value["code"] == "legacy_scope"
        }));
        assert!(issues.iter().any(|value| {
            value["path"] == "defaults.dock.group_pinned" && value["code"] == "legacy_scope"
        }));
        assert!(issues.iter().any(|value| {
            value["path"] == "defaults.dock.auto_hide_wake" && value["code"] == "range"
        }));
    }

    /// What Settings offers must be what the core accepts: every `bar.defaults.*` / `dock.defaults.*`
    /// parameter of the registry, written at its product default under its `key`, raises no issue
    /// at `defaults.<type>.<key>`. A param added to the registry for a type whose validation still
    /// refuses it fails here (`defaults.bar.reserved`, offered but refused).
    #[test]
    fn every_type_default_the_registry_offers_validates() {
        let path = temp_path("validation-offered-defaults");
        let state = SettingsState::new_at(path, config::Config::default()).unwrap();
        let mut checked = 0;
        for kind in ["bar", "dock"] {
            let prefix = format!("{kind}.defaults.");
            let mut table = serde_json::Map::new();
            for param in loof_registry::Registry
                .params()
                .iter()
                .filter(|param| param.id.starts_with(&prefix))
            {
                let key = param.key.expect("a config parameter has a key");
                let value = match param.kind {
                    loof_registry::Kind::Bool => json!(param.default == "true"),
                    loof_registry::Kind::Number | loof_registry::Kind::Integer => {
                        json!(param.default.parse::<f64>().unwrap())
                    }
                    _ => json!(param.default),
                };
                let value = match (param.kind, value.as_f64()) {
                    (loof_registry::Kind::Integer, Some(number)) => json!(number as u64),
                    _ => value,
                };
                table.insert(key.to_owned(), value);
                checked += 1;
            }
            let mut draft = serde_json::to_value(config::Config::default()).unwrap();
            draft["defaults"] = json!({ kind: table });
            let result = state
                .handle_command(
                    loof_ipc::settings::method::VALIDATE,
                    &json!({ "config": draft }),
                )
                .unwrap();
            let refused: Vec<_> = result["issues"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|issue| {
                    issue["path"]
                        .as_str()
                        .is_some_and(|path| path.starts_with(&format!("defaults.{kind}.")))
                })
                .collect();
            assert!(
                refused.is_empty(),
                "the registry offers {kind} defaults the core refuses: {refused:?}"
            );
        }
        assert!(checked >= 8, "the registry lost its type defaults");
    }

    #[test]
    fn validation_covers_module_default_catalog_options_and_types() {
        let path = temp_path("validation-module-defaults");
        let state = SettingsState::new_at(path, config::Config::default()).unwrap();
        let mut draft = serde_json::to_value(config::Config::default()).unwrap();
        draft["defaults"] = json!({
            "modules": {
                "system_menu": {
                    "mode": "panel",
                    "design": 42,
                    "typo": true,
                    "labels": { "unknown": "Never exposed" },
                    "descriptions": { "restart": "x".repeat(241) }
                },
                "systray": { "pinned": ["sharex"] },
                "unknown_module": { "mode": "menu" }
            }
        });
        draft["surface"][0]["start"] = json!([{
            "type": "system_menu",
            "design": "power",
            "descriptions": {
                "restart": 42,
                "unknown": "Never exposed"
            }
        }]);
        let result = state
            .handle_command(
                loof_ipc::settings::method::VALIDATE,
                &json!({ "config": draft }),
            )
            .unwrap();
        assert_eq!(result["valid"], false);
        let issues = result["issues"].as_array().unwrap();
        // The options that left the registry are read and do nothing: their values are never
        // checked.
        assert!(
            !issues.iter().any(|value| {
                value["path"].as_str().is_some_and(|path| {
                    ["design", "labels", "descriptions"]
                        .iter()
                        .any(|key| path.contains(&format!(".{key}")))
                })
            }),
            "{issues:?}"
        );
        assert!(issues.iter().any(|value| {
            value["path"] == "defaults.modules.system_menu.typo"
                && value["code"] == "unknown_option"
        }));
        assert!(issues.iter().any(|value| {
            value["path"] == "defaults.modules.unknown_module" && value["code"] == "unknown_module"
        }));
        assert!(issues.iter().any(|value| {
            value["path"] == "defaults.modules.systray.pinned" && value["code"] == "unknown_option"
        }));
        assert!(
            !issues
                .iter()
                .any(|value| { value["path"] == "defaults.modules.system_menu.mode" })
        );
    }

    /// The start of Settings moves the artwork of the buttons to the layer of their instance,
    /// and the labels and descriptions stay in the file, ignored.
    #[test]
    fn the_start_moves_the_artwork_of_a_button_to_a_layer_of_its_instance() {
        let path = temp_path("start-moves-design");
        let root = path.parent().unwrap();
        let _ = std::fs::remove_dir_all(root);
        std::fs::create_dir_all(root).unwrap();
        let mut cfg: config::Config = toml::from_str(
            r#"
            version = 12
            [[surface]]
            type = "bar"
            name = "top"
            start = [{ type = "system_menu", design = "gloof_windows", popup_surface = "overlay", labels = { lock = "Seal" } }]
            "#,
        )
        .unwrap();
        config::write_atomic(&path, &config::serialize_document(&cfg).unwrap()).unwrap();
        cfg.canonicalize_surface_names();
        let state = SettingsState::new_at(path.clone(), cfg).unwrap();

        let written = std::fs::read_to_string(&path).unwrap();
        assert!(!written.contains("design"), "{written}");
        assert!(written.contains("Seal"), "the overrides stay: {written}");
        let ToUi::SettingsSnapshot {
            config, appearance, ..
        } = state.snapshot().unwrap()
        else {
            panic!("expected Settings snapshot")
        };
        assert!(config["surface"][0]["start"][0].get("design").is_none());
        assert_eq!(appearance["instance_problems"], json!([]));
        let library = ThemeLibrary::open_or_seed(root.join("themes"), BTreeMap::new()).unwrap();
        let (id, _) = library
            .layer_targets()
            .iter()
            .find(|(_, targets)| targets.as_slice() == ["top"])
            .unwrap_or_else(|| panic!("a layer that targets the instance: {appearance}"));
        assert_eq!(
            library.profile(id).unwrap().values["modules.system-menu.icon"],
            "gloof:windows-colored"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn settings_saves_hiding_the_open_indicator_for_the_focused_application() {
        let path = temp_path("save-hide-open-indicator-when-focused");
        let root = path.parent().unwrap();
        let _ = std::fs::remove_dir_all(root);
        let initial = config::Config::default();
        config::write_atomic(&path, &config::serialize_document(&initial).unwrap()).unwrap();
        let state = SettingsState::new_at(path.clone(), initial).unwrap();
        let (revision, mut draft) = snapshot_parts(&state);
        draft["defaults"]["modules"]["applications"] = json!({
            "hide_open_indicator_when_focused": true
        });

        let saved = state
            .handle_command(
                loof_ipc::settings::method::SAVE,
                &json!({ "expected_revision": revision, "config": draft }),
            )
            .unwrap();
        assert_eq!(saved["status"], "saved", "{}", saved["issues"]);

        let written = std::fs::read_to_string(&path).unwrap();
        let disk: config::Config = toml::from_str(&written).unwrap();
        assert_eq!(
            disk.defaults.modules["applications"]["hide_open_indicator_when_focused"],
            json!(true)
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn settings_adopts_nested_system_menu_popup_and_saves_the_canonical_shape() {
        let path = temp_path("nested-system-menu-popup");
        let root = path.parent().unwrap();
        let _ = std::fs::remove_dir_all(root);
        let initial = config::Config::default();
        config::write_atomic(&path, &config::serialize_document(&initial).unwrap()).unwrap();
        let state = SettingsState::new_at(path.clone(), initial).unwrap();
        let (revision, mut draft) = snapshot_parts(&state);
        draft["surface"][0]["start"] = json!([{
            "type": "system_menu",
            "actions": ["lock", "restart"],
            "popup": { "mode": "panel", "placement": "auto" }
        }]);

        let saved = state
            .handle_command(
                loof_ipc::settings::method::SAVE,
                &json!({ "expected_revision": revision, "config": draft }),
            )
            .unwrap();
        assert_eq!(saved["status"], "saved", "{}", saved["issues"]);

        let written = std::fs::read_to_string(&path).unwrap();
        assert!(!written.contains(".popup]"), "{written}");
        let disk: config::Config = toml::from_str(&written).unwrap();
        let options = disk.surfaces[0].start[0].options().unwrap();
        assert_eq!(options["popup_surface"], json!("panel"));
        assert!(!options.contains_key("popup"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn validation_rejects_a_second_structural_applications_module() {
        let path = temp_path("duplicate-applications-module");
        let state = SettingsState::new_at(path, config::Config::default()).unwrap();
        let mut draft = serde_json::to_value(config::Config::default()).unwrap();
        draft["surface"][1]["end"] = json!(["applications"]);

        let result = state
            .handle_command(
                loof_ipc::settings::method::VALIDATE,
                &json!({ "config": draft }),
            )
            .unwrap();
        assert_eq!(result["valid"], false);
        assert!(result["issues"].as_array().unwrap().iter().any(|value| {
            value["path"] == "surface[1].center" && value["code"] == "duplicate_module"
        }));
    }

    #[test]
    fn validation_allows_repeated_bar_applications_and_rejects_dock_only_options() {
        let path = temp_path("bar-applications-options");
        let state = SettingsState::new_at(path, config::Config::default()).unwrap();
        let mut draft = serde_json::to_value(config::Config::default()).unwrap();
        draft["surface"][0]["start"] = json!([
            { "type": "applications", "windows": "this_monitor", "max_visible": 4 },
            { "type": "applications", "windows": "all", "group_pinned": "start" }
        ]);

        let result = state
            .handle_command(
                loof_ipc::settings::method::VALIDATE,
                &json!({ "config": draft }),
            )
            .unwrap();
        let issues = result["issues"].as_array().unwrap();
        assert!(
            !issues
                .iter()
                .any(|value| value["code"] == "duplicate_module")
        );
        assert!(issues.iter().any(|value| {
            value["path"] == "surface[0].start[1].group_pinned" && value["code"] == "not_applicable"
        }));
    }

    #[test]
    fn validation_accepts_systray_in_a_dock() {
        let path = temp_path("dock-systray");
        let state = SettingsState::new_at(path, config::Config::default()).unwrap();
        let mut draft = serde_json::to_value(config::Config::default()).unwrap();
        draft["surface"][1]["end"] = json!([{ "type": "systray", "collapsed": false }]);

        let result = state
            .handle_command(
                loof_ipc::settings::method::VALIDATE,
                &json!({ "config": draft }),
            )
            .unwrap();
        assert_eq!(result["valid"], true, "{}", result["issues"]);
    }

    #[test]
    fn validation_closes_active_window_singleton_and_control_vocabulary() {
        let path = temp_path("validation-active-window");
        let state = SettingsState::new_at(path, config::Config::default()).unwrap();
        let mut draft = serde_json::to_value(config::Config::default()).unwrap();
        draft["defaults"] = json!({
            "modules": {
                "active_window": {
                    "controls": ["minimize", "maximize", "maximize", "destroy"],
                    "ellipsis": "123456789"
                }
            }
        });
        draft["surface"][0]["start"] = json!(["active_window"]);
        draft["surface"][0]["end"] = json!(["active_window"]);

        let result = state
            .handle_command(
                loof_ipc::settings::method::VALIDATE,
                &json!({ "config": draft }),
            )
            .unwrap();
        assert_eq!(result["valid"], false);
        let issues = result["issues"].as_array().unwrap();
        assert!(issues.iter().any(|value| {
            value["path"] == "surface[0].center" && value["code"] == "duplicate_module"
        }));
        assert!(issues.iter().any(|value| {
            value["path"] == "defaults.modules.active_window.controls[2]"
                && value["code"] == "duplicate_control"
        }));
        assert!(issues.iter().any(|value| {
            value["path"] == "defaults.modules.active_window.controls[3]"
                && value["code"] == "unknown_control"
        }));
        assert!(issues.iter().any(|value| {
            value["path"] == "defaults.modules.active_window.ellipsis" && value["code"] == "length"
        }));
    }

    #[test]
    fn validation_closes_datetime_vocabulary_and_legacy_module_types() {
        let path = temp_path("validation-datetime");
        let state = SettingsState::new_at(path, config::Config::default()).unwrap();
        let mut draft = serde_json::to_value(config::Config::default()).unwrap();
        draft["defaults"] = json!({
            "modules": {
                "datetime": {
                    "blocks": ["hour_24", "strftime:%H", "literal:", "literal:\n"]
                }
            }
        });
        draft["surface"][0]["start"] = json!([
            "clock",
            { "type": "datetime", "blocks": [] }
        ]);
        let result = state
            .handle_command(
                loof_ipc::settings::method::VALIDATE,
                &json!({ "config": draft }),
            )
            .unwrap();
        assert_eq!(result["valid"], false);
        let issues = result["issues"].as_array().unwrap();
        assert!(issues.iter().any(|value| {
            value["path"] == "defaults.modules.datetime.blocks[1]"
                && value["code"] == "unknown_block"
        }));
        assert!(issues.iter().any(|value| {
            value["path"] == "defaults.modules.datetime.blocks[2]" && value["code"] == "literal"
        }));
        assert!(issues.iter().any(|value| {
            value["path"] == "defaults.modules.datetime.blocks[3]" && value["code"] == "literal"
        }));
        assert!(issues.iter().any(|value| {
            value["path"] == "surface[0].start[0].type" && value["code"] == "legacy_module"
        }));
        assert!(issues.iter().any(|value| {
            value["path"] == "surface[0].start[1].blocks" && value["code"] == "length"
        }));
    }

    /// The timer options of the Date & time Module are options of its own, so a file that
    /// sets them is valid and one that sets them out of their bounds or vocabulary is not.
    #[test]
    fn validation_knows_the_timer_options_of_the_date_and_time_module() {
        let path = temp_path("validation-datetime-timer");
        let state = SettingsState::new_at(path, config::Config::default()).unwrap();
        let validate = |options: serde_json::Value| {
            let mut draft = serde_json::to_value(config::Config::default()).unwrap();
            draft["defaults"] = json!({ "modules": { "datetime": options } });
            let result = state
                .handle_command(
                    loof_ipc::settings::method::VALIDATE,
                    &json!({ "config": draft }),
                )
                .unwrap();
            let issues = result["issues"].as_array().cloned().unwrap_or_default();
            (result["valid"] == true, issues)
        };
        let (valid, issues) = validate(json!({
            "timer_chip": "ring",
            "timer_presets": ["5", "25", "90"],
            "pomodoro_focus": 50,
            "pomodoro_break": 10,
            "pomodoro_rounds": 3,
            "timer_sound": false
        }));
        assert!(valid, "{issues:?}");
        let (valid, issues) = validate(json!({
            "timer_chip": "huge",
            "pomodoro_focus": 4,
            "pomodoro_rounds": 13
        }));
        assert!(!valid);
        for key in ["timer_chip", "pomodoro_focus", "pomodoro_rounds"] {
            assert!(
                issues.iter().any(|issue| issue["path"]
                    .as_str()
                    .is_some_and(|path| path.ends_with(key))),
                "{key}: {issues:?}"
            );
        }
    }

    /// The core ran on its safe fallback for a file it could not load, and a Settings
    /// save replaced that file with defaults (the revision hashes the file, so no conflict fired).
    #[test]
    fn a_fallback_configuration_is_never_saved_over_the_file() {
        let path = temp_path("save-fallback");
        let root = path.parent().unwrap();
        let _ = std::fs::remove_dir_all(root);
        std::fs::create_dir_all(root).unwrap();
        let on_disk = "version = 999\n# the user's configuration, from a newer core\n";
        std::fs::write(&path, on_disk).unwrap();
        let state = SettingsState::new_at_with_effects(
            path.clone(),
            config::Config::default(),
            ConfigReading {
                fallback: Some("configuration version 999 is newer than supported".to_owned()),
                ..ConfigReading::default()
            },
            None,
            None,
        )
        .unwrap();
        let (revision, mut draft) = snapshot_parts(&state);
        draft["hide_taskbar"] = json!(false);

        let refused = state
            .handle_command(
                loof_ipc::settings::method::SAVE,
                &json!({ "expected_revision": revision, "config": draft }),
            )
            .unwrap();
        assert_eq!(refused["status"], "invalid");
        assert_eq!(refused["saved"], false);
        assert_eq!(refused["issues"][0]["code"], "preserved");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), on_disk);
        let _ = std::fs::remove_dir_all(root);
    }

    /// A development build on the default profile never saves the installed release's
    /// configuration.
    #[test]
    fn a_read_only_configuration_is_never_saved() {
        let path = temp_path("save-read-only");
        let root = path.parent().unwrap();
        let _ = std::fs::remove_dir_all(root);
        std::fs::create_dir_all(root).unwrap();
        let on_disk = "version = 11\n";
        std::fs::write(&path, on_disk).unwrap();
        let state = SettingsState::new_at_with_effects(
            path.clone(),
            config::Config::default(),
            ConfigReading {
                read_only: Some("gloof.toml is at schema v11".to_owned()),
                ..ConfigReading::default()
            },
            None,
            None,
        )
        .unwrap();
        let ToUi::SettingsSnapshot { config_load, .. } = state.snapshot().unwrap() else {
            panic!("a Settings snapshot");
        };
        assert_eq!(
            config_load.read_only.as_deref(),
            Some("gloof.toml is at schema v11")
        );
        let (revision, mut draft) = snapshot_parts(&state);
        draft["hide_taskbar"] = json!(true);

        let refused = state
            .handle_command(
                loof_ipc::settings::method::SAVE,
                &json!({ "expected_revision": revision, "config": draft }),
            )
            .unwrap();
        assert_eq!(refused["saved"], false);
        assert_eq!(refused["issues"][0]["code"], "read_only");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), on_disk);
        let _ = std::fs::remove_dir_all(root);
    }

    /// Settings learns from the snapshot how the core read `gloof.toml`.
    #[test]
    fn the_snapshot_tells_how_the_configuration_was_read() {
        let path = temp_path("snapshot-config-load");
        let root = path.parent().unwrap();
        let _ = std::fs::remove_dir_all(root);
        std::fs::create_dir_all(root).unwrap();
        let set_aside = vec!["fullscreen_saving: invalid type".to_owned()];
        let state = SettingsState::new_at_with_effects(
            path.clone(),
            config::Config::default(),
            ConfigReading {
                set_aside: set_aside.clone(),
                ..ConfigReading::default()
            },
            None,
            None,
        )
        .unwrap();
        let ToUi::SettingsSnapshot { config_load, .. } = state.snapshot().unwrap() else {
            panic!("a Settings snapshot");
        };
        assert_eq!(config_load.fallback, None);
        assert_eq!(config_load.set_aside, set_aside);
        let _ = std::fs::remove_dir_all(root);
    }

    /// The core set a value of the file aside. A Settings save may replace the file,
    /// but only after keeping a copy that still holds that value.
    #[test]
    fn a_save_over_values_set_aside_backs_the_file_up_first() {
        let path = temp_path("save-set-aside");
        let root = path.parent().unwrap();
        let _ = std::fs::remove_dir_all(root);
        std::fs::create_dir_all(root).unwrap();
        let on_disk = "version = 12\nhide_taskbar = \"yes\"\n";
        std::fs::write(&path, on_disk).unwrap();
        let state = SettingsState::new_at_with_effects(
            path.clone(),
            config::Config::default(),
            ConfigReading {
                set_aside: vec!["hide_taskbar: invalid type".to_owned()],
                ..ConfigReading::default()
            },
            None,
            None,
        )
        .unwrap();
        let (revision, mut draft) = snapshot_parts(&state);
        draft["hide_taskbar"] = json!(true);

        let saved = state
            .handle_command(
                loof_ipc::settings::method::SAVE,
                &json!({ "expected_revision": revision, "config": draft }),
            )
            .unwrap();
        assert_eq!(saved["status"], "saved", "{saved}");
        let backup = path.with_extension("toml.set-aside.bak");
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), on_disk);
        let disk: config::Config =
            toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(disk.hide_taskbar);

        // The file now matches the configuration in memory: the next save keeps no new copy.
        let (revision, mut draft) = snapshot_parts(&state);
        draft["hide_taskbar"] = json!(false);
        let saved = state
            .handle_command(
                loof_ipc::settings::method::SAVE,
                &json!({ "expected_revision": revision, "config": draft }),
            )
            .unwrap();
        assert_eq!(saved["status"], "saved", "{saved}");
        let backups = std::fs::read_dir(root)
            .unwrap()
            .filter(|entry| {
                entry
                    .as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .contains("set-aside")
            })
            .count();
        assert_eq!(backups, 1);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn save_is_atomic_and_an_external_edit_becomes_a_conflict() {
        let path = temp_path("save-conflict");
        let root = path.parent().unwrap();
        let _ = std::fs::remove_dir_all(root);
        let initial = config::Config::default();
        config::write_atomic(&path, &config::serialize_document(&initial).unwrap()).unwrap();
        let state = SettingsState::new_at(path.clone(), initial).unwrap();
        let (revision, mut draft) = snapshot_parts(&state);
        draft["hide_taskbar"] = json!(false);

        let saved = state
            .handle_command(
                loof_ipc::settings::method::SAVE,
                &json!({ "expected_revision": revision, "config": draft }),
            )
            .unwrap();
        assert_eq!(saved["status"], "saved");
        // `hide_taskbar` applies at Save, and no setting needs a restart any more.
        assert_eq!(saved["restart_required"], false);
        let disk: config::Config =
            toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(!disk.hide_taskbar);
        assert!(
            !std::fs::read_dir(root)
                .unwrap()
                .flatten()
                .any(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
        );

        let external = "# manual edit\nversion = 2\nhide_taskbar = false\n";
        config::write_atomic(&path, external).unwrap();
        let (_, mut stale_draft) = snapshot_parts(&state);
        stale_draft["hide_taskbar"] = json!(true);
        let conflict = state
            .handle_command(
                loof_ipc::settings::method::SAVE,
                &json!({
                    "expected_revision": saved["revision"],
                    "config": stale_draft
                }),
            )
            .unwrap();
        assert_eq!(conflict["status"], "conflict");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), external);
        let _ = std::fs::remove_dir_all(root);
    }

    /// The owner's report of November 3: a Status bar and a Dock that mix short and detailed
    /// declarations. A Module in standby and another removed go out without a restart, are written
    /// with every surface, and read back the same.
    #[test]
    fn standby_and_a_removed_module_keep_every_surface_without_a_restart() {
        let path = temp_path("save-standby-surfaces");
        let root = path.parent().unwrap();
        let _ = std::fs::remove_dir_all(root);
        std::fs::create_dir_all(root).unwrap();
        let text = r#"
            version = 12
            [[surface]]
            type = "bar"
            name = "main"
            thickness = 38.0
            center = [{ type = "brand", expressions = ["wink"] }, "cpu"]
            end = ["disk", { type = "notifications", gap = 24 }]
            [[surface.start]]
            type = "weather"
            location_name = "Home"
            [[surface]]
            type = "dock"
            name = "dock-main"
            center = [{ type = "applications", separator = true }, "separator"]
            [[surface.start]]
            type = "start"
            click = "launcher"
            [[surface]]
            type = "dock"
            name = "dock"
            edge = "left"
            monitor = "primary"
        "#;
        std::fs::write(&path, text).unwrap();
        let initial: config::Config = toml::from_str(text).unwrap();
        let state = SettingsState::new_at(path.clone(), initial).unwrap();
        let (revision, mut draft) = snapshot_parts(&state);
        draft["surface"][0]["center"][1] = json!({ "type": "cpu", "enabled": false });
        draft["surface"][0]["end"] = json!(["disk"]);
        draft["surface"][1]["start"] = json!([]);

        let previewed = state
            .preview_config_command(1, &json!({ "config": draft }))
            .unwrap();
        assert_eq!(previewed["status"], "previewing", "{previewed}");
        let saved = state
            .handle_command(
                loof_ipc::settings::method::SAVE,
                &json!({ "expected_revision": revision, "config": draft }),
            )
            .unwrap();
        assert_eq!(saved["status"], "saved", "{saved}");
        assert_eq!(saved["restart_required"], false);

        let disk: config::Config =
            toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let names: Vec<&str> = disk.surfaces.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["main", "dock-main", "dock"]);
        let written = serde_json::to_value(&disk).unwrap();
        assert_eq!(
            written["surface"][0]["center"][1],
            json!({ "type": "cpu", "enabled": false })
        );
        let _ = std::fs::remove_dir_all(root);
    }

    /// `enabled` is an option of every Module, and a boolean: in a declaration and in the defaults.
    #[test]
    fn the_standby_option_is_valid_on_any_module_and_only_as_a_boolean() {
        let registry = loof_registry::Registry.to_json();
        let with = |enabled: Value| {
            let mut config = serde_json::to_value(config::Config::default()).unwrap();
            config["surface"][0]["start"] = json!([{ "type": "cpu", "enabled": enabled }]);
            config["defaults"]["modules"]["disk"] = json!({ "enabled": enabled });
            config
        };
        let (_, issues) = parse_and_validate(Some(with(json!(false))), Some(&registry));
        assert!(issues.is_empty(), "{issues:?}");
        let (_, issues) = parse_and_validate(Some(with(json!("no"))), Some(&registry));
        let paths: Vec<&str> = issues.iter().map(|issue| issue.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "defaults.modules.disk.enabled",
                "surface[0].start[0].enabled"
            ]
        );
        assert!(issues.iter().all(|issue| issue.code == "type"));
    }

    /// `enabled` of a surface is a boolean, and one surface at least stays on the desktop.
    #[test]
    fn a_surface_in_standby_is_a_boolean_and_one_stays_on_the_desktop() {
        let registry = loof_registry::Registry.to_json();
        let with = |first: Value, second: Value| {
            let mut config = serde_json::to_value(config::Config::default()).unwrap();
            assert_eq!(config["surface"].as_array().unwrap().len(), 2);
            config["surface"][0]["enabled"] = first;
            config["surface"][1]["enabled"] = second;
            config
        };
        let (_, issues) =
            parse_and_validate(Some(with(json!(true), json!(false))), Some(&registry));
        assert!(issues.is_empty(), "{issues:?}");

        let (_, issues) = parse_and_validate(Some(with(json!(true), json!("no"))), Some(&registry));
        assert_eq!(issues.len(), 1, "{issues:?}");
        assert_eq!(issues[0].path, "surface[1].enabled");
        assert_eq!(issues[0].code, "type");

        let (_, issues) =
            parse_and_validate(Some(with(json!(false), json!(false))), Some(&registry));
        assert_eq!(issues.len(), 1, "{issues:?}");
        assert_eq!(issues[0].path, "surface");
        assert_eq!(issues[0].code, "none_on_desktop");

        // No surface at all keeps the behaviour it had: the standby rule says nothing of it.
        let mut empty = serde_json::to_value(config::Config::default()).unwrap();
        empty["surface"] = json!([]);
        let (_, issues) = parse_and_validate(Some(empty), Some(&registry));
        assert!(
            issues.iter().all(|issue| issue.code != "none_on_desktop"),
            "{issues:?}"
        );
    }

    /// Putting an object in standby is a change of the surfaces the host is given, saved
    /// like adding or removing one: written to the file, and applied by relaunching the host alone,
    /// never the core.
    #[test]
    fn a_surface_put_in_standby_relaunches_the_host_alone() {
        let path = temp_path("save-surface-standby");
        let root = path.parent().unwrap();
        let _ = std::fs::remove_dir_all(root);
        let initial = config::Config::default();
        config::write_atomic(&path, &config::serialize_document(&initial).unwrap()).unwrap();
        let state = SettingsState::new_at(path.clone(), initial).unwrap();
        let (revision, mut draft) = snapshot_parts(&state);
        draft["surface"][1]["enabled"] = json!(false);
        let relaunches = crate::surface_set::relaunch_requests();

        let saved = state
            .handle_command(
                loof_ipc::settings::method::SAVE,
                &json!({ "expected_revision": revision, "config": draft }),
            )
            .unwrap();
        assert_eq!(saved["status"], "saved", "{saved}");
        assert_eq!(saved["restart_required"], false);
        assert_eq!(crate::surface_set::relaunch_requests(), relaunches + 1);
        let disk: config::Config =
            toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(disk.surfaces.len(), 2, "the surface stays declared");
        assert!(disk.surfaces[0].is_enabled());
        assert!(!disk.surfaces[1].is_enabled());
        let _ = std::fs::remove_dir_all(root);
    }

    /// A Module default saved by the first Save of a fresh profile and removed by the
    /// second brings the persisted document back to the initial one. The core stores what it is
    /// given (a Module default table is an ordinary map, not normalized away), so the draft must
    /// not carry the emptied `[defaults.modules.system_menu]` table either: this test pins the
    /// core half of the round trip, `loof-settings-model` (`set_module_default`) owns the other.
    #[test]
    fn a_saved_module_default_removed_by_the_next_save_restores_the_initial_document() {
        let path = temp_path("save-module-default-round-trip");
        let root = path.parent().unwrap();
        let _ = std::fs::remove_dir_all(root);
        let initial = config::Config::default();
        config::write_atomic(&path, &config::serialize_document(&initial).unwrap()).unwrap();
        let state = SettingsState::new_at(path.clone(), initial).unwrap();
        let (revision, initial_config) = snapshot_parts(&state);
        assert!(
            initial_config.get("defaults").is_none(),
            "a fresh profile carries no defaults: {initial_config}"
        );

        let mut first = initial_config.clone();
        first["defaults"] = json!({ "modules": { "system_menu": { "icons": false } } });
        let saved = state
            .handle_command(
                loof_ipc::settings::method::SAVE,
                &json!({ "expected_revision": revision, "config": first }),
            )
            .unwrap();
        assert_eq!(saved["status"], "saved", "{saved}");
        let (revision, after_first) = snapshot_parts(&state);
        assert_eq!(
            after_first["defaults"]["modules"]["system_menu"]["icons"],
            false
        );

        // The second Save removes the option and, with it, the table: the file is the initial one.
        let second = initial_config.clone();
        let saved = state
            .handle_command(
                loof_ipc::settings::method::SAVE,
                &json!({ "expected_revision": revision, "config": second }),
            )
            .unwrap();
        assert_eq!(saved["status"], "saved", "{saved}");
        let (revision, after_second) = snapshot_parts(&state);
        assert_eq!(after_second, initial_config);
        let disk: config::Config =
            toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(serde_json::to_value(disk).unwrap(), initial_config);

        // An emptied table, on the other hand, is stored as given: it is not the core's job to
        // drop it, and it would make the persisted document differ from the initial one.
        let mut third = initial_config.clone();
        third["defaults"] = json!({ "modules": { "system_menu": {} } });
        let saved = state
            .handle_command(
                loof_ipc::settings::method::SAVE,
                &json!({ "expected_revision": revision, "config": third }),
            )
            .unwrap();
        assert_eq!(saved["status"], "saved", "{saved}");
        let (_, after_third) = snapshot_parts(&state);
        assert_ne!(after_third, initial_config);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn appearance_save_persists_the_theme_profile_and_guards_its_revision() {
        // `SAVE` no longer rewrites any CSS file — it persists the Theme document
        // (id-keyed) directly, and a conflict is detected from that document's own revision, not
        // from a CSS file someone else edited meanwhile (there is no such file to diverge).
        let path = temp_path("appearance-save");
        let root = path.parent().unwrap();
        let _ = std::fs::remove_dir_all(root);
        let initial = config::Config::default();
        let config_body = config::serialize_document(&initial).unwrap();
        config::write_atomic(&path, &config_body).unwrap();
        let state = SettingsState::new_at(path.clone(), initial).unwrap();
        // A fresh library activates the factory Theme, which is protected: customising means
        // duplicating it first, explicitly. Editing appearance is therefore a two-step flow.
        let duplicated = state
            .handle_command(
                loof_ipc::settings::method::THEME_DUPLICATE,
                &json!({ "theme_id": "gloof", "name": "Editable" }),
            )
            .unwrap();
        assert_eq!(duplicated["status"], "duplicated");
        state
            .handle_command(
                loof_ipc::settings::method::THEME_ACTIVATE,
                &json!({ "theme_id": duplicated["theme_id"] }),
            )
            .unwrap();
        let ToUi::SettingsSnapshot { appearance, .. } = state.snapshot().unwrap() else {
            panic!("expected Settings snapshot")
        };
        // `expected_revision` guards against the *Theme document's own* revision (its stored
        // profile hash, `themes[].revision` in the snapshot) — not a CSS-content hash, gone with
        // the surgical rewrite.
        let active_revision = |appearance: &Value, theme_id: &str| {
            appearance["library"]["themes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|theme| theme["id"] == theme_id)
                .unwrap()["revision"]
                .clone()
        };
        let theme_id = duplicated["theme_id"].as_str().unwrap();

        // The protocol is id-keyed and values pass through as
        // submitted, unformatted — `theme-engine.js`'s own `setValue` is what produces a
        // well-formed value client-side now, not a server-side `normalize_theme_*` pass.
        let saved = state
            .handle_command(
                loof_ipc::settings::method::SAVE,
                &json!({
                    "config_changed": false,
                    "appearance": {
                        "expected_revision": active_revision(&appearance, theme_id),
                        "values": {
                            "palette.primary.400": "rgba(17, 34, 51, .5)",
                            "palette.primary.500": "oklch(62% 0.2 310 / .75)",
                            "shape.radius": "13px",
                            "bar.layout.gap": "18px",
                            "dock.items.icon-size": "48px"
                        }
                    }
                }),
            )
            .unwrap();
        assert_eq!(saved["status"], "saved");
        assert_eq!(saved["restart_required"], false);
        assert_eq!(
            saved["appearance_values"]["palette.primary.400"],
            "rgba(17, 34, 51, .5)"
        );
        assert_eq!(
            saved["appearance_values"]["palette.primary.500"],
            "oklch(62% 0.2 310 / .75)"
        );
        assert_eq!(saved["appearance_values"]["bar.layout.gap"], "18px");
        assert_eq!(saved["appearance_values"]["dock.items.icon-size"], "48px");
        // The composed style every real surface would now receive already reflects the save —
        // no file round-trip.
        let composed = state.style_theme_values().unwrap();
        assert_eq!(composed["dock.items.icon-size"], "48px");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), config_body);

        // A second save against the now-stale `expected_revision` conflicts on the Theme's own
        // revision — no external CSS edit needed to provoke it.
        let conflict = state
            .handle_command(
                loof_ipc::settings::method::SAVE,
                &json!({
                    "config_changed": false,
                    "appearance": {
                        "expected_revision": active_revision(&appearance, theme_id),
                        "values": { "dock.items.icon-size": "56px" }
                    }
                }),
            )
            .unwrap();
        assert_eq!(conflict["status"], "conflict");
        assert_eq!(conflict["conflict_target"], "theme");
        assert_eq!(
            state.style_theme_values().unwrap()["dock.items.icon-size"],
            "48px",
            "a rejected save must not change the composed style"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    // A base Theme's SAVE used to merge the submitted
    // draft onto `resolved_profile_values(theme_id)` — the Theme's own last-saved sparse
    // document, read straight off disk — so any id the draft genuinely dropped (the Simple
    // editor's ↺, which removes exactly one key from the client's own sparse
    // `appearanceDraft`) came right back from that stale baseline on the very next save. This
    // reproduces it across three differently-shaped params — a literal foundation default
    // (`shape.radius`), a param that structurally inherits through a pure alias
    // (`dock.items.radius`, `default = "{shape.radius}"`), and an ordinary Bar param
    // (`bar.layout.gap`) — to pin down that the defect was general (any base-Theme save), not
    // particular to one param's own nature or to a specific active layer.
    #[test]
    fn resetting_a_base_theme_param_and_saving_again_actually_drops_it() {
        let path = temp_path("appearance-reset-then-save");
        let root = path.parent().unwrap();
        let _ = std::fs::remove_dir_all(root);
        let initial = config::Config::default();
        let config_body = config::serialize_document(&initial).unwrap();
        config::write_atomic(&path, &config_body).unwrap();
        let state = SettingsState::new_at(path.clone(), initial).unwrap();
        let duplicated = state
            .handle_command(
                loof_ipc::settings::method::THEME_DUPLICATE,
                &json!({ "theme_id": "gloof", "name": "Editable" }),
            )
            .unwrap();
        state
            .handle_command(
                loof_ipc::settings::method::THEME_ACTIVATE,
                &json!({ "theme_id": duplicated["theme_id"] }),
            )
            .unwrap();
        let theme_id = duplicated["theme_id"].as_str().unwrap();
        let ToUi::SettingsSnapshot { appearance, .. } = state.snapshot().unwrap() else {
            panic!("expected Settings snapshot")
        };
        let active_revision = |appearance: &Value| {
            appearance["library"]["themes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|theme| theme["id"] == theme_id)
                .unwrap()["revision"]
                .clone()
        };

        // First save: override all three, of genuinely different natures.
        let saved = state
            .handle_command(
                loof_ipc::settings::method::SAVE,
                &json!({
                    "config_changed": false,
                    "appearance": {
                        "expected_revision": active_revision(&appearance),
                        "values": {
                            "shape.radius": "13px",
                            "dock.items.radius": "22px",
                            "bar.layout.gap": "18px"
                        }
                    }
                }),
            )
            .unwrap();
        assert_eq!(saved["status"], "saved");
        assert_eq!(saved["appearance_values"]["shape.radius"], "13px");
        assert_eq!(saved["appearance_values"]["dock.items.radius"], "22px");
        assert_eq!(saved["appearance_values"]["bar.layout.gap"], "18px");

        // Second save: the client's own draft (`appearanceDraft`) no longer carries any of the
        // three — exactly what settings.js's `loofThemeEngine.reset` produces for each of them.
        let reset_saved = state
            .handle_command(
                loof_ipc::settings::method::SAVE,
                &json!({
                    "config_changed": false,
                    "appearance": {
                        "expected_revision": saved["appearance_revision"],
                        "values": {}
                    }
                }),
            )
            .unwrap();
        assert_eq!(reset_saved["status"], "saved");
        for id in ["shape.radius", "dock.items.radius", "bar.layout.gap"] {
            assert_eq!(
                reset_saved["appearance_values"].get(id),
                None,
                "`{id}` must not be resurrected by the save that dropped it"
            );
        }
        // The persisted document itself, not just this call's own echo, must be sparse again —
        // read straight back off the freshly-saved profile.
        let ToUi::SettingsSnapshot {
            appearance: after, ..
        } = state.snapshot().unwrap()
        else {
            panic!("expected Settings snapshot")
        };
        let stored_theme = after["library"]["themes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|theme| theme["id"] == theme_id)
            .unwrap();
        for id in ["shape.radius", "dock.items.radius", "bar.layout.gap"] {
            assert_eq!(
                stored_theme["values"].get(id),
                None,
                "`{id}` must be gone from the persisted Theme document, not just this call's echo"
            );
        }
        let _ = std::fs::remove_dir_all(root);
    }

    // The preview of a base Theme took the draft as a patch over the saved document: an id the
    // draft dropped (a value set back to its registry default, which `setValue` normalizes away)
    // kept its saved value on every surface while Settings showed the default.
    #[test]
    fn a_base_theme_preview_drops_what_the_draft_dropped() {
        let path = temp_path("appearance-preview-dropped-id");
        let root = path.parent().unwrap().to_path_buf();
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let initial = config::Config::default();
        config::write_atomic(&path, &config::serialize_document(&initial).unwrap()).unwrap();
        let state = SettingsState::new_at(path, initial).unwrap();
        let duplicated = state
            .handle_command(
                loof_ipc::settings::method::THEME_DUPLICATE,
                &json!({ "theme_id": "gloof", "name": "Sparse preview" }),
            )
            .unwrap();
        let theme_id = duplicated["theme_id"].as_str().unwrap();
        state
            .handle_command(
                loof_ipc::settings::method::THEME_ACTIVATE,
                &json!({ "theme_id": theme_id }),
            )
            .unwrap();
        let ToUi::SettingsSnapshot { appearance, .. } = state.snapshot().unwrap() else {
            panic!("expected Settings snapshot")
        };
        let revision = appearance["library"]["themes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|theme| theme["id"] == theme_id)
            .unwrap()["revision"]
            .clone();
        let saved = state
            .handle_command(
                loof_ipc::settings::method::SAVE,
                &json!({
                    "config_changed": false,
                    "appearance": {
                        "expected_revision": revision,
                        "values": { "dock.items.icon-size": "40px", "dock.items.gap": "24px" }
                    }
                }),
            )
            .unwrap();
        assert_eq!(saved["status"], "saved");
        assert_eq!(
            state.style_theme_values().unwrap()["dock.items.icon-size"],
            "40px"
        );

        state
            .preview_theme_command(
                44,
                &json!({ "theme_id": theme_id, "values": { "dock.items.gap": "24px" } }),
            )
            .unwrap();
        let previewed = state.style_theme_values().unwrap();
        assert_eq!(
            previewed.get("dock.items.icon-size"),
            None,
            "the dropped id follows the registry default, as Settings shows it"
        );
        assert_eq!(previewed["dock.items.gap"], "24px");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn theme_preview_is_ephemeral_and_owned_by_one_settings_connection() {
        let path = temp_path("appearance-preview");
        let root = path.parent().unwrap().to_path_buf();
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let initial = config::Config::default();
        config::write_atomic(&path, &config::serialize_document(&initial).unwrap()).unwrap();
        let state = SettingsState::new_at(path, initial).unwrap();
        let duplicated = state
            .handle_command(
                loof_ipc::settings::method::THEME_DUPLICATE,
                &json!({ "theme_id": "gloof", "name": "Previewable" }),
            )
            .unwrap();
        let theme_id = duplicated["theme_id"].as_str().unwrap();
        let saved_values = state.style_theme_values().unwrap();

        let result = state
            .preview_theme_command(
                41,
                &json!({
                    "theme_id": theme_id,
                    "values": { "palette.primary.500": "#123456" }
                }),
            )
            .unwrap();
        assert_eq!(result["status"], "previewing");
        // The preview is an in-memory value overlay (`style_theme_values`), applied
        // to every real surface — never a file rewrite. The saved profile stays untouched.
        let preview_values = state.style_theme_values().unwrap();
        assert_eq!(preview_values["palette.primary.500"], "#123456");
        assert_ne!(preview_values, saved_values);

        let conflict = state
            .preview_theme_command(
                42,
                &json!({ "theme_id": theme_id, "values": { "palette.primary.500": "#654321" } }),
            )
            .unwrap_err();
        assert_eq!(conflict.code, -32018);
        assert!(!state.end_theme_preview(42));
        assert!(state.end_theme_preview(41));
        assert_eq!(state.style_theme_values(), Some(saved_values));

        let _ = std::fs::remove_dir_all(&root);
    }

    /// A legacy CSS custom-property name sent where a canonical id is
    /// expected must be refused with a clear message, through the real `preview_theme_command`
    /// dispatch — not just the underlying `validate_theme_ids_against_registry` unit check.
    #[test]
    fn preview_theme_command_rejects_a_legacy_css_keyed_payload() {
        let path = temp_path("appearance-preview-css-key-rejected");
        let root = path.parent().unwrap().to_path_buf();
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let initial = config::Config::default();
        config::write_atomic(&path, &config::serialize_document(&initial).unwrap()).unwrap();
        let state = SettingsState::new_at(path, initial).unwrap();
        let duplicated = state
            .handle_command(
                loof_ipc::settings::method::THEME_DUPLICATE,
                &json!({ "theme_id": "gloof", "name": "Rejects legacy keys" }),
            )
            .unwrap();
        let theme_id = duplicated["theme_id"].as_str().unwrap();
        let saved_values = state.style_theme_values().unwrap();

        let error = state
            .preview_theme_command(
                43,
                &json!({
                    "theme_id": theme_id,
                    "values": { "--primary-500": "#123456" }
                }),
            )
            .unwrap_err();
        assert!(
            error.message.contains("--primary-500"),
            "the error must name the offending legacy key: {}",
            error.message
        );
        // The rejected preview must never have taken effect.
        assert_eq!(state.style_theme_values(), Some(saved_values));

        let _ = std::fs::remove_dir_all(&root);
    }

    /// One token the registry refuses no longer stops the preview. The rest of the draft is
    /// shown and the reply names what was set aside, so the caller can say it; the refused value
    /// itself is never shown.
    #[test]
    fn preview_theme_command_shows_the_rest_of_a_draft_and_names_the_discarded_tokens() {
        let path = temp_path("appearance-preview-discards-invalid-tokens");
        let root = path.parent().unwrap().to_path_buf();
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let initial = config::Config::default();
        config::write_atomic(&path, &config::serialize_document(&initial).unwrap()).unwrap();
        let state = SettingsState::new_at(path, initial).unwrap();
        let duplicated = state
            .handle_command(
                loof_ipc::settings::method::THEME_DUPLICATE,
                &json!({ "theme_id": "gloof", "name": "Discards invalid tokens" }),
            )
            .unwrap();
        let theme_id = duplicated["theme_id"].as_str().unwrap();
        let saved_values = state.style_theme_values().unwrap();

        let reply = state
            .preview_theme_command(
                44,
                &json!({
                    "theme_id": theme_id,
                    "values": {
                        "palette.primary.500": "#123456",
                        // Above its maximum, and under its minimum.
                        "material.shadow-opacity": "1.5",
                        "dock.items.icon-size": "-4px"
                    }
                }),
            )
            .expect("a refused token does not refuse the preview");
        assert_eq!(reply["status"], "previewing");
        let discarded: Vec<&str> = reply["discarded"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["id"].as_str().unwrap())
            .collect();
        assert_eq!(
            discarded,
            ["dock.items.icon-size", "material.shadow-opacity"]
        );
        for entry in reply["discarded"].as_array().unwrap() {
            assert!(
                entry["message"]
                    .as_str()
                    .unwrap()
                    .contains(entry["id"].as_str().unwrap()),
                "the reason names the token: {entry}"
            );
        }
        assert!(
            reply["discarded"][1]["message"]
                .as_str()
                .unwrap()
                .contains("must be at most 1"),
            "{reply}"
        );

        // The rest is on the surfaces; the refused values are not.
        let shown = state.style_theme_values().unwrap();
        assert_eq!(shown["palette.primary.500"], "#123456");
        assert_eq!(
            shown.get("material.shadow-opacity"),
            saved_values.get("material.shadow-opacity")
        );
        assert_eq!(
            shown.get("dock.items.icon-size"),
            saved_values.get("dock.items.icon-size")
        );

        // A clean draft discards nothing, and the same reply says so.
        let clean = state
            .preview_theme_command(
                44,
                &json!({
                    "theme_id": theme_id,
                    "values": { "material.shadow-opacity": "1" }
                }),
            )
            .unwrap();
        assert_eq!(clean["discarded"], json!([]));
        assert_eq!(
            state.style_theme_values().unwrap()["material.shadow-opacity"],
            "1"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    // ---- B5: composition in `settings.save`, Effects and composition previews ----

    fn composition_state(name: &str) -> (SettingsState, PathBuf) {
        let path = temp_path(name);
        let root = path.parent().unwrap().to_path_buf();
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let initial = config::Config::default();
        config::write_atomic(&path, &config::serialize_document(&initial).unwrap()).unwrap();
        (SettingsState::new_at(path, initial).unwrap(), root)
    }

    /// A "violet" base Theme (distinct `palette.primary.500`) and a "wide-frame" layer
    /// (`dock.frame.border.width.top = 7px`), installed by the import, both inactive.
    fn install_violet_base_and_wide_dock_layer(state: &SettingsState) {
        for content in [
            r##"format = 1
id = "violet"
name = "Violet"
version = "1.0.0"

[values]
"--primary-500" = "#ab00cd"
"##,
            r#"format = 1
id = "wide-frame"
name = "Wide Frame"
version = "1.0.0"
kind = "layer"

[values]
"--dock-frame-border-top-width" = "7px"
"#,
        ] {
            let imported = state
                .handle_command(
                    loof_ipc::settings::method::THEME_IMPORT,
                    &json!({ "content": content }),
                )
                .unwrap();
            assert_eq!(imported["status"], "imported");
        }
    }

    fn library_on_disk(root: &Path) -> (String, Vec<String>) {
        let library = ThemeLibrary::open_or_seed(root.join("themes"), BTreeMap::new()).unwrap();
        (
            library.active_id().to_owned(),
            library.active_layer_ids().to_vec(),
        )
    }

    fn dock_effect_css(state: &SettingsState) -> Option<String> {
        let runtime = state.effects.as_ref().unwrap();
        let dock = runtime
            .surface_ids()
            .into_iter()
            .find(|surface| runtime.slice(surface) == Some(crate::style::Slice::Dock))
            .expect("the default configuration has a Dock");
        runtime.effect_css(&dock, None)
    }

    fn effects_revision_and_assignments(state: &SettingsState) -> (Value, Value) {
        let ToUi::SettingsSnapshot { effects, .. } = state.snapshot().unwrap() else {
            panic!("expected Settings snapshot")
        };
        (effects["revision"].clone(), effects["assignments"].clone())
    }

    /// The bundled Effects as a library seeded them before the Theme carried them: a
    /// fresh profile no longer has them, so the tests of the Effects section of a save assign them
    /// explicitly, as a profile of that time still does.
    fn seeded_assignments() -> Value {
        let surfaces = crate::effects::configured_surfaces(
            &config::Config::default().effective_surfaces().unwrap(),
        );
        serde_json::to_value(crate::effects::legacy_seeded_assignments(&surfaces)).unwrap()
    }

    fn with_every_assignment_enabled(assignments: &Value, enabled: bool) -> Value {
        let mut assignments = assignments.clone();
        for assignment in assignments.as_array_mut().unwrap() {
            assignment["enabled"] = json!(enabled);
        }
        assignments
    }

    #[test]
    fn composition_save_applies_base_layers_effects_and_config_in_one_transaction() {
        let (state, root) = composition_state("composition-save");
        install_violet_base_and_wide_dock_layer(&state);
        assert_eq!(library_on_disk(&root), ("gloof".to_owned(), Vec::new()));
        let (effects_revision, assignments) = effects_revision_and_assignments(&state);
        assert!(
            dock_effect_css(&state).is_some(),
            "bundled Dock Effects are active by default"
        );
        let (revision, mut draft) = snapshot_parts(&state);
        draft["hide_taskbar"] = json!(false);

        let saved = state
            .handle_command(
                loof_ipc::settings::method::SAVE,
                &json!({
                    "expected_revision": revision,
                    "config": draft,
                    "composition": {
                        "base": "violet",
                        "layers": ["wide-frame"],
                        "effects": {
                            "expected_revision": effects_revision,
                            "assignments": with_every_assignment_enabled(&assignments, false)
                        }
                    }
                }),
            )
            .unwrap();
        assert_eq!(saved["status"], "saved", "{saved}");
        // No setting of the configuration needs a restart any more.
        assert_eq!(saved["restart_required"], false);
        assert_eq!(saved["composition"]["base"], "violet");
        assert_eq!(saved["composition"]["layers"], json!(["wide-frame"]));
        assert_eq!(saved["composition"]["changed"], true);
        assert_eq!(
            saved["composition"]["composed_values"]["palette.primary.500"],
            "#ab00cd"
        );
        assert_eq!(
            saved["composition"]["composed_values"]["dock.frame.border.width.top"],
            "7px"
        );
        assert_eq!(
            saved["composition"]["appearance"]["library"]["active_theme"],
            "violet"
        );
        assert!(
            saved["effects"]["assignments"]
                .as_array()
                .unwrap()
                .iter()
                .all(|a| a["enabled"] == false)
        );

        // Everything landed: in memory (what every surface now resolves) and on disk.
        let style = state.style_theme_values().unwrap();
        assert_eq!(style["palette.primary.500"], "#ab00cd");
        assert_eq!(style["dock.frame.border.width.top"], "7px");
        assert_eq!(
            library_on_disk(&root),
            ("violet".to_owned(), vec!["wide-frame".to_owned()])
        );
        assert!(
            dock_effect_css(&state).is_some(),
            "the Effects are the Theme's: the Effects section of the save leaves them"
        );
        let disk: config::Config =
            toml::from_str(&std::fs::read_to_string(&state.path).unwrap()).unwrap();
        assert!(!disk.hide_taskbar);

        // Saving the same composition again is a no-op for the library.
        let again = state
            .handle_command(
                loof_ipc::settings::method::SAVE,
                &json!({
                    "config_changed": false,
                    "composition": { "base": "violet", "layers": ["wide-frame"] }
                }),
            )
            .unwrap();
        assert_eq!(again["status"], "saved");
        assert_eq!(again["composition"]["changed"], false);
        let _ = std::fs::remove_dir_all(root);
    }

    /// Renames the Dock `from` to `to` in the configuration draft of a `settings.save`.
    fn rename_dock_in_draft(draft: &mut Value, from: &str, to: &str) {
        let dock = draft["surface"]
            .as_array_mut()
            .expect("the default configuration declares its surfaces")
            .iter_mut()
            .find(|surface| surface["name"] == from)
            .unwrap_or_else(|| panic!("no surface named `{from}`"));
        dock["name"] = json!(to);
    }

    /// An Effect references an instance that the same `settings.save` renames. The core
    /// must validate the Effects draft against the surfaces of the **candidate** configuration (the
    /// one it writes), not against the ones currently running: the save succeeds without a prior
    /// restart, and the running library resolves the new name once the host is relaunched with it,
    /// as a library opened at the next startup does.
    #[test]
    fn save_validates_effects_against_the_candidate_configuration_surfaces() {
        let (state, root) = composition_state("effects-candidate-surfaces");
        let (revision, mut draft) = snapshot_parts(&state);
        let (effects_revision, _) = effects_revision_and_assignments(&state);
        let mut assignments = seeded_assignments().as_array().unwrap().clone();
        let referencing = assignments
            .iter_mut()
            .find(|assignment| assignment["scope"]["kind"] == "all_docks")
            .expect("a bundled Effect is assigned to every Dock by default");
        let effect = referencing["effect"].clone();
        referencing["scope"] = json!({ "kind": "surfaces", "ids": ["dock-renamed"] });
        referencing["overrides"] = json!({ "dock-renamed": { "enabled": true } });
        rename_dock_in_draft(&mut draft, "dock", "dock-renamed");

        let saved = state
            .handle_command(
                loof_ipc::settings::method::SAVE,
                &json!({
                    "expected_revision": revision,
                    "config": draft,
                    "effects": {
                        "expected_revision": effects_revision,
                        "assignments": assignments
                    }
                }),
            )
            .unwrap();
        assert_eq!(saved["status"], "saved", "{saved}");
        assert_eq!(
            saved["restart_required"], false,
            "the host alone is relaunched"
        );
        let saved_assignment = saved["effects"]["assignments"]
            .as_array()
            .unwrap()
            .iter()
            .find(|assignment| assignment["effect"] == effect)
            .unwrap();
        assert_eq!(
            saved_assignment["scope"]["ids"],
            json!(["dock-renamed"]),
            "the reference was persisted under the new name"
        );
        let saved_surfaces = saved["effects"]["surfaces"].as_array().unwrap();
        assert!(
            saved_surfaces
                .iter()
                .any(|surface| surface["id"] == "dock-renamed")
                && !saved_surfaces.iter().any(|surface| surface["id"] == "dock"),
            "the saved snapshot lists the configured surfaces: {saved_surfaces:?}"
        );

        // The next start runs on the renamed Dock: the library opens and keeps the reference.
        let disk: config::Config =
            toml::from_str(&std::fs::read_to_string(&state.path).unwrap()).unwrap();
        let restarted = EffectRuntime::open_or_create(
            root.join("effects"),
            crate::effects::configured_surfaces(&disk.effective_surfaces().unwrap()),
        )
        .expect("the Effect library survives the rename");
        let dock = SurfaceId::new_public("dock-renamed").unwrap();
        assert!(
            restarted
                .effect_css(&dock, None)
                .is_some_and(|css| !css.is_empty()),
            "the referencing Effect applies to the renamed Dock"
        );
        // Without a restart: the relaunch gives the running library the new set of surfaces.
        let running = state.effects.as_ref().expect("the running Effect library");
        assert!(
            running.effect_css(&dock, None).is_none(),
            "not before the relaunch"
        );
        assert!(running.set_surfaces(crate::effects::configured_surfaces(
            &disk.effective_surfaces().unwrap()
        )));
        assert!(
            running
                .effect_css(&dock, None)
                .is_some_and(|css| !css.is_empty()),
            "the referencing Effect applies to the renamed Dock without a restart"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    /// The validation against the candidate configuration stays strict. An Effect that
    /// targets an instance absent from the saved configuration is refused, without writing
    /// anything.
    #[test]
    fn save_still_refuses_effects_that_target_a_surface_missing_from_the_candidate() {
        let (state, root) = composition_state("effects-candidate-missing");
        let (revision, mut draft) = snapshot_parts(&state);
        let (effects_revision, _) = effects_revision_and_assignments(&state);
        let mut assignments = seeded_assignments().as_array().unwrap().clone();
        let referencing = assignments
            .iter_mut()
            .find(|assignment| assignment["scope"]["kind"] == "all_docks")
            .unwrap();
        // The Effect still names `dock` while the configuration renames it away.
        referencing["scope"] = json!({ "kind": "surfaces", "ids": ["dock"] });
        rename_dock_in_draft(&mut draft, "dock", "dock-renamed");
        let config_before = std::fs::read_to_string(&state.path).unwrap();
        let (_, assignments_before) = effects_revision_and_assignments(&state);

        let refused = state
            .handle_command(
                loof_ipc::settings::method::SAVE,
                &json!({
                    "expected_revision": revision,
                    "config": draft,
                    "effects": {
                        "expected_revision": effects_revision,
                        "assignments": assignments
                    }
                }),
            )
            .unwrap();
        assert_eq!(refused["status"], "invalid", "{refused}");
        assert_eq!(refused["saved"], false);
        assert!(
            refused["issues"][0]["message"]
                .as_str()
                .unwrap()
                .contains("unknown surface `dock`"),
            "{refused}"
        );
        assert_eq!(
            std::fs::read_to_string(&state.path).unwrap(),
            config_before,
            "nothing was written"
        );
        assert_eq!(
            effects_revision_and_assignments(&state).1,
            assignments_before
        );
        let _ = std::fs::remove_dir_all(root);
    }

    /// An instance deleted by hand in `gloof.toml` leaves a stale reference behind. Since
    /// The restart moves it, with the other assignments, into the layers, where a target that
    /// names nothing stays inert; a new reference to an unknown surface is still refused.
    #[test]
    fn a_stale_reference_left_by_a_hand_edited_configuration_does_not_block_other_saves() {
        let (state, root) = composition_state("effects-stale-reference");
        // An "extra" instance exists and an Effect is assigned to it.
        let (revision, mut draft) = snapshot_parts(&state);
        draft["surface"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "type": "dock", "name": "extra" }));
        let (effects_revision, _) = effects_revision_and_assignments(&state);
        let mut assignments = seeded_assignments().as_array().unwrap().clone();
        let referencing = assignments
            .iter_mut()
            .find(|assignment| assignment["scope"]["kind"] == "all_docks")
            .unwrap();
        referencing["scope"] = json!({ "kind": "surfaces", "ids": ["dock", "extra"] });
        let saved = state
            .handle_command(
                loof_ipc::settings::method::SAVE,
                &json!({
                    "expected_revision": revision,
                    "config": draft,
                    "effects": { "expected_revision": effects_revision, "assignments": assignments }
                }),
            )
            .unwrap();
        assert_eq!(saved["status"], "saved", "{saved}");

        // The user deletes "extra" by hand in gloof.toml; the core restarts.
        let initial = config::Config::default();
        config::write_atomic(&state.path, &config::serialize_document(&initial).unwrap()).unwrap();
        let restarted = SettingsState::new_at(state.path.clone(), initial).unwrap();
        let ToUi::SettingsSnapshot { effects, .. } = restarted.snapshot().unwrap() else {
            panic!("expected Settings snapshot")
        };
        assert_eq!(effects["available"], true, "the library is still available");
        // The restart moved the assignments into the Theme and the layers: the stale
        // reference left with them, into a layer that targets nothing, and blocks nothing.
        assert_eq!(effects["assignments"], json!([]), "{effects}");
        assert!(
            effects["diagnostics"].as_array().is_none_or(Vec::is_empty),
            "{effects}"
        );

        // A new reference to an unknown surface is still refused, without writing anything.
        let mut with_new = seeded_assignments().as_array().unwrap().clone();
        let target = with_new.first_mut().unwrap();
        target["scope"] = json!({ "kind": "surfaces", "ids": ["ghost"] });
        let refused = restarted
            .handle_command(
                loof_ipc::settings::method::SAVE,
                &json!({
                    "config_changed": false,
                    "effects": {
                        "expected_revision": effects["revision"],
                        "assignments": with_new
                    }
                }),
            )
            .unwrap();
        assert_eq!(refused["status"], "invalid", "{refused}");
        assert!(
            refused["issues"][0]["message"]
                .as_str()
                .unwrap()
                .contains("unknown surface `ghost`"),
            "{refused}"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn composition_members_are_optional_and_a_layer_order_is_kept() {
        let (state, root) = composition_state("composition-partial");
        install_violet_base_and_wide_dock_layer(&state);
        let layer_only = state
            .handle_command(
                loof_ipc::settings::method::SAVE,
                &json!({ "config_changed": false, "composition": { "layers": ["wide-frame"] } }),
            )
            .unwrap();
        assert_eq!(layer_only["status"], "saved", "{layer_only}");
        assert_eq!(
            layer_only["composition"]["base"], "gloof",
            "an absent base stays the active one"
        );
        assert_eq!(
            library_on_disk(&root),
            ("gloof".to_owned(), vec!["wide-frame".to_owned()])
        );
        // An empty `layers` is a real value: it clears every layer.
        let cleared = state
            .handle_command(
                loof_ipc::settings::method::SAVE,
                &json!({ "config_changed": false, "composition": { "layers": [] } }),
            )
            .unwrap();
        assert_eq!(cleared["composition"]["changed"], true);
        assert_eq!(library_on_disk(&root), ("gloof".to_owned(), Vec::new()));
        // The appearance draft saved alongside targets the candidate base by default and is
        // reported as part of the active composition.
        let violet_revision = cleared["composition"]["appearance"]["library"]["themes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|theme| theme["id"] == "violet")
            .unwrap()["revision"]
            .clone();
        let with_draft = state
            .handle_command(
                loof_ipc::settings::method::SAVE,
                &json!({
                    "config_changed": false,
                    "composition": { "base": "violet" },
                    "appearance": {
                        "expected_revision": violet_revision,
                        "values": { "palette.primary.500": "#010203" }
                    }
                }),
            )
            .unwrap();
        assert_eq!(with_draft["status"], "saved", "{with_draft}");
        assert_eq!(
            with_draft["appearance_composed_values"]["palette.primary.500"], "#010203",
            "the draft edited the candidate base and the response echoes the new composition"
        );
        assert_eq!(
            state.style_theme_values().unwrap()["palette.primary.500"],
            "#010203"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn composition_save_refuses_an_incoherent_composition_without_writing() {
        let (state, root) = composition_state("composition-invalid");
        install_violet_base_and_wide_dock_layer(&state);
        let (revision, config_value) = snapshot_parts(&state);
        let config_before = std::fs::read_to_string(&state.path).unwrap();
        let (effects_revision, assignments) = effects_revision_and_assignments(&state);

        let issues_of = |composition: Value| -> Vec<(String, String)> {
            let result = state
                .handle_command(
                    loof_ipc::settings::method::SAVE,
                    &json!({
                        "expected_revision": revision,
                        "config": config_value,
                        "composition": composition
                    }),
                )
                .unwrap();
            assert_eq!(result["status"], "invalid", "{result}");
            assert_eq!(result["saved"], false);
            result["issues"]
                .as_array()
                .unwrap()
                .iter()
                .map(|issue| {
                    (
                        issue["path"].as_str().unwrap().to_owned(),
                        issue["code"].as_str().unwrap().to_owned(),
                    )
                })
                .collect()
        };
        assert_eq!(
            issues_of(json!({ "base": "ghost" })),
            [("$.composition.base".to_owned(), "unknown_theme".to_owned())]
        );
        assert_eq!(
            issues_of(json!({ "base": "wide-frame" })),
            [("$.composition.base".to_owned(), "not_a_base".to_owned())]
        );
        assert_eq!(
            issues_of(json!({ "layers": ["wide-frame", "ghost", "violet", "wide-frame"] })),
            [
                (
                    "$.composition.layers[1]".to_owned(),
                    "unknown_layer".to_owned()
                ),
                (
                    "$.composition.layers[2]".to_owned(),
                    "not_a_layer".to_owned()
                ),
                (
                    "$.composition.layers[3]".to_owned(),
                    "duplicate_layer".to_owned()
                ),
            ]
        );
        // An Effect assignment to an Effect that is not installed names the composition path.
        let ghost = json!([{ "effect": "ghost-effect", "scope": { "kind": "all_docks" } }]);
        assert_eq!(
            issues_of(
                json!({ "effects": { "expected_revision": effects_revision, "assignments": ghost } })
            ),
            [("$.composition.effects".to_owned(), "invalid".to_owned())]
        );

        // Malformed requests are protocol errors, not issues.
        for (composition, expected) in [
            (json!({}), "composition is empty"),
            (json!({ "base": 3 }), "invalid composition"),
            (json!({ "bse": "violet" }), "invalid composition"),
            (json!("violet"), "invalid composition"),
        ] {
            let error = state
                .handle_command(
                    loof_ipc::settings::method::SAVE,
                    &json!({ "config_changed": false, "composition": composition }),
                )
                .unwrap_err();
            assert_eq!(error.code, -32602);
            assert!(error.message.contains(expected), "{}", error.message);
        }
        let both = state
            .handle_command(
                loof_ipc::settings::method::SAVE,
                &json!({
                    "config_changed": false,
                    "effects": { "expected_revision": effects_revision, "assignments": assignments },
                    "composition": { "effects": { "expected_revision": effects_revision, "assignments": assignments } }
                }),
            )
            .unwrap_err();
        assert_eq!(both.code, -32602);
        assert!(both.message.contains("mutually exclusive"));

        // Nothing was written, whatever the refusal.
        assert_eq!(std::fs::read_to_string(&state.path).unwrap(), config_before);
        assert_eq!(library_on_disk(&root), ("gloof".to_owned(), Vec::new()));
        assert_eq!(snapshot_parts(&state).0, revision);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    #[allow(
        clippy::permissions_set_readonly_false,
        reason = "Windows-only test clearing the read-only attribute it set itself"
    )]
    fn composition_save_rolls_back_theme_composition_and_config_when_the_effects_write_fails() {
        let (state, root) = composition_state("composition-rollback");
        install_violet_base_and_wide_dock_layer(&state);
        let (revision, mut draft) = snapshot_parts(&state);
        draft["hide_taskbar"] = json!(true);
        let config_before = std::fs::read_to_string(&state.path).unwrap();
        let (effects_revision, assignments) = effects_revision_and_assignments(&state);
        // The Effects preflight only reads; making the state file read-only fails the later
        // atomic replacement, after the Theme composition and the configuration were written.
        let effects_state = root.join("effects").join("library.toml");
        let mut permissions = std::fs::metadata(&effects_state).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&effects_state, permissions).unwrap();

        let result = state.handle_command(
            loof_ipc::settings::method::SAVE,
            &json!({
                "expected_revision": revision,
                "config": draft,
                "composition": {
                    "base": "violet",
                    "layers": ["wide-frame"],
                    "effects": {
                        "expected_revision": effects_revision,
                        "assignments": with_every_assignment_enabled(&assignments, false)
                    }
                }
            }),
        );

        let mut permissions = std::fs::metadata(&effects_state).unwrap().permissions();
        permissions.set_readonly(false);
        std::fs::set_permissions(&effects_state, permissions).unwrap();
        let saved = result.expect("a failed Effects write is reported as a refusal, not a crash");
        assert_eq!(saved["status"], "invalid", "{saved}");
        assert_eq!(saved["issues"][0]["path"], "$.composition.effects");
        assert_eq!(std::fs::read_to_string(&state.path).unwrap(), config_before);
        assert_eq!(
            library_on_disk(&root),
            ("gloof".to_owned(), Vec::new()),
            "the composition was rolled back"
        );
        // And in memory: the published state is the previous one.
        assert_eq!(snapshot_parts(&state).0, revision);
        assert_eq!(
            state.style_theme_values().unwrap()["palette.primary.500"],
            "#7f30cd"
        );
        assert!(dock_effect_css(&state).is_some());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn theme_preview_accepts_a_candidate_composition_without_touching_the_saved_one() {
        let (state, root) = composition_state("preview-composition");
        install_violet_base_and_wide_dock_layer(&state);
        let saved_values = state.style_theme_values().unwrap();

        // A composition alone previews a change of base and layers.
        let preview = state
            .preview_theme_command(
                7,
                &json!({ "composition": { "base": "violet", "layers": ["wide-frame"] } }),
            )
            .unwrap();
        assert_eq!(preview["status"], "previewing");
        assert_eq!(preview["theme_id"], Value::Null);
        assert_eq!(preview["composition"]["base"], "violet");
        let values = state.style_theme_values().unwrap();
        assert_eq!(values["palette.primary.500"], "#ab00cd");
        assert_eq!(values["dock.frame.border.width.top"], "7px");
        // The reply carries the very values the surfaces show, so the Settings window that
        // asked re-themes itself at once, without Save (and without waiting for a snapshot).
        assert_eq!(preview["composed_values"]["palette.primary.500"], "#ab00cd");
        assert_eq!(
            preview["composed_values"]["dock.frame.border.width.top"],
            "7px"
        );
        assert_eq!(
            serde_json::from_value::<std::collections::BTreeMap<String, String>>(
                preview["composed_values"].clone()
            )
            .unwrap(),
            values
        );
        // Nothing persisted: the active composition is still gloof, on disk and in the snapshot.
        assert_eq!(library_on_disk(&root), ("gloof".to_owned(), Vec::new()));
        let ToUi::SettingsSnapshot { appearance, .. } = state.snapshot().unwrap() else {
            panic!("expected Settings snapshot")
        };
        assert_eq!(appearance["library"]["active_theme"], "gloof");

        // The draft of an added layer is previewed through the candidate composition...
        state
            .preview_theme_command(
                7,
                &json!({
                    "theme_id": "wide-frame",
                    "values": { "dock.frame.border.width.top": "11px" },
                    "composition": { "layers": ["wide-frame"] }
                }),
            )
            .unwrap();
        assert_eq!(
            state.style_theme_values().unwrap()["dock.frame.border.width.top"],
            "11px"
        );
        assert_eq!(
            state.style_theme_values().unwrap()["palette.primary.500"],
            "#7f30cd",
            "an absent base stays the active one"
        );
        // ...a draft of the candidate base too...
        state
            .preview_theme_command(
                7,
                &json!({
                    "theme_id": "violet",
                    "values": { "palette.primary.500": "#111111" },
                    "composition": { "base": "violet" }
                }),
            )
            .unwrap();
        assert_eq!(
            state.style_theme_values().unwrap()["palette.primary.500"],
            "#111111"
        );
        // ...while the draft of a base that is not the candidate one is not part of it.
        state
            .preview_theme_command(
                7,
                &json!({
                    "theme_id": "gloof",
                    "values": { "palette.primary.500": "#222222" },
                    "composition": { "base": "violet" }
                }),
            )
            .unwrap();
        assert_eq!(
            state.style_theme_values().unwrap()["palette.primary.500"],
            "#ab00cd"
        );

        assert!(state.end_theme_preview(7));
        assert_eq!(state.style_theme_values(), Some(saved_values));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn theme_preview_without_composition_keeps_its_previous_contract() {
        let (state, root) = composition_state("preview-legacy-contract");
        install_violet_base_and_wide_dock_layer(&state);
        // Editing an inactive base previews it as the base, exactly as before B5.
        state
            .preview_theme_command(
                3,
                &json!({ "theme_id": "violet", "values": { "palette.primary.500": "#333333" } }),
            )
            .unwrap();
        assert_eq!(
            state.style_theme_values().unwrap()["palette.primary.500"],
            "#333333"
        );
        // `values` stay mandatory with a `theme_id`, and meaningless without one.
        let missing = state
            .preview_theme_command(3, &json!({ "theme_id": "violet" }))
            .unwrap_err();
        assert!(
            missing.message.contains("preview values"),
            "{}",
            missing.message
        );
        let orphan = state
            .preview_theme_command(
                3,
                &json!({ "values": { "palette.primary.500": "#333333" }, "composition": {} }),
            )
            .unwrap_err();
        assert!(
            orphan.message.contains("requires `theme_id`"),
            "{}",
            orphan.message
        );
        let nothing = state.preview_theme_command(3, &json!({})).unwrap_err();
        assert!(nothing.message.contains("theme_id"), "{}", nothing.message);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn theme_preview_refuses_an_incoherent_composition_and_keeps_the_previous_preview() {
        let (state, root) = composition_state("preview-composition-invalid");
        install_violet_base_and_wide_dock_layer(&state);
        state
            .preview_theme_command(5, &json!({ "composition": { "base": "violet" } }))
            .unwrap();
        let held = state.style_theme_values().unwrap();
        for (composition, expected) in [
            (json!({ "base": "ghost" }), "$.composition.base"),
            (json!({ "base": "wide-frame" }), "$.composition.base"),
            (json!({ "layers": ["violet"] }), "$.composition.layers[0]"),
            (
                json!({ "layers": ["wide-frame", "wide-frame"] }),
                "$.composition.layers[1]",
            ),
        ] {
            let error = state
                .preview_theme_command(5, &json!({ "composition": composition }))
                .unwrap_err();
            assert_eq!(error.code, -32602);
            assert!(error.message.contains(expected), "{}", error.message);
        }
        let unknown_field = state
            .preview_theme_command(5, &json!({ "composition": { "effects": {} } }))
            .unwrap_err();
        assert!(unknown_field.message.contains("invalid composition"));
        assert_eq!(state.style_theme_values(), Some(held));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn effects_preview_is_in_memory_owned_by_one_connection_and_never_written() {
        let (state, root) = composition_state("effects-preview");
        let (_, assignments) = effects_revision_and_assignments(&state);
        let effects_state = root.join("effects").join("library.toml");
        let disk_before = std::fs::read(&effects_state).unwrap();
        let active_css = dock_effect_css(&state).expect("bundled Dock Effects are active");

        let preview = state
            .preview_effects_command(
                41,
                // The Theme's Effects step aside for an assignment of theirs, even switched off.
                &json!({ "assignments": with_every_assignment_enabled(&seeded_assignments(), false) }),
            )
            .unwrap();
        assert_eq!(preview["status"], "previewing");
        assert_eq!(
            dock_effect_css(&state),
            None,
            "every real surface sees the candidate"
        );
        // Never written: the file and the persisted snapshot are untouched.
        assert_eq!(std::fs::read(&effects_state).unwrap(), disk_before);
        assert_eq!(effects_revision_and_assignments(&state).1, assignments);

        // One owner at a time, like the Theme preview.
        let conflict = state
            .preview_effects_command(42, &json!({ "assignments": assignments }))
            .unwrap_err();
        assert_eq!(conflict.code, -32018);
        assert!(!state.end_effects_preview(42));
        assert_eq!(dock_effect_css(&state), None);

        // The owner replaces its own preview; an invalid draft reports issues and changes nothing.
        let invalid = state
            .preview_effects_command(
                41,
                &json!({ "assignments": [{ "effect": "ghost-effect", "scope": { "kind": "all_docks" } }] }),
            )
            .unwrap();
        assert_eq!(invalid["status"], "invalid");
        assert_eq!(invalid["previewing"], false);
        assert_eq!(invalid["issues"][0]["path"], "$.assignments");
        assert_eq!(
            dock_effect_css(&state),
            None,
            "the previous preview stays in place"
        );
        state
            .preview_effects_command(41, &json!({ "assignments": assignments }))
            .unwrap();
        assert_eq!(dock_effect_css(&state), Some(active_css.clone()));

        // A malformed payload is a protocol error; `assignments` is mandatory so that forgetting
        // it does not silently switch every Effect off.
        for params in [
            json!({}),
            json!({ "assignments": "x" }),
            json!({ "assignments": [], "x": 1 }),
        ] {
            let error = state.preview_effects_command(41, &params).unwrap_err();
            assert_eq!(error.code, -32602, "{params}");
        }

        // The end (explicit, or a closed connection) restores the persisted catalog.
        state
            .preview_effects_command(
                41,
                &json!({ "assignments": with_every_assignment_enabled(&seeded_assignments(), false) }),
            )
            .unwrap();
        assert_eq!(dock_effect_css(&state), None);
        assert!(
            state.end_previews(41),
            "a closed connection ends the preview it owned"
        );
        assert_eq!(dock_effect_css(&state), Some(active_css));
        assert!(!state.end_previews(41));
        assert_eq!(std::fs::read(&effects_state).unwrap(), disk_before);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn effects_preview_can_try_an_imported_package_without_installing_it() {
        let (state, root) = composition_state("effects-preview-import");
        let (_, assignments) = effects_revision_and_assignments(&state);
        let import = effect_archive(&[("effect.toml", GLOW_MANIFEST)]);
        let mut candidate = assignments.as_array().unwrap().clone();
        candidate.push(json!({ "effect": "glow", "scope": { "kind": "all_docks" } }));
        let preview = state
            .preview_effects_command(9, &json!({ "assignments": candidate, "imports": [import] }))
            .unwrap();
        assert_eq!(preview["status"], "previewing", "{preview}");
        assert!(preview["import_warnings"].as_array().unwrap().is_empty());
        assert!(
            !root.join("effects").join("glow").exists(),
            "nothing was installed"
        );
        assert!(state.end_effects_preview(9));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn registry_validation_rejects_an_out_of_bounds_value() {
        // `dock.frame.radius.top-left` bounded to 999 in `registry/dock.toml`.
        let mut ids = BTreeMap::new();
        ids.insert("dock.frame.radius.top-left".to_owned(), "1000px".to_owned());
        let error = validate_theme_ids_against_registry(&ids).expect_err("1000px is out of bounds");
        assert!(error.contains("dock.frame.radius.top-left"));
    }

    #[test]
    fn registry_validation_rejects_a_legacy_css_name() {
        let mut values = BTreeMap::new();
        values.insert("--primary-500".to_owned(), "#123456".to_owned());
        let error = validate_theme_ids_against_registry(&values)
            .expect_err("a legacy CSS custom-property name must be refused");
        assert!(error.contains("--primary-500"));
    }

    #[test]
    fn registry_validation_accepts_a_valid_value_and_a_theme_token_link() {
        let mut ids = BTreeMap::new();
        ids.insert("dock.frame.radius.top-left".to_owned(), "28px".to_owned());
        ids.insert(
            "bar.background.material".to_owned(),
            "var(--shell-background-material)".to_owned(),
        );
        assert!(validate_theme_ids_against_registry(&ids).is_ok());
    }

    #[test]
    fn registry_validation_rejects_an_unknown_material_choice() {
        let mut ids = BTreeMap::new();
        ids.insert(
            "shell.background.material".to_owned(),
            "fake-acrylic".to_owned(),
        );
        assert!(validate_theme_ids_against_registry(&ids).is_err());
    }

    /// A set of motion patterns is its names in the registry's order, at least one; a single
    /// name, as a Theme written before the set reads, stays valid.
    #[test]
    fn registry_validation_reads_a_set_of_motion_patterns() {
        let check = |value: &str| validate_theme_token("shell.chromatic-motion.pattern", value);
        assert!(check("flicker").is_ok());
        assert!(check("orbit,flow,depth").is_ok());
        assert!(check("drift,orbit,flow,random,zap,flicker,lightning,depth").is_ok());
        assert!(check("flow,orbit").is_err(), "out of order");
        assert!(check("flow,flow").is_err(), "repeated");
        assert!(check("flow,spin").is_err(), "unknown");
        assert!(check("").is_err(), "at least one pattern");
        assert!(
            validate_theme_token("dock.background.chromatic-motion.pattern", "zap,depth").is_ok()
        );
    }

    #[test]
    fn registry_validation_ignores_ids_it_does_not_know() {
        let mut ids = BTreeMap::new();
        ids.insert("not.a.real.id".to_owned(), "anything".to_owned());
        assert!(validate_theme_ids_against_registry(&ids).is_ok());
    }

    #[test]
    fn themes_duplicate_edit_inactive_and_activate_without_implicit_switch() {
        let path = temp_path("themes-library");
        let root = path.parent().unwrap().to_path_buf();
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let initial = config::Config::default();
        config::write_atomic(&path, &config::serialize_document(&initial).unwrap()).unwrap();
        let state = SettingsState::new_at(path, initial).unwrap();
        let ToUi::SettingsSnapshot { appearance, .. } = state.snapshot().unwrap() else {
            panic!("expected Settings snapshot")
        };
        // Eleven bundled Themes plus three bundled layers
        // (Sharp corners and Soft shadows are no longer shipped), and no seeded
        // "My theme" duplicate on a fresh library.
        let documents = appearance["library"]["themes"].as_array().unwrap();
        assert_eq!(
            documents
                .iter()
                .filter(|theme| theme["kind"] == "base")
                .count(),
            11
        );
        assert_eq!(
            documents
                .iter()
                .filter(|theme| theme["kind"] == "layer")
                .count(),
            3
        );
        assert!(documents.iter().all(|theme| theme["id"] != "my-theme"));
        let base = appearance["library"]["themes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|theme| theme["id"] == "gloof")
            .unwrap();
        assert_eq!(base["undeletable"], true);
        assert_eq!(base["deletable"], false);
        assert!(base.get("protected").is_none());
        assert_eq!(base["original"]["name"], "Gloof");
        let nord = appearance["library"]["themes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|theme| theme["id"] == "nord")
            .unwrap();
        assert_eq!(nord["original"]["name"], "Nord");
        assert_eq!(nord["original"]["values"]["palette.primary.500"], "#5e81ac");

        let duplicated = state
            .handle_command(
                loof_ipc::settings::method::THEME_DUPLICATE,
                &json!({ "theme_id": "gloof", "name": "Night Owl" }),
            )
            .unwrap();
        assert_eq!(duplicated["status"], "duplicated");
        assert_eq!(duplicated["theme_id"], "night-owl");
        assert_eq!(duplicated["appearance"]["library"]["active_theme"], "gloof");
        let duplicate = duplicated["appearance"]["library"]["themes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|theme| theme["id"] == "night-owl")
            .unwrap();
        let active_before_save = state.style_theme_values().unwrap();
        let saved = state
            .handle_command(
                loof_ipc::settings::method::SAVE,
                &json!({
                    "config_changed": false,
                    "appearance": {
                        "theme_id": "night-owl",
                        "expected_revision": duplicate["revision"],
                        "name": "Cyan Night",
                        "description": "A focused cyan Theme.",
                        "values": { "palette.primary.500": "#112233" }
                    }
                }),
            )
            .unwrap();
        assert_eq!(saved["status"], "saved");
        assert_eq!(saved["appearance_description"], "A focused cyan Theme.");
        // "night-owl" is inactive: editing it must not change what real surfaces currently render.
        assert_eq!(state.style_theme_values().unwrap(), active_before_save);
        assert!(
            std::fs::read_to_string(root.join("themes").join("library.toml"))
                .unwrap()
                .contains("active_theme = \"gloof\"")
        );
        let ToUi::SettingsSnapshot { appearance, .. } = state.snapshot().unwrap() else {
            panic!("expected Settings snapshot")
        };
        assert_eq!(appearance["library"]["active_theme"], "gloof");
        let renamed = appearance["library"]["themes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|theme| theme["id"] == "night-owl")
            .unwrap();
        assert_eq!(renamed["name"], "Cyan Night");
        assert_eq!(renamed["description"], "A focused cyan Theme.");

        let exported = state
            .handle_command(
                loof_ipc::settings::method::THEME_EXPORT,
                &json!({ "theme_id": "night-owl" }),
            )
            .unwrap();
        assert_eq!(exported["status"], "exported");
        assert_eq!(exported["filename"], "Cyan Night.gloof-theme");
        assert!(exported["content"].as_str().unwrap().contains("#112233"));

        let imported = state
            .handle_command(
                loof_ipc::settings::method::THEME_IMPORT,
                &json!({ "content": exported["content"] }),
            )
            .unwrap();
        assert_eq!(imported["status"], "imported");
        assert_eq!(imported["theme_id"], "cyan-night");
        // One less than before: a fresh library no longer seeds a "My theme" duplicate.
        assert_eq!(
            imported["appearance"]["library"]["themes"]
                .as_array()
                .unwrap()
                .len(),
            // 11 bundled Themes + 3 bundled layers + the 2 created in this test.
            16
        );

        let deleted = state
            .handle_command(
                loof_ipc::settings::method::THEME_DELETE,
                &json!({ "theme_id": "cyan-night" }),
            )
            .unwrap();
        assert_eq!(deleted["status"], "deleted");
        assert_eq!(
            deleted["appearance"]["library"]["themes"]
                .as_array()
                .unwrap()
                .len(),
            15
        );
        assert!(!root.join("themes").join("cyan-night.toml").exists());
        // An active Theme is not deletable, protected or not. `night-owl` is a plain duplicate, so
        // activating it exercises that rule independently of the factory Theme's own protection.
        state
            .handle_command(
                loof_ipc::settings::method::THEME_ACTIVATE,
                &json!({ "theme_id": "night-owl" }),
            )
            .unwrap();
        assert!(
            state
                .handle_command(
                    loof_ipc::settings::method::THEME_DELETE,
                    &json!({ "theme_id": "night-owl" }),
                )
                .unwrap_err()
                .message
                .contains("active")
        );
        assert!(
            state
                .handle_command(
                    loof_ipc::settings::method::THEME_DELETE,
                    &json!({ "theme_id": "gloof" }),
                )
                .unwrap_err()
                .message
                .contains("cannot be deleted")
        );

        let activated = state
            .handle_command(
                loof_ipc::settings::method::THEME_ACTIVATE,
                &json!({ "theme_id": "night-owl" }),
            )
            .unwrap();
        assert_eq!(activated["status"], "activated");
        assert_eq!(activated["active_theme"], "night-owl");
        assert_eq!(
            state.style_theme_values().unwrap()["palette.primary.500"],
            "#112233"
        );
        assert_eq!(
            activated["appearance"]["library"]["active_theme"],
            "night-owl"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    /// `settings.theme.restore` puts a bundled Theme back to its original content,
    /// outside the draft, without touching the active composition; it refuses what is not bundled,
    /// what is already identical and what is protected, without writing anything.
    #[test]
    fn restoring_a_bundled_theme_returns_it_to_its_original_and_refuses_the_rest() {
        let path = temp_path("theme-restore");
        let root = path.parent().unwrap().to_path_buf();
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let initial = config::Config::default();
        config::write_atomic(&path, &config::serialize_document(&initial).unwrap()).unwrap();
        let state = SettingsState::new_at(path, initial).unwrap();
        let theme_of = |value: &Value, id: &str| -> Value {
            value["library"]["themes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|theme| theme["id"] == id)
                .unwrap()
                .clone()
        };
        let appearance = || {
            let ToUi::SettingsSnapshot { appearance, .. } = state.snapshot().unwrap() else {
                panic!("expected Settings snapshot")
            };
            appearance
        };
        let restore = |id: &str| {
            state.handle_command(
                loof_ipc::settings::method::THEME_RESTORE,
                &json!({ "theme_id": id }),
            )
        };

        // A shipped Theme as installed is already its own original: refused, nothing written.
        let before = theme_of(&appearance(), "nord");
        let nord_file = root.join("themes").join("nord.toml");
        let nord_body = std::fs::read_to_string(&nord_file).unwrap();
        let refused = restore("nord").unwrap_err();
        assert_eq!(refused.code, -32602);
        assert!(refused.message.contains("already matches"));
        assert_eq!(std::fs::read_to_string(&nord_file).unwrap(), nord_body);

        // Edit it (name, description, values), then restore.
        let saved = state
            .handle_command(
                loof_ipc::settings::method::SAVE,
                &json!({
                    "config_changed": false,
                    "appearance": {
                        "theme_id": "nord",
                        "expected_revision": before["revision"],
                        "name": "My Nord",
                        "description": "Mine.",
                        "values": { "palette.primary.500": "#123456" }
                    }
                }),
            )
            .unwrap();
        assert_eq!(saved["status"], "saved");
        let edited = theme_of(&appearance(), "nord");
        assert_eq!(edited["name"], "My Nord");
        assert_ne!(edited["revision"], before["revision"]);
        let active_before = appearance()["library"]["active_theme"].clone();

        let restored = restore("nord").unwrap();
        assert_eq!(restored["status"], "restored");
        assert_eq!(restored["theme_id"], "nord");
        let projected = theme_of(&restored["appearance"], "nord");
        assert_eq!(projected["name"], before["name"]);
        assert_eq!(projected["description"], before["description"]);
        assert_eq!(projected["values"], before["values"]);
        assert_eq!(projected["revision"], before["revision"]);
        assert!(restored["appearance"]["library"] == appearance()["library"]);
        // The composition is untouched, the file is the shipped one again.
        assert_eq!(
            restored["appearance"]["library"]["active_theme"],
            active_before
        );
        assert_eq!(std::fs::read_to_string(&nord_file).unwrap(), nord_body);
        // Restored means identical again: a second restore is refused.
        assert!(
            restore("nord")
                .unwrap_err()
                .message
                .contains("already matches")
        );

        // Refusals: unknown, not shipped (a duplicate), already the original, missing id.
        assert_eq!(restore("ghost").unwrap_err().code, -32602);
        assert!(
            restore("gloof")
                .unwrap_err()
                .message
                .contains("already matches"),
            "`gloof` has an original like the others"
        );
        let duplicated = state
            .handle_command(
                loof_ipc::settings::method::THEME_DUPLICATE,
                &json!({ "theme_id": "nord", "name": "Nord copy" }),
            )
            .unwrap();
        let copy_id = duplicated["theme_id"].as_str().unwrap().to_owned();
        let not_shipped = restore(&copy_id).unwrap_err();
        assert_eq!(not_shipped.code, -32602);
        assert!(not_shipped.message.contains("not a bundled"));
        let missing = state
            .handle_command(loof_ipc::settings::method::THEME_RESTORE, &json!({}))
            .unwrap_err();
        assert_eq!(missing.code, -32602);
        let _ = std::fs::remove_dir_all(root);
    }

    /// Restoring the **active** Theme changes what the real surfaces render
    /// (`style_theme_values`, which the WS router rebroadcasts), and goes back to the bundled
    /// preset.
    #[test]
    fn restoring_the_active_bundled_theme_changes_the_composed_style() {
        let path = temp_path("theme-restore-active");
        let root = path.parent().unwrap().to_path_buf();
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let initial = config::Config::default();
        config::write_atomic(&path, &config::serialize_document(&initial).unwrap()).unwrap();
        let state = SettingsState::new_at(path, initial).unwrap();
        let activated = state
            .handle_command(
                loof_ipc::settings::method::THEME_ACTIVATE,
                &json!({ "theme_id": "nord" }),
            )
            .unwrap();
        let revision = activated["appearance"]["library"]["themes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|theme| theme["id"] == "nord")
            .unwrap()["revision"]
            .clone();
        let shipped = state.style_theme_values().unwrap();
        state
            .handle_command(
                loof_ipc::settings::method::SAVE,
                &json!({
                    "config_changed": false,
                    "appearance": {
                        "theme_id": "nord",
                        "expected_revision": revision,
                        "values": { "palette.primary.500": "#123456" }
                    }
                }),
            )
            .unwrap();
        assert_eq!(
            state.style_theme_values().unwrap()["palette.primary.500"],
            "#123456"
        );
        let restored = state
            .handle_command(
                loof_ipc::settings::method::THEME_RESTORE,
                &json!({ "theme_id": "nord" }),
            )
            .unwrap();
        assert_eq!(restored["appearance"]["library"]["active_theme"], "nord");
        assert_eq!(state.style_theme_values().unwrap(), shipped);
        assert_eq!(
            state.style_theme_values().unwrap()["palette.primary.500"],
            "#5e81ac"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn imported_theme_layer_toggles_over_the_active_base_without_replacing_it() {
        let path = temp_path("theme-layer-toggle");
        let root = path.parent().unwrap().to_path_buf();
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let initial = config::Config::default();
        config::write_atomic(&path, &config::serialize_document(&initial).unwrap()).unwrap();
        let state = SettingsState::new_at(path, initial).unwrap();
        let dock_frame_border_width = "dock.frame.border.width.top";
        let dock_frame_border_color = "dock.frame.border.color";
        let imported = state
            .handle_command(
                loof_ipc::settings::method::THEME_IMPORT,
                &json!({
                    "content": r#"format = 1
id = "wide-frame"
name = "Wide Frame"
version = "1.0.0"
kind = "layer"

[values]
"--dock-frame-border-color" = "var(--primary-500)"
"--dock-frame-border-top-width" = "7px"
"#
                }),
            )
            .unwrap();
        assert_eq!(imported["theme_id"], "wide-frame");
        assert!(
            imported["appearance"]["library"]["active_layers"]
                .as_array()
                .unwrap()
                .is_empty()
        );

        let enabled = state
            .handle_command(
                loof_ipc::settings::method::THEME_LAYER_TOGGLE,
                &json!({ "theme_id": "wide-frame", "enabled": true }),
            )
            .unwrap();
        assert_eq!(enabled["status"], "enabled");
        assert_eq!(enabled["appearance"]["library"]["active_theme"], "gloof");
        assert_eq!(
            enabled["appearance"]["library"]["active_layers"][0],
            "wide-frame"
        );
        let layered = state.style_theme_values().unwrap();
        assert_eq!(layered[dock_frame_border_width], "7px");
        // `dock.frame.border.color`'s own default is `{palette.primary.500}`,
        // which this exact raw value resolves to — the import already stripped this key as
        // redundant (`strip_redundant_keys`), so the sparse composed document correctly omits it
        // rather than keeping a no-op override; the rendered color is unchanged since
        // `loof_style`'s registry layer already supplies the same default.
        assert!(!layered.contains_key(dock_frame_border_color));

        let layer_revision = enabled["appearance"]["library"]["themes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|theme| theme["id"] == "wide-frame")
            .and_then(|theme| theme["revision"].as_str())
            .unwrap();
        let updated = state
            .handle_command(
                loof_ipc::settings::method::SAVE,
                &json!({
                    "config_changed": false,
                    "appearance": {
                        "theme_id": "wide-frame",
                        "expected_revision": layer_revision,
                        "name": "Wide Frame refined",
                        "description": "A scoped dock frame.",
                        "values": {
                            "dock.frame.border.color": "var(--primary-500)",
                            "dock.frame.border.width.top": "9px"
                        }
                    }
                }),
            )
            .unwrap();
        assert_eq!(updated["status"], "saved");
        assert_eq!(updated["appearance_name"], "Wide Frame refined");
        assert_eq!(
            updated["appearance_values"]["dock.frame.border.width.top"],
            "9px"
        );
        assert_eq!(
            state.style_theme_values().unwrap()[dock_frame_border_width],
            "9px"
        );

        let disabled = state
            .handle_command(
                loof_ipc::settings::method::THEME_LAYER_TOGGLE,
                &json!({ "theme_id": "wide-frame", "enabled": false }),
            )
            .unwrap();
        assert_eq!(disabled["status"], "disabled");
        assert!(
            disabled["appearance"]["library"]["active_layers"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        // Gloof's own `dock.frame.border.width.top: "0px"` was pruned from
        // `GLOOF_THEME_OVERRIDES` as redundant (it already resolved to exactly that, via gloof's
        // OWN `material.border.width` override) — disabling the layer correctly leaves the id
        // absent from the sparse composed map altogether now, not explicitly re-declared as "0px".
        assert!(
            !state
                .style_theme_values()
                .unwrap()
                .contains_key(dock_frame_border_width)
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn reload_adopts_a_valid_external_revision() {
        let path = temp_path("reload");
        let root = path.parent().unwrap();
        let _ = std::fs::remove_dir_all(root);
        let initial = config::Config::default();
        config::write_atomic(&path, &config::serialize_document(&initial).unwrap()).unwrap();
        let state = SettingsState::new_at(path.clone(), initial).unwrap();
        let external_config = config::Config {
            hide_taskbar: true,
            ..config::Config::default()
        };
        let external = config::serialize_document(&external_config).unwrap();
        config::write_atomic(&path, &external).unwrap();

        let result = state
            .handle_command(loof_ipc::settings::method::RELOAD, &json!({}))
            .unwrap();
        assert_eq!(result["status"], "reloaded");
        assert_eq!(result["config"]["hide_taskbar"], true);
        let (revision, config) = snapshot_parts(&state);
        assert_eq!(revision, result["revision"]);
        assert_eq!(config["hide_taskbar"], true);
        let _ = std::fs::remove_dir_all(root);
    }

    /// The Setup commands answer through the same entry point as the others, the snapshot lists
    /// the library, and a save leaves a snapshot of the state it replaces.
    #[test]
    fn setup_commands_run_through_the_settings_state() {
        use loof_ipc::setup::{ExportResult, ImportResult, InspectResult, SetupEntry, method};
        let path = temp_path("setups");
        let root = path.parent().unwrap().to_path_buf();
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let state = SettingsState::new_at(path.clone(), config::Config::default()).unwrap();
        let listed = |state: &SettingsState| -> Vec<SetupEntry> {
            let ToUi::SettingsSnapshot { appearance, .. } = state.snapshot().unwrap() else {
                panic!("expected Settings snapshot")
            };
            serde_json::from_value(appearance["setups"].clone()).expect("the projection")
        };
        let shipped = listed(&state);
        assert!(shipped.len() >= 2 && shipped.iter().all(|entry| entry.bundled));

        // Export keeps the Setup in the library; a draft is not read, nothing else is written.
        let exported = state
            .handle_command(
                method::EXPORT,
                &json!({ "name": "My Desktop", "author": "Mira", "keep": true }),
            )
            .unwrap();
        let exported: ExportResult = serde_json::from_value(exported).unwrap();
        assert_eq!(exported.filename, "my-desktop.gloof-setup");
        assert!(
            listed(&state)
                .iter()
                .any(|entry| entry.id == "my-desktop" && !entry.bundled)
        );
        assert!(
            root.join("setups")
                .join("my-desktop")
                .join("setup.toml")
                .is_file()
        );

        // Inspect says what it holds and writes nothing.
        let inspected = state
            .handle_command(
                method::INSPECT,
                &json!({ "filename": "x.gloof-setup", "archive_base64": exported.archive_base64 }),
            )
            .unwrap();
        let inspected: InspectResult = serde_json::from_value(inspected).unwrap();
        assert_eq!(inspected.analysis.manifest.name, "My Desktop");
        assert!(
            inspected
                .analysis
                .installed
                .as_ref()
                .is_some_and(|known| known.identical)
        );
        let from_library = state
            .handle_command(method::INSPECT, &json!({ "id": "my-desktop" }))
            .unwrap();
        let from_library: InspectResult = serde_json::from_value(from_library).unwrap();
        assert_eq!(from_library.analysis.manifest, inspected.analysis.manifest);

        // Import, with the choice the user makes when the id is taken.
        let archive =
            json!({ "filename": "x.gloof-setup", "archive_base64": exported.archive_base64 });
        let identical = state.handle_command(method::IMPORT, &archive).unwrap();
        assert_eq!(identical["status"], "imported");
        let mut copy = archive.clone();
        copy["conflict"] = json!("copy");
        let imported: ImportResult =
            serde_json::from_value(state.handle_command(method::IMPORT, &copy).unwrap()).unwrap();
        assert_eq!(imported.setup_id, "my-desktop-2");
        assert!(
            imported
                .setups
                .iter()
                .any(|entry| entry.id == "my-desktop-2")
        );

        // Errors have their own code, malformed requests the usual one.
        let missing = state
            .handle_command(method::INSPECT, &json!({ "id": "missing" }))
            .unwrap_err();
        assert_eq!(missing.code, loof_ipc::setup::ERROR_CODE as i32);
        for (name, params) in [
            (method::INSPECT, json!({})),
            (method::IMPORT, json!({ "filename": "x.gloof-setup" })),
            (method::EXPORT, json!({ "author": "x" })),
            (method::DELETE, json!({ "id": 3 })),
        ] {
            let error = state.handle_command(name, &params).unwrap_err();
            assert_eq!(error.code, -32602, "{name}");
        }
        let bundled_id = shipped[0].id.clone();
        let refused = state
            .handle_command(method::DELETE, &json!({ "id": bundled_id }))
            .unwrap_err();
        assert_eq!(refused.code, loof_ipc::setup::ERROR_CODE as i32);
        let deleted = state
            .handle_command(method::DELETE, &json!({ "id": "my-desktop-2" }))
            .unwrap();
        assert_eq!(deleted["status"], "deleted");
        assert!(
            listed(&state)
                .iter()
                .all(|entry| entry.id != "my-desktop-2")
        );

        // A save leaves a snapshot of the state it replaces, once per state.
        let ToUi::SettingsSnapshot { effects, .. } = state.snapshot().unwrap() else {
            panic!("expected Settings snapshot")
        };
        let save = json!({
            "config_changed": false,
            "effects": {
                "expected_revision": effects["revision"],
                "assignments": effects["assignments"].clone()
            }
        });
        state
            .handle_command(loof_ipc::settings::method::SAVE, &save)
            .unwrap();
        let snapshots = root.join("setups").join("_snapshots");
        let taken: Vec<_> = std::fs::read_dir(&snapshots).unwrap().collect();
        assert_eq!(taken.len(), 1);
        let taken = taken[0].as_ref().unwrap().path();
        assert!(taken.join("themes.toml").is_file() && taken.join("effects.toml").is_file());
        state
            .handle_command(loof_ipc::settings::method::SAVE, &save)
            .unwrap();
        assert_eq!(
            std::fs::read_dir(&snapshots).unwrap().count(),
            1,
            "same state, no new snapshot"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn ticket_is_atomic_and_removed_only_by_its_owner() {
        let root =
            std::env::temp_dir().join(format!("loof-settings-ticket-{}", std::process::id()));
        let path = root.join(TICKET_NAME);
        let _ = std::fs::remove_dir_all(&root);
        let guard = ConnectionTicketGuard::publish_at(path.clone(), 43123, &"a".repeat(32))
            .expect("publish ticket");
        let body = std::fs::read_to_string(&path).expect("ticket exists");
        let ticket: ConnectionTicket = serde_json::from_str(&body).expect("ticket parses");
        assert_eq!(ticket.port, 43123);
        assert_eq!(ticket.protocol, loof_ipc::PROTOCOL_VERSION);
        // The ticket says which gloof this is; the test binary runs from target\.
        assert_eq!(
            ticket.build.provenance,
            loof_ipc::settings::Provenance::Development
        );
        assert!(!ticket.build.exe.is_empty());
        drop(guard);
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(root);
    }
}
