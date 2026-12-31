// `windows` subsystem (no console), in debug as in release: no terminal window at launch, at session
// startup or under `dev-run.ps1`, which writes the logs to a file instead (owner's review of 5 Dec).
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]
//! loof-core — the core (process 1), supervisor of the UI process.
//!
//! Final role: everything that touches the system (appbar, window enumeration, hooks, providers,
//! WM subscription) + UI supervision (heartbeat watchdog, host restart).
//!
//! Runtime: the host receives native bootstrap data on its command line, while each renderer uses
//! the authenticated bounded loopback WebSocket. System providers publish through
//! [`Publisher`], which filters subscriptions and serves snapshots. [`supervise`] restarts a dead
//! or stale UI generation. A named mutex/event handoff makes a user relaunch replace the whole core
//! cooperatively; only an explicit `ShellShutdown` stops it without replacement.

mod activity_log;
mod attention;
mod audio;
mod audio_control;
mod autostart;
mod bar_modules;
mod build_info;
mod candidate;
mod config;
mod control_tray;
mod crash_notice;
#[cfg(test)]
mod damaged_inputs;
mod diagnostic_bundle;
mod diagnostics;
mod dock;
mod dock_starts;
#[cfg(test)]
mod effective_golden;
mod effects;
mod effects_in_theme;
mod file_types;
mod first_launch;
mod folder_icons;
mod icon_contrast;
mod installed_apps;
mod instance_looks;
mod jumplist;
mod kill_job;
mod launcher;
mod layer_writes;
mod module_designs;
mod module_detail;
mod module_host;
mod modules;
mod network;
mod notifications;
mod pin_groups;
mod policy_config;
mod providers;
mod publisher;
mod registry_config;
mod rescue_shortcut;
mod service_supervisor;
mod session_health;
mod settings;
mod settings_shortcut;
mod setups;
mod share_name;
mod shell_lifecycle;
mod single_instance;
mod startup_phases;
mod state_store;
mod style;
mod surface_motion;
mod surface_set;
mod system;
mod system_worker;
mod systray;
mod taskbar;
mod theme_alpha;
mod theme_bar_border;
#[cfg(test)]
mod theme_contrast;
mod theme_keys;
mod theme_layer_opacity;
mod theme_retired;
mod theme_update_notice;
mod theme_updates;
mod themes;
mod update;
mod velopack_probe;
mod windows_support;
mod ws;

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use crate::publisher::Publisher;
use crate::service_supervisor::ServiceSupervisor;
use crate::session_health::{SessionHealth, SessionStatus};
use crate::single_instance::InstanceGuard;
use crate::surface_set::shown_surfaces;
use crate::ws::ServerConfig;
use velopack::VelopackApp;
use windows::Win32::System::Diagnostics::Debug::{
    EXCEPTION_EXECUTE_HANDLER, EXCEPTION_POINTERS, SetUnhandledExceptionFilter,
};

/// Bounded delay for all the configured surfaces to signal their readiness; the native taskbar
/// stays visible during this startup window. Inherited value, to be reviewed against
/// the measured startup of the GPUI host.
const READINESS_TIMEOUT: Duration = Duration::from_secs(30);
/// Once readiness has been reached, five missed one-second heartbeats mean the UI is frozen.
const HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(5);
/// A closed socket leaves the host time to reconnect (500 ms, `core_link::RECONNECT`) and send its
/// first heartbeat. Freezes without a closed socket stay covered by HEARTBEAT_TIMEOUT.
const DISCONNECT_GRACE: Duration = Duration::from_secs(2);
/// Polling cadence of the session (process death + heartbeat freshness).
const WATCH_POLL: Duration = Duration::from_millis(500);
/// What the shell's end waits for its services before the process exits: a restart or a
/// Quit does not wait on a read it cannot interrupt. The others stop within 150 ms (measured).
const SERVICES_GRACE: Duration = Duration::from_millis(400);
/// A session that lasted at least this long is considered **stable** → the backoff restarts from
/// zero (it was not a crash loop).
const STABLE_SESSION: Duration = Duration::from_secs(30);
/// Initial backoff and ceiling between two restarts (anti crash-loop).
///
/// How long a crashed host stays away, in code: its end is seen within [`WATCH_POLL`] when
/// the process dies, after [`DISCONNECT_GRACE`] when a surface's socket closes, or after
/// [`HEARTBEAT_TIMEOUT`] when a surface freezes; the next host is then launched after the backoff,
/// 200 ms for the first crash after a [`STABLE_SESSION`], doubled at each quick crash up to 5 s.
/// A first crash thus costs at most 0.7 s before the relaunch, plus the host's own start until its
/// surfaces are ready (`ui_host_started` to `surfaces_ready` in `shell-incidents.jsonl`). Meanwhile
/// the taskbar stays hidden after an isolated crash of
/// a ready, stable session, and comes back otherwise ([`gives_the_taskbar_back`]).
const BACKOFF_INITIAL: Duration = Duration::from_millis(200);
const BACKOFF_MAX: Duration = Duration::from_secs(5);
/// The UI host may stop the entire shell only through this explicit, reserved exit code.
const SHELL_SHUTDOWN_EXIT_CODE: i32 = 20;
/// Velopack kills fast callbacks after fifteen seconds during update. Leave enough time for the
/// path-scoped rescue pass and updater bookkeeping after the cooperative core handoff.
const VELOPACK_HANDOFF_TIMEOUT: Duration = Duration::from_secs(6);

fn systray_state_owner(
    surfaces: &[config::SurfaceConfig],
) -> Option<(String, Option<Vec<String>>)> {
    // A Bar remains first even when a Dock precedes it in TOML: changing that precedence would
    // silently abandon the historical `<bar>-systray.json`. Docks are eligible only as the
    // fallback that makes a genuinely Dock-only profile self-contained.
    // A Systray asleep paints nothing: it owns the state only when no other one is awake.
    // One on a surface in standby is asleep too: the surface has no window.
    let systray_of = |awake: bool| {
        surfaces
            .iter()
            .filter(|surface| surface.kind == config::SurfaceKind::Bar)
            .chain(
                surfaces
                    .iter()
                    .filter(|surface| surface.kind == config::SurfaceKind::Dock),
            )
            .find_map(|surface| {
                surface
                    .start
                    .iter()
                    .chain(&surface.center)
                    .chain(&surface.end)
                    .find(|module| {
                        module.kind() == "systray"
                            && (module.is_awake() && surface.is_enabled()) == awake
                    })
                    .map(|module| (surface.name.clone(), module.string_list_option("pinned")))
            })
    };
    systray_of(true).or_else(|| systray_of(false))
}

/// The handshake declaration and the role of each surface the host shows: by type, a
/// Bar its Modules per zone, a Dock its pinned apps (`dock_payloads`, by name) and Modules, each
/// with the installed Modules of its type. At startup, and again for the set of surfaces a Save
/// gives the shell without a restart of the core.
pub(crate) fn surface_layouts(
    shown: &[config::SurfaceConfig],
    mut dock_payloads: HashMap<String, serde_json::Value>,
    module_library: Option<&modules::ModuleLibrary>,
) -> Vec<(loof_ipc::SurfaceId, serde_json::Value, ws::SurfaceRole)> {
    let mut layouts = Vec::new();
    for s in shown {
        let mut payload = match s.kind {
            config::SurfaceKind::Bar => config::surface_payload(s),
            config::SurfaceKind::Dock => {
                let mut p = dock_payloads
                    .remove(&s.name)
                    .unwrap_or_else(|| serde_json::json!({ "pinned": [] }));
                // Ordering of the pinned apps: behavior → config, pushed at the
                // handshake (no live reload, like the other `gloof.toml` settings).
                if s.group_pinned_is_unknown() {
                    eprintln!(
                        "[loof-core] surface {}: unknown option `applications.group_pinned = {:?}` → \"ungrouped\" (expected: start | end | ungrouped)",
                        s.name,
                        s.applications_string_option("group_pinned").unwrap_or("")
                    );
                }
                if let Some(o) = p.as_object_mut() {
                    // System modules use the same normalized declarations on bar and dock.
                    // The auto-hide and the handle come with them, and the geometry with the band
                    // it reserves (the dock lays itself out along its edge): all are shown
                    // live.
                    let modules = config::surface_payload(s);
                    for key in config::LIVE_DECLARATION_KEYS {
                        o.insert(key.into(), modules[key].clone());
                    }
                }
                p
            }
        };
        if let Some(library) = module_library {
            match library.runtime_for(s.kind) {
                Ok(installed) => {
                    if let Some(object) = payload.as_object_mut() {
                        object.insert("installed_modules".to_owned(), serde_json::json!(installed));
                    }
                }
                Err(error) => eprintln!(
                    "[loof-core] custom Modules omitted from {} ({error})",
                    s.name
                ),
            }
        }
        let role = match s.kind {
            config::SurfaceKind::Bar => ws::SurfaceRole::Bar,
            config::SurfaceKind::Dock => ws::SurfaceRole::Dock,
        };
        layouts.push((s.surface_id(), payload, role));
    }
    layouts
}

/// The Bars in declaration order, for the update on offer: the first on the primary monitor shows
/// it.
fn bar_slots(shown: &[config::SurfaceConfig]) -> Vec<update::offer::BarSlot> {
    shown
        .iter()
        .filter(|s| s.kind == config::SurfaceKind::Bar)
        .map(|s| update::offer::BarSlot {
            surface: s.surface_id(),
            monitor: s.monitor_or_default(),
        })
        .collect()
}

/// The surfaces that keep pinned applications: every Dock, standby ones included (their state is
/// kept like the others'), and the Bars shown that list applications.
fn pin_surface_names(
    surfaces: &[config::SurfaceConfig],
    shown: &[config::SurfaceConfig],
) -> (Vec<String>, Vec<String>) {
    let docks = surfaces
        .iter()
        .filter(|s| s.kind == config::SurfaceKind::Dock)
        .map(|s| s.name.clone())
        .collect();
    let bars = shown
        .iter()
        .filter(|s| s.kind == config::SurfaceKind::Bar && s.holds_applications_module())
        .map(|s| s.name.clone())
        .collect();
    (docks, bars)
}

/// The geometry of the surfaces the host shows, owned by the config and passed at launch
/// as ONE JSON argument (`--surfaces`): fixed per-setting flags do not scale to N
/// surfaces. Modules/CSS travel through WS, not here.
fn host_surfaces_json(shown: &[config::SurfaceConfig]) -> String {
    serde_json::to_string(&shown.iter().map(host_surface).collect::<Vec<_>>())
        .unwrap_or_else(|_| "[]".into())
}

/// One surface as the host opens it: an entry of `--surfaces`, and what the host is told to open
/// for a surface a preview of Settings brings.
pub(crate) fn host_surface(s: &config::SurfaceConfig) -> serde_json::Value {
    {
        {
            {
                serde_json::json!({
                    "name": s.name,
                    "type": s.kind.as_str(),
                    "edge": s.edge_or_default(),
                    "monitor": s.monitor_or_default(),
                    "thickness": s.thickness_or_default(),
                    "reserved": s.reserved_or_default(),
                    "reserves_space": s.reserves_space_or_default(),
                    "on_top": s.on_top_or_default(),
                    "preview": s.preview_or_default(),
                    "preview_layout": s.preview_layout_or_default(),
                    "preview_thumbnails": s.preview_thumbnails_or_default(),
                    "auto_hide": s.auto_hide_effective(),
                    "auto_hide_delay": s.auto_hide_delay_or_default(),
                    "auto_hide_wake": s.auto_hide_wake_or_default(),
                    "auto_hide_wake_delay": s.auto_hide_wake_delay_or_default(),
                    "collapsed_hint": s.collapsed_hint_or_default(),
                    "collapsed_hint_width": s.collapsed_hint_width_or_default(),
                    "collapsed_hint_fixed_width": s.collapsed_hint_fixed_width_or_default(),
                })
            }
        }
    }
}

fn run_velopack_startup() {
    VelopackApp::build()
        .set_auto_apply_on_startup(false)
        .on_after_install_fast_callback(|_| install_start_menu_entries())
        .on_after_update_fast_callback(|_| install_start_menu_entries())
        .on_before_update_fast_callback(|_| quiesce_for_velopack_or_exit())
        .on_before_uninstall_fast_callback(|_| {
            rescue_shortcut::remove();
            settings_shortcut::remove();
            file_types::remove();
            autostart::remove_for_uninstall();
            quiesce_for_velopack_or_exit()
        })
        .run();
}

/// The Start Menu entries that the install and update hooks (re)create: refreshed in place, so an
/// update neither duplicates an entry nor leaves a stale target. A "Start with Windows" turned off
/// in Settings stays off whatever shortcut the setup created. The shared files open in
/// Settings on a double click.
fn install_start_menu_entries() {
    rescue_shortcut::install();
    settings_shortcut::install();
    file_types::register();
    autostart::reapply_choice();
}

fn quiesce_for_velopack_or_exit() {
    if let Err(error) = quiesce_for_velopack() {
        eprintln!("[loof-core] Velopack quiesce failed: {error}");
        std::process::exit(1);
    }
}

fn quiesce_for_velopack() -> Result<(), String> {
    // Preserve the pre-loof setting across the whole handoff. A cooperative resident core normally
    // consumes the durable marker while exiting; carrying the value lets rescue re-assert it after
    // the final forced-process pass, when Explorer can no longer be mutated by an old process.
    let pending_taskbar_state = taskbar::pending_recovery_state();
    // Make Explorer visible immediately. The resident core normally restores auto-hide while shutting
    // down; rescue receives our snapshot so its final pass does not depend on the marker still existing.
    taskbar::emergency_restore();
    let handoff = InstanceGuard::acquire_for_handoff(VELOPACK_HANDOFF_TIMEOUT);
    if let Err(error) = &handoff {
        eprintln!("[loof-core] cooperative Velopack handoff failed ({error}); forcing siblings");
    }

    let current = std::env::current_exe()
        .map_err(|error| format!("cannot resolve the Velopack callback executable: {error}"))?;
    let directory = current
        .parent()
        .ok_or_else(|| "Velopack callback executable has no parent directory".to_owned())?;
    let rescue = directory.join(loof_profile::install::RESCUE_EXE);
    let mut rescue_command = Command::new(&rescue);
    rescue_command
        .arg("--installation-directory")
        .arg(directory)
        .arg("--exclude-pid")
        .arg(std::process::id().to_string());
    if let Some(previous) = pending_taskbar_state {
        rescue_command
            .arg("--restore-taskbar-state")
            .arg(previous.to_string());
    }
    let status = rescue_command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|error| format!("cannot launch {}: {error}", rescue.display()))?;
    if !status.success() {
        return Err(format!("{} exited with status {status}", rescue.display()));
    }
    drop(handoff);
    Ok(())
}

/// Copies the default profile's data of the `loof` era into the gloof roots, once. A failure leaves
/// the legacy roots as they were and is retried on the next start; this session then runs on what
/// the gloof roots hold.
fn adopt_legacy_data() {
    use loof_profile::adopt::{self, Adoption};
    if !loof_profile::Profile::current().is_ok_and(loof_profile::Profile::is_default) {
        return;
    }
    match adopt::adopt_default_profile() {
        Ok(Adoption::AlreadyDone) => {}
        Ok(Adoption::NothingToAdopt) => {
            diagnostics::record("legacy_data", serde_json::json!({ "adopted": false }));
        }
        Ok(Adoption::Adopted(report)) => {
            eprintln!(
                "[loof-core] data of the loof era adopted: {} file(s), set aside: {:?}, taskbar marker: {:?}",
                report.files, report.set_aside, report.taskbar_marker
            );
            diagnostics::record(
                "legacy_data",
                serde_json::json!({
                    "adopted": true,
                    "files": report.files,
                    "set_aside": report.set_aside,
                    "taskbar_marker": format!("{:?}", report.taskbar_marker),
                }),
            );
        }
        Err(error) => {
            eprintln!("[loof-core] data of the loof era not adopted, retried next start: {error}");
            diagnostics::record(
                "legacy_data",
                serde_json::json!({ "error": error.to_string() }),
            );
        }
    }
}

fn main() -> std::io::Result<()> {
    // A Module's own process is served before anything else: it never touches the shell
    // (no taskbar hook, no Velopack, no instance), and its crash must not look like the shell's.
    if let Some(code) = module_host::serve_if_requested() {
        std::process::exit(code);
    }
    startup_phases::begin();
    // Order matters: the taskbar hook, installed last, wraps the crash log hook, so the taskbar is
    // shown again before anything is written, even when the write fails.
    loof_profile::logs::install_panic_hook(env!("CARGO_BIN_NAME"), env!("CARGO_PKG_VERSION"));
    taskbar::install_panic_hook();
    install_native_crash_filter();
    // Velopack owns transport and swap only; the transaction, readiness proof and rollback stay with
    // gloof. This must run before any shell mutation: on install, update and uninstall
    // Velopack relaunches this binary with dedicated arguments, and `run` may then terminate or
    // restart the process. Taking the instance guard, repairing the taskbar or creating an appbar
    // before this point would mutate the shell from inside an installer hook. The two crash handlers
    // above are pure diagnostics with no observable effect, so they legitimately precede it.
    // Auto-apply stays off: the core applies a release explicitly, it never inherits one at startup.
    run_velopack_startup();
    // Velopack starts the core from its release folder: every app it opens would keep that folder
    // open and block the next update. Done after the Velopack hooks, which expect to run there.
    loof_profile::install::leave_release_dir();
    // B1 exercises the installed Rust SDK without creating a second shell session. Only the
    // disposable package identity is accepted; the updater still runs our normal fast callbacks.
    if velopack_probe::run_if_requested()? {
        return Ok(());
    }
    // The diagnostic of Repair gloof reads `current\` and nothing else: no instance to take.
    if update::repair::diagnose_if_requested()? {
        return Ok(());
    }
    // Acquire before startup repair, config migration, providers or shell mutations. A second launch
    // blocks here until the first has shut down cooperatively and released this guard.
    // An invalid session profile fails here, before anything is written.
    // A launch that starts the shell takes the taskbar over from the running core, which then
    // leaves it hidden through the handoff; an update or a repair gets it back as before.
    let takeover = (!update::apply_requested() && !update::repair::apply_requested())
        .then(single_instance::TaskbarTakeover::announce)
        .flatten();
    let instance = InstanceGuard::acquire()?;
    drop(takeover);
    startup_phases::mark("instance_acquired");
    let inherited = instance.handed_over() && taskbar::keep_inherited_hidden();
    // Update transaction, still before any shell mutation: an `--update-apply` request
    // took the instance from the running session to hand over to the guardian, and an interrupted
    // transaction goes back to it. Either way this core exits without starting the shell. A hand
    // back that fails starts the shell, taskbar visible, rather than exit before its repair. A
    // `--repair-apply` request hands over the same way.
    if update::run_if_requested()?
        || update::repair::apply_if_requested()?
        || update::resume_if_open()
    {
        if inherited {
            taskbar::startup_repair();
        }
        drop(instance);
        return Ok(());
    }
    diagnostics::record(
        "core_started",
        serde_json::json!({
            "version": env!("CARGO_PKG_VERSION"),
            "profile": loof_profile::Profile::current().ok().and_then(loof_profile::Profile::name),
            "executable": std::env::current_exe().ok(),
        }),
    );
    // Under the guard, before the taskbar marker or the configuration is read: the default profile
    // adopts the data of the `loof` era once.
    adopt_legacy_data();
    // A setup run since the last session may have recreated the logon entry the user turned off;
    // the hooks re-apply the choice too, but an update runs Velopack's own shortcut pass
    // after its hook, and that pass also takes the app id of gloof's own Start Menu entries.
    std::thread::spawn(|| {
        autostart::reapply_choice();
        rescue_shortcut::initialize_com();
        rescue_shortcut::repair();
        settings_shortcut::repair();
    });
    if !inherited {
        taskbar::startup_repair();
    }
    startup_phases::mark("taskbar_repaired");
    let host = ui_host_path();
    eprintln!(
        "[loof-core] starting (PID {}) — UI host supervisor: {}",
        std::process::id(),
        host.display()
    );

    // The core owns the config; it pushes it to each surface on its handshake (through
    // the WS server), modules **normalized** to `{ type, options }`:
    // surfaces are a **list** (`[[surface]]`, free type + name) — all the wiring loops over it.
    let loaded = config::load();
    // Neither a fallback nor a file with values set aside is the file on disk, and a development
    // build on the default profile leaves the installed release's file as it is: no startup cleanup
    // may write the configuration in memory over it.
    let preserve_config_file = loaded.preserves_file();
    let config::Loaded {
        config: mut cfg,
        fallback: config_fallback,
        set_aside: config_set_aside,
        read_only: config_read_only,
    } = loaded;
    // On probation, a configuration that fell back to defaults withholds the health proof.
    update::note_config(config_fallback.is_none());
    if !candidate::owns_system_effects() {
        // Candidate session: the active shell keeps the taskbar.
        cfg.hide_taskbar = false;
        eprintln!(
            "[loof-core] candidate session: no system effect (taskbar, AppBar, systray, commands)"
        );
    }
    // At logon the core may start before Explorer has created its taskbar: wait for it,
    // bounded and with the taskbar untouched, instead of giving up hiding for the whole session.
    if cfg.hide_taskbar {
        taskbar::wait_for_explorer();
    }
    // Persist the undo state before the UI host registers any product AppBar. The taskbar remains
    // visible until all surfaces are ready; failure only disables hiding for this safe session.
    if cfg.hide_taskbar
        && let Err(error) = taskbar::prepare_recovery_marker()
    {
        eprintln!("[taskbar] hiding disabled: the initial state could not be recorded ({error})");
        cfg.hide_taskbar = false;
    }
    // A session that does not hide the taskbar gives back the one it inherited hidden.
    if inherited && !cfg.hide_taskbar {
        taskbar::startup_repair();
    }
    // What the supervision hides the taskbar for: this, then the Saves that apply it live.
    taskbar::set_wanted(cfg.hide_taskbar);
    let mut surfaces_cfg = cfg.effective_surfaces().unwrap_or_else(|e| {
        eprintln!("[loof-core] surface configuration rejected ({e}) → defaults");
        config::Config::default()
            .effective_surfaces()
            .expect("the built-in surface identities are valid")
    });

    // Reference doc: `gloof-reference.md` lives next to `gloof.toml`, a copy embedded in
    // the binary and refreshed whenever its content differs (each binary update brings the user's
    // doc up to date). Also removes the generated schema files older builds left there.
    config::ensure_schemas();

    // Systray state has one authority: `<surface>-systray.json`. Before starting any
    // publisher, create/validate that state and absorb the former module `pinned` seed only when no
    // consolidated state exists. The seed is removed from TOML only after state persistence and a
    // dedicated backup both succeed.
    let (systray_surface, systray_seed) = systray_state_owner(&surfaces_cfg).unwrap_or_else(|| {
        (
            "bar".to_string(),
            cfg.module_default_string_list("systray", "pinned"),
        )
    });
    // The state stays in the file that held it, wherever the Module sits now.
    let systray_surface = {
        let owner = systray::state_owner(&systray_surface);
        if owner != systray_surface {
            eprintln!(
                "[loof-core] systray state kept in {owner}-systray.json (the composition names {systray_surface})"
            );
        }
        owner
    };
    let seed_can_be_removed =
        systray::init_systray_state(&systray_surface, systray_seed.as_deref());
    if seed_can_be_removed
        && !preserve_config_file
        && let Some(path) = config::config_path()
    {
        match cfg.migrate_systray_seed_on_disk(&path) {
            Ok(Some(cleaned)) => {
                cfg = cleaned;
                surfaces_cfg = cfg.effective_surfaces().unwrap_or_else(|error| {
                    eprintln!(
                        "[loof-core] configuration after the systray migration rejected ({error}) → defaults"
                    );
                    config::Config::default()
                        .effective_surfaces()
                        .expect("the built-in surface identities are valid")
                });
                eprintln!(
                    "[loof-core] systray seed migrated to {}-systray.json, then removed from gloof.toml",
                    systray_surface
                );
            }
            Ok(None) => {}
            Err(error) => {
                eprintln!("[loof-core] systray seed kept in gloof.toml (migration failed: {error})")
            }
        }
    }

    // "Taskbar" state of the dock (order + pinned apps) moved out of the TOML into one JSON per
    // surface (`<name>-taskbar.json`): NON-destructive migration (pins from the old
    // `pinned` TOML, order from `dock-order.json`). **Before** the window publisher (it reads the
    // order at the 1st snapshot). The effective pinned apps (JSON) then feed `init_pinned_multi`.
    // `absorb_legacy_order`: the old `dock-order.json` was unique; now each dock carries
    // its own order → the **first** declared dock inherits it, the following ones start
    // blank.
    let mut pins_migrated = false;
    let mut dock_pins: Vec<(String, Vec<config::PinnedApp>)> = surfaces_cfg
        .iter()
        .filter(|s| s.kind == config::SurfaceKind::Dock)
        .enumerate()
        .map(|(i, s)| {
            let (pins, migrated) = dock::init_taskbar_state(&s.name, s.pinned.clone(), i == 0);
            pins_migrated |= migrated;
            (s.name.clone(), pins)
        })
        .collect();
    // A Status bar that holds an `applications` Module pins applications like a Dock:
    // its own `<name>-taskbar.json`, one list shared by all its occurrences. It has nothing to
    // migrate. A Bar without that Module keeps no state at all.
    dock_pins.extend(
        surfaces_cfg
            .iter()
            .filter(|s| s.kind == config::SurfaceKind::Bar && s.holds_applications_module())
            .map(|s| (s.name.clone(), dock::init_bar_taskbar_state(&s.name))),
    );
    if pins_migrated && !preserve_config_file {
        // Safety net: saves gloof.toml BEFORE rewriting it without `pinned` (if a `.bak` does not
        // exist yet — e.g. put there by the v1→v2 migration of the same launch, more precious
        // because it is the original). At this stage the pinned apps are ALREADY persisted in the
        // JSON (init_taskbar_state only reports the migration after a successful JSON write); this
        // `.bak` additionally covers the case of an interrupted rewrite. The rewrite itself is
        // atomic (config::save → write_atomic).
        if let Some(p) = config::config_path() {
            let bak = p.with_extension("toml.bak");
            if !bak.exists() {
                let _ = std::fs::copy(&p, &bak);
            }
        }
        // Rewrites gloof.toml WITHOUT `pinned` (now in the JSON state) — only once.
        let mut cleaned = cfg.clone();
        for surface in &mut cleaned.surfaces {
            surface.pinned.clear();
        }
        config::save(&cleaned);
        cfg = cleaned;
        eprintln!(
            "[loof-core] pinned apps migrated from TOML → <surface>-taskbar.json; `pinned` removed from gloof.toml"
        );
    }

    // The surfaces that get a window. One in standby keeps its state, migrated above like the
    // others, but no window, no handshake and no readiness to wait for; its pinned icons are not
    // extracted, nobody would show them.
    let shown_cfg = shown_surfaces(&surfaces_cfg);
    let is_shown = |name: &str| shown_cfg.iter().any(|s| s.name == name);
    for s in surfaces_cfg.iter().filter(|s| !is_shown(&s.name)) {
        eprintln!(
            "[loof-core] surface {} (type={}) in standby: declared, not shown",
            s.name,
            s.kind.as_str()
        );
    }
    dock_pins.retain(|(name, _)| is_shown(name));

    // The shell reads no CSS file: `SettingsState` (built further down) holds the
    // composed Theme in memory.

    // Providers, watchers, window tracking: started **only once**, independent of UI
    // restarts. They publish into the `Publisher`, which routes to the subscribed connections.
    let publisher = Arc::new(Publisher::new());
    let mut services = ServiceSupervisor::new();
    let shell_shutdown_requested = Arc::new(AtomicBool::new(false));
    // Settings' *Update and restart* ends the session through the same flag as the tray's Quit.
    // The Bars in declaration order: the first on the primary monitor shows the update on offer.
    update::session::install(
        publisher.clone(),
        shell_shutdown_requested.clone(),
        bar_slots(&shown_cfg),
    );
    if candidate::owns_system_effects() {
        control_tray::register(&mut services, shell_shutdown_requested.clone());
        // The keyboard Launcher: its global shortcut is a system effect, so a
        // candidate session never registers it.
        launcher::install(&mut services, publisher.clone(), &cfg.launcher);
    }
    providers::register_all(&mut services, publisher.clone());
    // `LOOF_TRACE_FRAMES` only: every 5 s, the wake-ups of every core thread by name.
    loof_winsys::watch_trace::spawn_thread_census();

    // Pinned apps of ALL the dock surfaces (and of the Bars that list applications), sourced from
    // the JSON state: a single extraction pass
    // (COM), global launch map (union) + handshake payload per surface.
    //
    // **Before** the window publisher: the pinned apps travel in the `Snapshot`.
    // Publishing a first snapshot before they are ready would memorize it with `pinned: []` (the
    // `Publisher` replays the last payload on subscription) — the dock would then erase the pinned
    // apps that the handshake has just given it.
    let dock_payloads = dock::init_pinned_multi(dock_pins, dock::icon_cache_dir());
    startup_phases::mark("pinned_icons_ready");

    // Window scope per surface: a Dock can limit its Applications list
    // and a Bar by default limits its Active window singleton to its own screen.
    // Screen tracking stays absent if no occurrence needs it.
    for s in surfaces_cfg.iter().filter(|s| s.windows_is_unknown()) {
        eprintln!(
            "[loof-core] surface {}: unknown option `applications.windows = {:?}` → \"all\" (expected: all | this_monitor)",
            s.name,
            s.applications_string_option("windows").unwrap_or("")
        );
    }
    // Collapsed hint: an unknown value reads as the default, said once at startup.
    for s in surfaces_cfg
        .iter()
        .filter(|s| s.collapsed_hint_is_unknown())
    {
        eprintln!(
            "[loof-core] surface {}: unknown `collapsed_hint = {:?}` → \"{}\" (expected: handle | none)",
            s.name,
            s.collapsed_hint.as_deref().unwrap_or(""),
            s.collapsed_hint_or_default()
        );
    }
    for s in surfaces_cfg
        .iter()
        .filter(|s| s.collapsed_hint_width_is_unknown())
    {
        eprintln!(
            "[loof-core] surface {}: unknown `collapsed_hint_width = {:?}` → \"{}\" (expected: dock | fixed)",
            s.name,
            s.collapsed_hint_width.as_deref().unwrap_or(""),
            s.collapsed_hint_width_or_default()
        );
    }
    // `edge` outside top/bottom used to fall back SILENTLY to top (binary parsing of the host) —
    // now normalized/validated in the core (single point), fallback to the type's default +
    // announcement.
    for s in surfaces_cfg.iter().filter(|s| s.edge_is_unknown()) {
        eprintln!(
            "[loof-core] surface {}: unknown `edge = {:?}` → \"{}\" (expected: {})",
            s.name,
            s.edge.as_deref().unwrap_or(""),
            s.edge_or_default(),
            s.edges().join(" | ")
        );
    }
    dock::set_window_scopes(config::window_scopes(&shown_cfg));

    // Windows subsystem: publishes on `windows` for Docks and Active window Bars.
    // Self-exclusion: the core by **exact** pid (its own windows —
    // attention, systray spy — but NOT its children: the apps launched by ShellExecute are among
    // them); the UI host and its descendant processes by **subtree** (`exclusion::set_roots` at
    // watchdog spawn).
    dock::register_window_publisher(&mut services, publisher.clone(), vec![std::process::id()]);
    // Systray: Shell_TrayWnd spy host → publishes on the `systray` topic for
    // Bar/Dock Modules. Independent of UI restarts. The global state (order/pinned apps) lives in
    // `<surface>-systray.json`, under the historical Bar or, for a Dock-only profile, under the
    // Dock. Init BEFORE the publisher (it reads the order/pins at the 1st snapshot).
    if candidate::owns_system_effects() {
        systray::register_systray_publisher(&mut services, publisher.clone());
    }

    // Notifications: native `UserNotificationListener` provider → `notifications`
    // topic (a loof bar widget subscribes to it). Dedicated thread, independent of UI restarts.
    notifications::register_notifications_publisher(&mut services, publisher.clone());

    // Attention requests: native `HSHELL_FLASH` shell hook provider → `attention` topic
    // (the dock marks `.item.attention`). Dedicated thread, independent of UI restarts. The same
    // shell hook window announces the applications that are starting (`HSHELL_WINDOWCREATED`); its
    // windows are never an application's (exact pid of the core).
    attention::register_attention_publisher(
        &mut services,
        publisher.clone(),
        vec![std::process::id()],
    );

    // Readiness/liveness is tracked independently for every required product surface. The popup is
    // optional and therefore absent from this set. The native taskbar remains visible until all of
    // these surfaces have completed `Hello` and sent their first heartbeat.
    let session_health = Arc::new(SessionHealth::new(
        shown_cfg.iter().map(config::SurfaceConfig::surface_id),
    ));

    // Effects are the final optional style layer, after the composed Theme, resolved per render
    // target. Public surfaces retain their SurfaceId; the shared
    // notification panel is one logical internal target. A broken library never prevents the shell
    // from starting: the Theme stays authoritative.
    let (effect_runtime, effects_error) = match config::effects_dir() {
        Some(root) => match effects::EffectRuntime::open_or_create(
            root,
            effects::configured_surfaces(&surfaces_cfg),
        ) {
            Ok(runtime) => (Some(Arc::new(runtime)), None),
            Err(error) => {
                eprintln!("[loof-core] Effects unavailable; Theme retained ({error})");
                (None, Some(error.to_string()))
            }
        },
        None => (None, Some("Effect library path unavailable".to_owned())),
    };

    // Installed Modules are trusted executable packages. Each public surface receives only the
    // packages that declare compatibility with its type; paths stay core-private. An invalid
    // library disables custom Modules without affecting built-ins or shell startup.
    let module_library = match config::modules_dir() {
        Some(root) => match modules::ModuleLibrary::open_or_create(
            root,
            registry_config::built_in_module_ids(&loof_registry::Registry.to_json()),
        ) {
            Ok(library) => Some(Arc::new(library)),
            Err(error) => {
                eprintln!("[loof-core] Modules unavailable; built-ins retained ({error})");
                None
            }
        },
        None => None,
    };

    // Wiring PER SURFACE: handshake payload by TYPE (bar = modules per zone; dock =
    // pinned + modules).
    let mut surfaces = HashMap::new();
    let mut roles = HashMap::new();
    for (surface_id, payload, role) in
        surface_layouts(&shown_cfg, dock_payloads, module_library.as_deref())
    {
        surfaces.insert(surface_id.clone(), payload);
        roles.insert(surface_id, role);
    }
    // The popup owns no configurable surface declaration, but uses the exact same typed-style
    // snapshot path as every other surface. Its connection appears only after the first lazy open.
    let popup_id = loof_ipc::SurfaceId::internal_popup();
    surfaces.insert(popup_id.clone(), serde_json::json!({ "type": "popup" }));
    roles.insert(popup_id, ws::SurfaceRole::Popup);
    // Settings is an optional, on-demand product process. Its semantic snapshot deliberately omits
    // migration-only pinned entries: runtime pin state lives in per-dock JSON.
    let settings_config = config::Config {
        version: config::CURRENT_CONFIG_VERSION,
        hide_taskbar: cfg.hide_taskbar,
        developer_mode: false,
        fullscreen_saving: cfg.fullscreen_saving.clone(),
        customize_modifier: cfg.customize_modifier.clone(),
        launcher: cfg.launcher.clone(),
        bar: None,
        dock: None,
        defaults: cfg.defaults.clone(),
        surfaces: cfg
            .surfaces
            .iter()
            .cloned()
            .map(|mut surface| {
                surface.pinned.clear();
                surface
            })
            .collect(),
    };
    // Settings is an optional, on-demand editor: its state failing to initialize (e.g. no config
    // directory) must NOT take down the resident shell (bar / dock / taskbar). Log and run without it.
    let settings_state = match settings::SettingsState::new_with_effects(
        settings_config,
        config_fallback,
        config_set_aside,
        config_read_only,
        effect_runtime.clone(),
        effects_error,
    ) {
        Ok(state) => Some(Arc::new(state)),
        Err(error) => {
            eprintln!("[loof-core] Settings unavailable (state not initialized): {error}");
            None
        }
    };
    let settings_id = loof_ipc::SurfaceId::internal_settings();
    surfaces.insert(
        settings_id.clone(),
        serde_json::json!({ "type": "settings" }),
    );
    roles.insert(settings_id, ws::SurfaceRole::Settings);
    // Once per version of gloof, a few seconds after the start: say that Themes have a new version.
    if let Some(state) = settings_state.clone() {
        theme_update_notice::spawn(state.clone(), publisher.clone());
        // The crash of the previous core, written down by its host: one incident, one toast.
        crash_notice::spawn();
        // The first start of the public install opens the tour, which asks about Start with
        // Windows.
        first_launch::spawn(publisher.clone());
        // The Bar's update element shows the Theme updates too.
        update::session::attach_themes(Arc::new(theme_update_notice::BarThemes::new(state)));
    }
    // Effects change outside any Settings write (a package edited or imported by hand), hence their
    // own watcher. It recomposes the typed style from the current Theme of `SettingsState`.
    if let Some(runtime) = effect_runtime.clone() {
        effects::register_watcher(
            &mut services,
            runtime,
            settings_state.clone(),
            publisher.clone(),
        );
    }
    // What a relaunched host shows, see `shown_now` below.
    let running_state = settings_state.clone();
    let server_config = Arc::new(ServerConfig {
        surfaces: std::sync::RwLock::new(surfaces),
        roles: std::sync::RwLock::new(roles),
        effect_runtime,
        settings_state,
    });
    let (ws_port, ws_token, settings_token) = ws::start_server(
        publisher.clone(),
        server_config.clone(),
        session_health.clone(),
    )?;
    // A failed discovery-ticket write (AV lock, full disk, ACL) must not abort startup either —
    // Settings just won't be discoverable this run.
    let _settings_ticket = match settings::ConnectionTicketGuard::publish(ws_port, &settings_token)
    {
        Ok(ticket) => ticket,
        Err(error) => {
            eprintln!("[loof-core] Settings discovery ticket not published: {error}");
            None
        }
    };
    let (preview_port, preview_token) = dock::start_preview_resolver()?;
    startup_phases::mark("server_ready");

    // The surfaces the host shows at each launch, with their geometry: those of the
    // running configuration, which a Save may have moved since the start, or changed the
    // set of. Without Settings' state, those of the start.
    let running_surfaces = || {
        running_state
            .as_ref()
            .and_then(|state| state.running_surface_configs())
    };
    let shown_now =
        || running_surfaces().map_or_else(|| shown_cfg.clone(), |running| shown_surfaces(&running));
    // A Save changed the set of surfaces: what the core keeps per surface follows it before the
    // host is relaunched with it. The services, the Launcher's shortcut and the
    // connection of Settings stay as they are.
    let reseat = |shown: &[config::SurfaceConfig]| {
        let all = running_surfaces().unwrap_or_else(|| shown.to_vec());
        if let Some(runtime) = server_config.effect_runtime.as_ref() {
            runtime.set_surfaces(effects::configured_surfaces(&all));
        }
        let (docks, bars) = pin_surface_names(&all, shown);
        let mut pins = dock::reseat_pin_surfaces(&docks, &bars);
        pins.retain(|(name, _)| shown.iter().any(|s| s.name == *name));
        let dock_payloads = dock::init_pinned_multi(pins, dock::icon_cache_dir());
        server_config.replace_public_surfaces(surface_layouts(
            shown,
            dock_payloads,
            module_library.as_deref(),
        ));
        update::session::set_bars(bar_slots(shown));
        dock::set_window_scopes(config::window_scopes(shown));
        dock::republish();
    };
    let host_surfaces = HostSurfaces {
        wired: surface_set::host_set(&shown_cfg),
        shown: &shown_now,
        reseat: &reseat,
    };
    for s in &shown_cfg {
        eprintln!(
            "[loof-core] surface {} (type={}, edge={}, monitor={}, thickness={}, {})",
            s.name,
            s.kind.as_str(),
            s.edge_or_default(),
            s.monitor_or_default(),
            s.thickness_or_default(),
            if s.reserves_space_or_default() {
                "reserving"
            } else {
                "floating"
            }
        );
    }

    // Supervision loop: (re)starts the UI host and watches it until the shell's clean shutdown.
    let endpoints = UiEndpoints {
        ws_port,
        ws_token: &ws_token,
        preview_port,
        preview_token: &preview_token,
        fullscreen_saving: cfg.fullscreen_saving().to_owned(),
        customize_modifier: cfg.customize_modifier().to_owned(),
    };
    let shell_control = ShellControl {
        instance: &instance,
        shutdown_requested: &shell_shutdown_requested,
        lifecycle: shell_lifecycle::Lifecycle::new(publisher.clone()),
    };
    let supervise_end = supervise(
        &host,
        host_surfaces,
        &endpoints,
        &session_health,
        &services,
        &shell_control,
    );
    services.shutdown_before_exit(SERVICES_GRACE);
    startup_phases::mark("services_stopped");
    // **Safety net**: the shell stops cleanly → its taskbar is given back to the user.
    // No-op if the hiding was not enabled. A *killed* core does not pass through here: the way out
    // is then to restart Explorer (a `SW_HIDE` does not survive shell recreation).
    taskbar::restore();
    // The windows get their own minimize animation back.
    loof_winsys::flight::release_all();
    match supervise_end {
        SuperviseEnd::ShellShutdown => {
            activity_log::note_now("shell_shutdown", serde_json::json!({}));
            eprintln!("[loof-core] supervisor finished.")
        }
        SuperviseEnd::InstanceHandoff => {
            activity_log::note_now("shell_handover", serde_json::json!({}));
            startup_phases::mark("handoff_released");
            eprintln!("[loof-core] handoff finished; the new instance can start.")
        }
    }
    Ok(())
}

unsafe extern "system" fn unhandled_exception_restore(
    _exception: *const EXCEPTION_POINTERS,
) -> i32 {
    taskbar::emergency_restore();
    EXCEPTION_EXECUTE_HANDLER
}

fn install_native_crash_filter() {
    unsafe { SetUnhandledExceptionFilter(Some(unhandled_exception_restore)) };
}

/// Outcome of a UI session, from the supervisor's point of view.
#[derive(Debug, Eq, PartialEq)]
enum SessionEnd {
    /// Explicit request to stop the whole shell, never inferred from a generic process success.
    ShellShutdown,
    /// A second core launch requested a full cooperative replacement.
    InstanceHandoff,
    /// Failure (crash code ≠ 0, lost heartbeat, supervision error) → restart. `ready`: every surface
    /// of this session had reported healthy before it ended.
    Crash { reason: &'static str, ready: bool },
    /// A Save changed the set of surfaces: the host is relaunched with it at once,
    /// the taskbar left as it is.
    Relaunch,
}

#[derive(Debug, Eq, PartialEq)]
enum SuperviseEnd {
    ShellShutdown,
    InstanceHandoff,
}

fn classify_ui_exit(code: Option<i32>, ready: bool) -> SessionEnd {
    if code == Some(SHELL_SHUTDOWN_EXIT_CODE) {
        SessionEnd::ShellShutdown
    } else {
        SessionEnd::Crash {
            reason: "host exited without a ShellShutdown request",
            ready,
        }
    }
}

struct UiEndpoints<'a> {
    ws_port: u16,
    ws_token: &'a str,
    preview_port: u16,
    preview_token: &'a str,
    /// Effective `fullscreen_saving`, passed to the host.
    fullscreen_saving: String,
    /// Effective `customize_modifier`, passed to the host.
    customize_modifier: String,
}

struct ShellControl<'a> {
    instance: &'a InstanceGuard,
    shutdown_requested: &'a AtomicBool,
    /// The surfaces' exit before the host is stopped.
    lifecycle: shell_lifecycle::Lifecycle,
}

/// The surfaces the host shows, which a Save may change without a restart of the core.
struct HostSurfaces<'a> {
    /// The set the core's registries are wired for: that of the start, then of the last relaunch.
    wired: Vec<surface_set::HostSurface>,
    /// The surfaces to show now, with their geometry: those of the running configuration.
    shown: &'a dyn Fn() -> Vec<config::SurfaceConfig>,
    /// Brings what the core keeps per surface to a new set, before its host is launched.
    reseat: &'a dyn Fn(&[config::SurfaceConfig]),
}

/// What the supervision does once a session ended: the taskbar goes back to the user unless the
/// host is relaunched on purpose, with a new set of surfaces, or relaunched quickly after an
/// isolated crash: a session that had been ready and lived a [`STABLE_SESSION`] is not a
/// crash loop, so the next host takes over a hidden taskbar, within about a second. A crash before
/// readiness or within a crash loop, a stop or a handover gives it back; the next session that never
/// becomes ready gives it back too, when its readiness times out.
fn gives_the_taskbar_back(end: &SessionEnd, lived: Duration) -> bool {
    match end {
        SessionEnd::Relaunch => false,
        SessionEnd::Crash { ready, .. } => !(*ready && lived >= STABLE_SESSION),
        SessionEnd::ShellShutdown | SessionEnd::InstanceHandoff => true,
    }
}

/// Supervision loop: starts the UI host, plugs the channel, watches the session,
/// and **restarts** on failure (anti crash-loop backoff). A generic exit, including code 0, is a
/// crash; only the reserved `ShellShutdown` exit code stops the core. A Save that changes the set of
/// surfaces relaunches the host alone with it, without the taskbar coming back.
fn supervise(
    host: &Path,
    mut surfaces: HostSurfaces<'_>,
    endpoints: &UiEndpoints<'_>,
    health: &Arc<SessionHealth>,
    services: &ServiceSupervisor,
    control: &ShellControl<'_>,
) -> SuperviseEnd {
    let mut backoff = BACKOFF_INITIAL;
    loop {
        if control.shutdown_requested.load(Ordering::Acquire) {
            return SuperviseEnd::ShellShutdown;
        }
        if control.instance.restart_requested() {
            return SuperviseEnd::InstanceHandoff;
        }
        services.warn_unhealthy(Duration::from_secs(10));
        let started = Instant::now();
        // Read before the surfaces: a Save in between relaunches once more, never once less.
        let relaunches = surface_set::relaunch_requests();
        let shown = (surfaces.shown)();
        let set = surface_set::host_set(&shown);
        if set != surfaces.wired {
            eprintln!("[loof-core] the set of surfaces changed: the host is launched with it");
            (surfaces.reseat)(&shown);
            surfaces.wired = set;
        }
        let generation = health.begin_session_for(shown.iter().map(|s| s.surface_id()));
        let launched = SystemTime::now();
        let mut child = match spawn_ui(host, &host_surfaces_json(&shown), endpoints, generation) {
            Ok(c) => c,
            Err(e) => {
                taskbar::restore();
                eprintln!("[loof-core] UI launch failed ({e}) → retrying in {backoff:?}");
                if control.instance.wait_for_restart(backoff) {
                    return SuperviseEnd::InstanceHandoff;
                }
                backoff = (backoff * 2).min(BACKOFF_MAX);
                continue;
            }
        };
        eprintln!("[loof-core] UI host launched (PID {}).", child.id());
        startup_phases::mark("ui_host_launched");
        diagnostics::record(
            "ui_host_started",
            serde_json::json!({ "generation": generation, "ui_pid": child.id() }),
        );
        // Subtree self-exclusion: the host AND its descendants (pids
        // foreign to ours) must never enter the window list. Re-declared at each
        // restart — the pid changes. NEVER the core as root: the apps it launches through
        // ShellExecute are its direct children (it excludes itself by exact pid, see
        // register_window_publisher).
        loof_winsys::exclusion::set_roots(vec![child.id()]);
        // The Launcher hands this process the foreground when its shortcut is pressed.
        launcher::note_host(child.id());
        control_tray::note_shell(true);

        let end = watch_session(
            &mut child, generation, health, services, control, relaunches, launched,
        );
        control_tray::note_shell(false);
        let lived = started.elapsed();
        // A relaunch on purpose, or a quick one after an isolated crash, keeps the taskbar as
        // it is, hidden and its recovery marker with it: the next session hides it again,
        // or gives it back if its surfaces never become ready.
        let taskbar_back = gives_the_taskbar_back(&end, lived);
        if taskbar_back {
            taskbar::restore();
        }

        match end {
            SessionEnd::Relaunch => {
                eprintln!(
                    "[loof-core] host relaunched with the new set of surfaces after {lived:?}."
                );
                diagnostics::record(
                    "ui_host_relaunched",
                    serde_json::json!({
                        "generation": generation,
                        "ui_pid": child.id(),
                        "lived_ms": lived.as_millis(),
                        "reason": "set of surfaces",
                    }),
                );
                backoff = BACKOFF_INITIAL;
            }
            SessionEnd::ShellShutdown => {
                eprintln!("[loof-core] explicit shell shutdown received after {lived:?}.");
                return SuperviseEnd::ShellShutdown;
            }
            SessionEnd::InstanceHandoff => {
                eprintln!("[loof-core] user restart received after {lived:?}.");
                return SuperviseEnd::InstanceHandoff;
            }
            SessionEnd::Crash { reason, .. } => {
                // Stable session ⇒ it was not a crash loop: the backoff restarts from zero.
                if lived >= STABLE_SESSION {
                    backoff = BACKOFF_INITIAL;
                }
                eprintln!(
                    "[loof-core] UI session ended after {lived:?} ({reason}) → restarting in {backoff:?}"
                );
                diagnostics::record(
                    "ui_host_restart_scheduled",
                    serde_json::json!({
                        "generation": generation,
                        "ui_pid": child.id(),
                        "lived_ms": lived.as_millis(),
                        "reason": reason,
                        "backoff_ms": backoff.as_millis(),
                        "taskbar_kept_hidden": !taskbar_back,
                    }),
                );
                if control.instance.wait_for_restart(backoff) {
                    return SuperviseEnd::InstanceHandoff;
                }
                backoff = (backoff * 2).min(BACKOFF_MAX);
            }
        }
    }
}

/// Starts the UI host process. CLI args: the **list of surfaces** (geometry owned by the config,
/// serialized as JSON in a single argument), plus the **WS port + token** (topology B) that the
/// host passes to each surface to connect to the core. No more data pipe:
/// stdio inherited for the logs (the IPC goes through WS).
fn spawn_ui(
    host: &Path,
    surfaces_json: &str,
    endpoints: &UiEndpoints<'_>,
    generation: u64,
) -> std::io::Result<Child> {
    let mut command = Command::new(host);
    command.args([
        "--surfaces",
        surfaces_json,
        "--ws-port",
        &endpoints.ws_port.to_string(),
        "--preview-port",
        &endpoints.preview_port.to_string(),
        "--session",
        &generation.to_string(),
        "--core-pid",
        &std::process::id().to_string(),
    ]);
    command.args(["--fullscreen-saving", &endpoints.fullscreen_saving]);
    command.args(["--customize-modifier", &endpoints.customize_modifier]);
    let stderr = if cfg!(debug_assertions) {
        Stdio::inherit()
    } else {
        match diagnostics::open_ui_host_stderr() {
            Ok(file) => Stdio::from(file),
            Err(error) => {
                diagnostics::record(
                    "ui_host_log_unavailable",
                    serde_json::json!({ "error": error.to_string() }),
                );
                Stdio::inherit()
            }
        }
    };
    command
        // Capability tokens go through the environment, not argv: a same-user process can read another
        // process's command line without elevation (WMI/PEB) and command lines leak into logs. The
        // child reads and scrubs them at startup.
        .env("LOOF_WS_TOKEN", endpoints.ws_token)
        .env("LOOF_PREVIEW_TOKEN", endpoints.preview_token)
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(stderr)
        .spawn()
}

/// The last panic the UI host `pid` launched at `launched` wrote to crash.log, for the
/// incident record of its end: the host's panic hook writes it before the process ends,
/// so the incident names the cause without matching pids by hand.
fn host_panic(pid: u32, launched: SystemTime) -> Option<serde_json::Value> {
    let folder = loof_profile::logs::dir()?;
    let panic = loof_profile::logs::last_panic_of(&folder, pid, launched)?;
    eprintln!(
        "[loof-core] UI host panicked at {}: {}",
        panic.location, panic.message
    );
    Some(serde_json::json!({
        "location": panic.location,
        "message": panic.message,
    }))
}

/// Watch one UI generation. Every required surface must connect and emit a first heartbeat before
/// the taskbar can be hidden; one missing surface restores it before the host is killed, one stale
/// surface of a ready session leaves the choice to the supervision.
fn watch_session(
    child: &mut Child,
    generation: u64,
    health: &Arc<SessionHealth>,
    services: &ServiceSupervisor,
    control: &ShellControl<'_>,
    relaunches: u64,
    launched: SystemTime,
) -> SessionEnd {
    let (instance, lifecycle) = (control.instance, &control.lifecycle);
    let mut recovering_surfaces: Option<Vec<loof_ipc::SurfaceId>> = None;
    let mut ready = false;
    // The last status read was Healthy: only then is the host asked to play its exit.
    let mut healthy = false;
    // When this generation's surfaces enter, the taskbar handled first.
    let mut arrival = shell_lifecycle::Arrival::default();
    loop {
        if control.shutdown_requested.load(Ordering::Acquire) {
            leave_if_healthy(child, healthy, lifecycle, true);
            taskbar::restore();
            let _ = child.kill();
            let _ = child.wait();
            return SessionEnd::ShellShutdown;
        }
        if instance.restart_requested() {
            return hand_over(child, healthy, lifecycle);
        }
        // A Save changed the set of surfaces since this host was launched: it goes, without
        // the taskbar, and the supervision launches the next one with the new set at once.
        if surface_set::relaunch_requests() != relaunches {
            leave_if_healthy(child, healthy, lifecycle, false);
            let _ = child.kill();
            let _ = child.wait();
            return SessionEnd::Relaunch;
        }
        services.warn_unhealthy(Duration::from_secs(10));
        match child.try_wait() {
            Ok(Some(status)) => {
                diagnostics::record(
                    "ui_host_exited",
                    serde_json::json!({
                        "generation": generation,
                        "ui_pid": child.id(),
                        "exit_code": status.code(),
                        "panic": host_panic(child.id(), launched),
                    }),
                );
                return classify_ui_exit(status.code(), ready);
            }
            Ok(None) => {
                let status = health.status(READINESS_TIMEOUT, HEARTBEAT_TIMEOUT, DISCONNECT_GRACE);
                healthy = matches!(status, SessionStatus::Healthy);
                if !ready && matches!(status, SessionStatus::Healthy) {
                    ready = true;
                    startup_phases::mark("surfaces_ready");
                }
                match status {
                    SessionStatus::Awaiting { .. } => {}
                    SessionStatus::Healthy => {
                        if let Some(surfaces) = recovering_surfaces.take() {
                            diagnostics::record(
                                "ui_host_recovered",
                                serde_json::json!({
                                    "generation": generation,
                                    "ui_pid": child.id(),
                                    "surfaces": surfaces,
                                }),
                            );
                        }
                        // On probation: the readiness of every surface is the health proof,
                        // and the taskbar stays visible until the guardian commits.
                        update::on_session_ready(generation);
                        // The work area changes in one burst: the taskbar is handled once
                        // the host's surfaces are painted (or `ENTER_TIMEOUT` after the first
                        // Healthy poll), then the host reserves its bands and its surfaces enter.
                        let phase =
                            arrival.healthy(shell_lifecycle::ready_for(generation), Instant::now());
                        // `hide_taskbar` may change while the shell runs: Save applies it,
                        // a preview never does.
                        match shell_lifecycle::taskbar_move(
                            phase,
                            taskbar::hiding_step(taskbar::wanted(), taskbar::is_hiding()),
                            update::taskbar_may_hide,
                        ) {
                            shell_lifecycle::TaskbarMove::Hide => {
                                if let Err(error) = taskbar::spawn_taskbar_hider() {
                                    eprintln!(
                                        "[taskbar] hiding refused: no durable safety net ({error})"
                                    );
                                }
                            }
                            shell_lifecycle::TaskbarMove::Release => {
                                eprintln!("[taskbar] hiding turned off: the taskbar is given back");
                                taskbar::release();
                            }
                            shell_lifecycle::TaskbarMove::Wait
                            | shell_lifecycle::TaskbarMove::Refused
                            | shell_lifecycle::TaskbarMove::Keep => {}
                        }
                        if phase != shell_lifecycle::Phase::Waiting {
                            taskbar::settle_handoff();
                        }
                        if phase == shell_lifecycle::Phase::Enter {
                            startup_phases::mark("shell_entered");
                            lifecycle.enter();
                        }
                    }
                    SessionStatus::Recovering { disconnected, cold } => {
                        let surfaces = disconnected
                            .iter()
                            .chain(&cold)
                            .cloned()
                            .collect::<BTreeSet<_>>()
                            .into_iter()
                            .collect::<Vec<_>>();
                        if recovering_surfaces.as_ref() != Some(&surfaces) {
                            eprintln!(
                                "[loof-core] WS recovery: surfaces={surfaces:?}, grace={DISCONNECT_GRACE:?}"
                            );
                            diagnostics::record(
                                "ui_host_recovering",
                                serde_json::json!({
                                    "generation": generation,
                                    "ui_pid": child.id(),
                                    "surfaces": surfaces,
                                    "disconnected": disconnected,
                                    "cold": cold,
                                    "disconnect_grace_ms": DISCONNECT_GRACE.as_millis(),
                                }),
                            );
                            recovering_surfaces = Some(surfaces);
                        }
                    }
                    SessionStatus::Degraded {
                        disconnected,
                        cold,
                        stale,
                    } => {
                        eprintln!(
                            "[loof-core] UI session degraded: disconnected={disconnected:?}, cold={cold:?}, stale={stale:?}"
                        );
                        diagnostics::record(
                            "ui_host_degraded",
                            serde_json::json!({
                                "generation": generation,
                                "ui_pid": child.id(),
                                "disconnected": disconnected,
                                "cold": cold,
                                "stale": stale,
                                "readiness_timeout_ms": READINESS_TIMEOUT.as_millis(),
                                "heartbeat_timeout_ms": HEARTBEAT_TIMEOUT.as_millis(),
                                "disconnect_grace_ms": DISCONNECT_GRACE.as_millis(),
                            }),
                        );
                        // Never ready: the taskbar comes back before the host is killed. Once
                        // ready, the supervision decides, after the kill.
                        if !ready {
                            taskbar::restore();
                        }
                        let _ = child.kill();
                        let _ = child.wait();
                        // A panic on one of the host's threads may leave the process alive but
                        // a surface silent: its cause is named too.
                        if let Some(panic) = host_panic(child.id(), launched) {
                            diagnostics::record(
                                "ui_host_panicked",
                                serde_json::json!({
                                    "generation": generation,
                                    "ui_pid": child.id(),
                                    "panic": panic,
                                }),
                            );
                        }
                        return SessionEnd::Crash {
                            reason: "readiness or heartbeat lost on a surface",
                            ready,
                        };
                    }
                }
                // The poll waits on the restart request itself: a relaunch is seen at once. Until
                // the shell has entered, it is short, so that `shell.ready` is acted on at once.
                if instance.wait_for_restart(arrival.poll(WATCH_POLL, Instant::now())) {
                    return hand_over(child, healthy, lifecycle);
                }
            }
            Err(e) => {
                eprintln!("[loof-core] could not watch the process ({e}) → kill.");
                taskbar::restore();
                let _ = child.kill();
                let _ = child.wait();
                return SessionEnd::Crash {
                    reason: "process watch error",
                    ready: false,
                };
            }
        }
    }
}

/// Asks the host to play the surfaces' exit, only for a session last seen healthy whose host
/// still runs: a degraded, crashed or exited host may be frozen and is never waited for. Bounded by
/// [`shell_lifecycle::budget`]; past it, the caller goes on as before.
fn leave_if_healthy(
    child: &mut Child,
    healthy: bool,
    lifecycle: &shell_lifecycle::Lifecycle,
    release: bool,
) {
    if healthy && matches!(child.try_wait(), Ok(None)) {
        lifecycle.leave(release);
    }
}

/// A relaunch takes over the session: the surfaces leave, the taskbar back, then the UI host
/// stopped.
fn hand_over(
    child: &mut Child,
    healthy: bool,
    lifecycle: &shell_lifecycle::Lifecycle,
) -> SessionEnd {
    startup_phases::mark("handoff_requested");
    leave_if_healthy(child, healthy, lifecycle, true);
    if single_instance::taskbar_taken_over() {
        taskbar::leave_hidden();
    }
    taskbar::restore();
    let _ = child.kill();
    let _ = child.wait();
    startup_phases::mark("ui_host_stopped");
    SessionEnd::InstanceHandoff
}

/// Path of the shell's GPUI host binary: next to our own executable
/// (same build folder, whether it is `target/debug` in dev or the install folder in
/// distribution).
fn ui_host_path() -> PathBuf {
    let exe = std::env::current_exe().expect("path of the current executable");
    let dir = exe.parent().expect("executable folder");
    dir.join(loof_profile::install::GPUI_HOST_EXE)
}

#[cfg(test)]
mod tests {
    use super::{
        SHELL_SHUTDOWN_EXIT_CODE, STABLE_SESSION, SessionEnd, bar_slots, classify_ui_exit, config,
        gives_the_taskbar_back, host_surfaces_json, pin_surface_names, shown_surfaces,
        surface_layouts, systray_state_owner, ui_host_path,
    };

    /// The names of the product executables come from `loof_profile::install` only,
    /// and match the `[[bin]]` names Cargo gives the binaries.
    #[test]
    fn this_binary_and_its_host_have_the_names_of_loof_profile() {
        assert_eq!(
            format!("{}.exe", env!("CARGO_BIN_NAME")),
            loof_profile::install::CORE_EXE
        );
        assert_eq!(
            ui_host_path().file_name().unwrap(),
            loof_profile::install::GPUI_HOST_EXE
        );
    }

    #[test]
    fn only_the_reserved_exit_code_stops_the_shell() {
        assert_eq!(
            classify_ui_exit(Some(SHELL_SHUTDOWN_EXIT_CODE), true),
            SessionEnd::ShellShutdown
        );
        assert!(matches!(
            classify_ui_exit(Some(0), true),
            SessionEnd::Crash { ready: true, .. }
        ));
        assert!(matches!(
            classify_ui_exit(None, false),
            SessionEnd::Crash { ready: false, .. }
        ));
    }

    /// The host relaunched on purpose with a new set of surfaces leaves the taskbar as
    /// it is; so does the quick relaunch after an isolated crash of a ready, stable session. A
    /// crash before readiness or within a crash loop, a stop or a handover gives it back.
    #[test]
    fn the_taskbar_stays_hidden_through_a_relaunch_or_an_isolated_crash() {
        let crash = |ready| SessionEnd::Crash {
            reason: "readiness or heartbeat lost on a surface",
            ready,
        };
        let quick = STABLE_SESSION / 2;
        assert!(!gives_the_taskbar_back(&SessionEnd::Relaunch, quick));
        assert!(!gives_the_taskbar_back(&crash(true), STABLE_SESSION));
        for (end, lived) in [
            (crash(true), quick),
            (crash(false), STABLE_SESSION * 2),
            (SessionEnd::ShellShutdown, STABLE_SESSION),
            (SessionEnd::InstanceHandoff, STABLE_SESSION),
        ] {
            assert!(
                gives_the_taskbar_back(&end, lived),
                "{end:?} after {lived:?}"
            );
        }
    }

    /// The handshake declaration of each surface the host shows, and its role, from its type: the
    /// same at startup and for a set of surfaces a Save gives the shell.
    #[test]
    fn the_layouts_of_a_set_of_surfaces_follow_their_types() {
        let config: config::Config = toml::from_str(
            r#"
version = 6
[[surface]]
type = "bar"
name = "top"
center = ["clock"]
[[surface]]
type = "dock"
name = "side"
"#,
        )
        .unwrap();
        let shown = config.effective_surfaces().unwrap();
        let pins = std::collections::HashMap::from([(
            "side".to_owned(),
            serde_json::json!({ "pinned": [{ "app_key": "a" }] }),
        )]);
        let layouts = surface_layouts(&shown, pins, None);
        let roles: Vec<_> = layouts
            .iter()
            .map(|(surface, _, role)| (surface.as_str().to_owned(), *role))
            .collect();
        assert_eq!(
            roles,
            [
                ("top".to_owned(), crate::ws::SurfaceRole::Bar),
                ("side".to_owned(), crate::ws::SurfaceRole::Dock)
            ]
        );
        assert_eq!(layouts[1].1["pinned"][0]["app_key"], "a");
        assert_eq!(
            layouts[1].1["edge"], "bottom",
            "the Dock's declaration has its geometry"
        );
        assert_eq!(bar_slots(&shown).len(), 1);
        let (docks, bars) = pin_surface_names(&shown, &shown);
        assert_eq!(docks, ["side"]);
        assert!(
            bars.is_empty(),
            "a Bar without `applications` keeps no pins"
        );
    }

    #[test]
    fn systray_state_keeps_bar_precedence_and_supports_dock_only_profiles() {
        let mixed: config::Config = toml::from_str(
            r#"
version = 6
[[surface]]
type = "dock"
name = "dock-first"
right = ["systray"]
[[surface]]
type = "bar"
name = "bar-second"
right = ["systray"]
"#,
        )
        .unwrap();
        let mixed = mixed.effective_surfaces().unwrap();
        assert_eq!(systray_state_owner(&mixed).unwrap().0, "bar-second");

        let dock_only: config::Config = toml::from_str(
            r#"
version = 6
[[surface]]
type = "dock"
name = "dock-only"
right = ["systray"]
"#,
        )
        .unwrap();
        let dock_only = dock_only.effective_surfaces().unwrap();
        assert_eq!(systray_state_owner(&dock_only).unwrap().0, "dock-only");
    }

    #[test]
    fn a_systray_asleep_owns_the_state_only_when_none_is_awake() {
        let asleep_first: config::Config = toml::from_str(
            r#"
version = 6
[[surface]]
type = "bar"
name = "bar-asleep"
right = [{ type = "systray", enabled = false }]
[[surface]]
type = "bar"
name = "bar-awake"
right = ["systray"]
"#,
        )
        .unwrap();
        let asleep_first = asleep_first.effective_surfaces().unwrap();
        assert_eq!(systray_state_owner(&asleep_first).unwrap().0, "bar-awake");

        let only_asleep: config::Config = toml::from_str(
            r#"
version = 6
[[surface]]
type = "bar"
name = "bar-asleep"
right = [{ type = "systray", enabled = false }]
"#,
        )
        .unwrap();
        let only_asleep = only_asleep.effective_surfaces().unwrap();
        assert_eq!(systray_state_owner(&only_asleep).unwrap().0, "bar-asleep");
    }

    /// A surface in standby is never declared to the host, so it has no window, reserves
    /// nothing and the host's presence fallback (computed over what it is given) cannot pick it.
    #[test]
    fn a_surface_in_standby_is_not_declared_to_the_host() {
        let cfg: config::Config = toml::from_str(
            r#"
version = 12
[[surface]]
type = "bar"
name = "bar-away"
monitor = "edid:LEN:68C7:UTP03B6C"
enabled = false
right = ["systray"]
[[surface]]
type = "dock"
name = "dock-main"
right = ["systray"]
"#,
        )
        .unwrap();
        let surfaces = cfg.effective_surfaces().unwrap();
        assert_eq!(surfaces.len(), 2, "the standby surface stays declared");
        let shown = shown_surfaces(&surfaces);
        let names: Vec<&str> = shown.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["dock-main"]);
        let declared: serde_json::Value =
            serde_json::from_str(&host_surfaces_json(&shown)).unwrap();
        let declared: Vec<&str> = declared
            .as_array()
            .unwrap()
            .iter()
            .map(|surface| surface["name"].as_str().unwrap())
            .collect();
        assert_eq!(declared, ["dock-main"]);
        // The Systray of a Bar in standby is asleep: the awake one of the Dock owns the state.
        assert_eq!(systray_state_owner(&surfaces).unwrap().0, "dock-main");
    }

    /// A file where every surface is in standby (Settings refuses it) still shows them all,
    /// so that Settings stays reachable.
    #[test]
    fn every_surface_in_standby_shows_them_all() {
        let cfg: config::Config = toml::from_str(
            r#"
version = 12
[[surface]]
type = "bar"
name = "main"
enabled = false
[[surface]]
type = "dock"
name = "dock-main"
enabled = false
"#,
        )
        .unwrap();
        let surfaces = cfg.effective_surfaces().unwrap();
        assert_eq!(shown_surfaces(&surfaces).len(), 2);
        assert!(shown_surfaces(&[]).is_empty());
    }
}
