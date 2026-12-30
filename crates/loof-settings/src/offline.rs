//! Test no-core mode: `LOOF_SETTINGS_GPUI_OFFLINE=1` gives the shell a demonstration snapshot
//! (the registry compiled into the binary, a sample configuration) as if the core had sent it. It
//! serves the captures and the interface tests without a core; saving remains
//! impossible (the link is not joined). Never active without the variable.

use gpui::{App, WindowHandle};
use serde_json::{Value, json};

use crate::app::Shell;
use loof_ipc::update::{Attempt, Available, Channel, LastState, LastUpdate, Phase, UpdateStatus};

use crate::client::{Notice, Snapshot};

/// The shell runs without a core (the captures, the interface tests): nothing may be asked of it,
/// and what a view would read from the machine (the wallpaper file) is a demonstration value.
pub fn is_offline() -> bool {
    std::env::var_os("LOOF_SETTINGS_GPUI_OFFLINE").is_some()
}

/// The nominal capture (`LOOF_SETTINGS_GPUI_OFFLINE_LINK=connected`, in the demonstration only): the
/// core is held as joined, whatever the client reports.
pub fn link_held() -> bool {
    is_offline() && std::env::var("LOOF_SETTINGS_GPUI_OFFLINE_LINK").as_deref() == Ok("connected")
}

/// The demonstration snapshot.
pub fn demo_snapshot() -> Snapshot {
    let mut snapshot = base_snapshot();
    // Enough to fill the Library: Themes, Effects, installed Modules and their usage.
    crate::library::demo::enrich(&mut snapshot);
    snapshot
}

fn base_snapshot() -> Snapshot {
    Snapshot {
        revision: "offline-demo".to_owned(),
        config: demo_config(),
        registry: loof_registry::Registry.to_json(),
        appearance: demo_appearance(),
        monitors: demo_monitors(),
        effects: crate::effects::demo::snapshot(),
        modules: json!({}),
        config_load: Default::default(),
    }
}

/// Two screens, like the core's `monitor_choices`: the synthetic "primary" entry, then the real
/// screens with their virtual desktop rectangle (enough to draw the Overview card).
fn demo_monitors() -> Value {
    json!([
        { "target": "primary", "label": "Primary display", "primary": true, "connected": true },
        { "target": "edid-primary", "label": "Studio display · DISPLAY1 · primary",
          "device": "DISPLAY1", "primary": true, "connected": true,
          "bounds": { "x": 0, "y": 0, "width": 2560, "height": 1440 } },
        { "target": "edid-side", "label": "Side display · DISPLAY2",
          "device": "DISPLAY2", "primary": false, "connected": true,
          "bounds": { "x": 2560, "y": 360, "width": 1920, "height": 1080 } }
    ])
}

/// A Theme document the demonstration takes as its active Theme:
/// `LOOF_SETTINGS_GPUI_OFFLINE_THEME=<document.json>` (`{ "id", "name", "values" }`, for instance
/// `crates/loof-core/tests/fixtures/bundled-themes/daylight.json`, which a test of the core keeps
/// equal to the shipped preset). It serves the captures of Settings under another Theme than the
/// default one. Read once; an unreadable document is reported and ignored.
pub struct OfflineTheme {
    pub id: String,
    pub name: String,
    pub values: loof_settings_model::Values,
}

/// The Theme of `LOOF_SETTINGS_GPUI_OFFLINE_THEME`, in the demonstration only.
pub fn offline_theme() -> Option<&'static OfflineTheme> {
    static THEME: std::sync::OnceLock<Option<OfflineTheme>> = std::sync::OnceLock::new();
    THEME
        .get_or_init(|| {
            std::env::var_os("LOOF_SETTINGS_GPUI_OFFLINE")?;
            let path = std::env::var_os("LOOF_SETTINGS_GPUI_OFFLINE_THEME")?;
            let read = std::fs::read_to_string(&path)
                .map_err(|error| error.to_string())
                .and_then(|body| {
                    serde_json::from_str::<Value>(&body).map_err(|error| error.to_string())
                })
                .and_then(|document| {
                    let text = |key: &str| document[key].as_str().map(str::to_owned);
                    Ok(OfflineTheme {
                        id: text("id").ok_or("no `id`")?,
                        name: text("name").ok_or("no `name`")?,
                        values: serde_json::from_value(document["values"].clone())
                            .map_err(|error| error.to_string())?,
                    })
                });
            read.map_err(|error| {
                eprintln!(
                    "[settings] offline Theme {} ignored: {error}",
                    std::path::Path::new(&path).display()
                )
            })
            .ok()
        })
        .as_ref()
}

/// A minimal Theme library: an active base Theme, an inactive layer. With `LOOF_SETTINGS_GPUI_OFFLINE_THEME`, that Theme is
/// the active one, Gloof next to it.
fn demo_appearance() -> Value {
    if let Some(theme) = offline_theme() {
        let values = json!(theme.values);
        return json!({
            "available": true,
            "revision": "offline-demo",
            "values": values,
            "material_support": demo_material_support(),
            "library": {
                "active_theme": theme.id,
                "active_layers": [],
                "themes": [
                    { "id": theme.id, "name": theme.name, "kind": "base", "revision": "offline-demo",
                      "values": values },
                    { "id": "gloof", "name": "Gloof", "kind": "base", "revision": "offline-demo",
                      "values": {} },
                    { "id": "wide-dock", "name": "Wide dock", "kind": "layer", "revision": "offline-demo",
                      "values": {} }
                ],
                "stack": [{ "kind": "base", "id": theme.id, "name": theme.name, "values": values }],
                "composed_values": values
            }
        });
    }
    json!({
        "available": true,
        "revision": "offline-demo",
        "values": {},
        "material_support": demo_material_support(),
        "library": {
            "active_theme": "gloof",
            "active_layers": [],
            "themes": [
                { "id": "gloof", "name": "Gloof", "kind": "base", "revision": "offline-demo",
                  "values": {} },
                { "id": "wide-dock", "name": "Wide dock", "kind": "layer", "revision": "offline-demo",
                  "values": {} }
            ],
            "stack": [{ "kind": "base", "id": "gloof", "name": "Gloof", "values": {} }],
            "composed_values": {}
        }
    })
}

/// The materials verdict: compatible, except the `materials-blocked` demonstration
/// (`LOOF_SETTINGS_GPUI_SHELL_DEMO`), which plays a machine under build 28000.
pub(crate) fn demo_material_support() -> Value {
    let blocked = std::env::var("LOOF_SETTINGS_GPUI_SHELL_DEMO")
        .is_ok_and(|demo| demo.starts_with("materials-blocked"));
    let build = if blocked { 26_100 } else { 28_020 };
    let custom_blur = if blocked {
        json!({ "status": "incompatible", "reason": "Blur and Glass need Windows build 28000 (26H1). This PC has build 26100, so this theme uses Windows Blur instead." })
    } else {
        json!({ "status": "compatible" })
    };
    json!({
        "windows_build": build,
        "transparency_effects": true,
        "wallpaper": { "status": "compatible" },
        "custom_blur": custom_blur
    })
}

/// The `[launcher]` table of the demonstration: none by default (the Launcher is off), and the
/// one each `carve-options-launcher-…` scenario starts from (`LOOF_SETTINGS_GPUI_SHELL_DEMO`).
fn demo_launcher() -> Option<Value> {
    let demo = std::env::var("LOOF_SETTINGS_GPUI_SHELL_DEMO").ok()?;
    match demo.strip_prefix("carve-options-").unwrap_or(&demo) {
        "launcher-empty"
        | "launcher-listening"
        | "launcher-hint"
        | "launcher-unsupported"
        | "launcher-unchecked"
        | "launcher-refused" => Some(json!({ "enabled": true })),
        "launcher-set" => Some(json!({
            "enabled": true, "shortcut": "Ctrl+Alt+Space", "presentation": "fullscreen", "width": 640
        })),
        "launcher-error" => Some(json!({ "enabled": true, "shortcut": "Ctrl+Alt+K" })),
        _ => None,
    }
}

fn demo_config() -> Value {
    let mut config = json!({
        "hide_taskbar": false,
        "fullscreen_saving": "economy",
        "defaults": {
            "bar": { "reserved": 44 },
            "dock": { "edge": "bottom", "thickness": 60, "auto_hide_delay": 400 },
            "modules": {}
        },
        "surface": [
            { "type": "bar", "name": "top", "edge": "top" },
            { "type": "dock", "name": "main-dock", "edge": "bottom" },
            { "type": "dock", "name": "side-dock", "edge": "left" },
            { "type": "bar", "name": "side-bar", "edge": "top", "monitor": "edid-side" }
        ]
    });
    if let Some(launcher) = demo_launcher() {
        config["launcher"] = launcher;
    }
    config
}

/// The release notes of the update demos: the real ones of 0.1.0-alpha.8, so that a capture shows
/// what a user reads. `updates-long` uses the longer ones of 0.1.0-alpha.6.
const DEMO_NOTES: &str = include_str!("../../../packaging/release-notes/0.1.0-alpha.8.md");
const DEMO_LONG_NOTES: &str = include_str!("../../../packaging/release-notes/0.1.0-alpha.6.md");
/// The notes on offer in the update demos: those of the reviewed mockup, as 0.1.0-alpha.9
/// would bring them to 0.1.0-alpha.8.
const DEMO_OFFERED_NOTES: &str = "# gloof 0.1.0-alpha.9

What changed since 0.1.0-alpha.8. From this version on, gloof updates itself.

## gloof updates itself

- **Settings has an Updates page**, under System. It shows your version, the update on offer with what changed, and *Update and restart*.
- gloof looks for a new version a few minutes after it starts, then every 6 hours. When one is ready, a small download icon appears at the end of your first bar.
- **If a new version doesn't start correctly, gloof goes back to yours.** It keeps the version you run and your settings aside, installs the new one, then waits for it to start correctly.

## Overview

- The *Layouts* card gives way to an *Updates* card: your version, and the update on offer.
";
/// Every construct of the subset once (`updates-rich`).
const DEMO_RICH_NOTES: &str = "# gloof 0.1.0-alpha.9

A paragraph with **bold**, *italic*, `code`, an escaped \\* star and a
[link to the guide](https://gloof.app/guide) wrapped over two lines.

## Lists

- A bullet that is long enough to wrap onto a second line so that the
  continuation lines are shown joined, with a [second link](https://gloof.app/changelog) in it.
  - A nested bullet
  - Another one with `gloof.toml`
- The last bullet

1. First step
2. Second step, which also wraps a little further than the width of the box to prove
   that it keeps the number column
10. Tenth step

### Configuration

```toml
[dock]
thickness = 56   # a code block keeps its spaces and clips what is too long to fit in the box
```

#### Not a subset heading
> Not a quote either
";

/// The update status of an update demo, as the core would give it. Times are relative
/// to now so that the page tells "2 min ago".
fn demo_update(name: &str) -> Option<UpdateStatus> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64);
    const HOUR: u64 = 3_600_000;
    let notes = match name {
        "updates-long" | "updates-long-open" => DEMO_LONG_NOTES,
        "updates-rich" | "updates-rich-open" => DEMO_RICH_NOTES,
        _ => DEMO_OFFERED_NOTES,
    };
    let release = |rollbacks: u32| Available {
        version: "0.1.0-alpha.9".to_owned(),
        notes_markdown: notes.to_owned(),
        size_bytes: 44_400_000,
        rollbacks,
        needs_explicit_choice: rollbacks >= 2,
        manual_download: false,
    };
    let entry = |id: &str, state: LastState, versions: (&str, &str), ago: u64| LastUpdate {
        transaction_id: id.to_owned(),
        state,
        source_version: versions.0.to_owned(),
        target_version: versions.1.to_owned(),
        reason: None,
        unproven: false,
        updated_unix_ms: now - ago,
        acknowledged: true,
        log_tail: Vec::new(),
        repair: false,
    };
    let guardian_log = |id: &str| -> Vec<String> {
        [
            format!("[guardian] transaction {id}: swap to 0.1.0-alpha.9"),
            "[guardian] 0.1.0-alpha.9 started (pid 18204)".to_owned(),
            "[guardian] waiting for the health proof (120 s)".to_owned(),
            "[guardian] no health proof: the core did not answer".to_owned(),
            "[guardian] rolling back to 0.1.0-alpha.8 with its data".to_owned(),
            "[guardian] 0.1.0-alpha.8 restored".to_owned(),
        ]
        .into()
    };
    let rolled_back = |id: &str, ago: u64| LastUpdate {
        reason: Some("no health proof within 120 s".to_owned()),
        log_tail: guardian_log(id),
        acknowledged: false,
        ..entry(
            id,
            LastState::RolledBack,
            ("0.1.0-alpha.8", "0.1.0-alpha.9"),
            ago,
        )
    };
    // The updates that brought the running release.
    let earlier = vec![
        entry(
            "7f1a",
            LastState::Committed,
            ("0.1.0-alpha.7", "0.1.0-alpha.8"),
            26 * HOUR,
        ),
        entry(
            "61c0",
            LastState::Committed,
            ("0.1.0-alpha.6", "0.1.0-alpha.7"),
            8 * 24 * HOUR,
        ),
    ];
    let with = |first: Vec<LastUpdate>| first.into_iter().chain(earlier.clone()).collect();
    let status = |available: Option<Available>, history: Vec<LastUpdate>| UpdateStatus {
        current_version: "0.1.0-alpha.8".to_owned(),
        blocked: None,
        phase: Phase::Idle,
        channel_latest: available.is_none().then(|| "0.1.0-alpha.8".to_owned()),
        available,
        checked_unix_ms: Some(now - 2 * 60_000),
        history,
        channel: Some(Channel::Beta),
        // Before 1.0 the stable channel has no release: Settings lists it with "No release yet".
        empty_channels: vec![Channel::Stable],
        auto_check: true,
        installed_notes_markdown: DEMO_NOTES.to_owned(),
    };
    let offered = || status(Some(release(0)), earlier.clone());
    Some(match name {
        // Rolled back twice: the explicit choice (`updates`), its confirmation, its Details.
        "updates" | "updates-confirm" | "updates-diagnostic" | "updates-twice" => status(
            Some(release(2)),
            with(vec![
                rolled_back("7f3c", HOUR / 2),
                rolled_back("5d21", 5 * HOUR),
            ]),
        ),
        "updates-rolled-back" | "overview-update-rolled-back" => {
            status(Some(release(1)), with(vec![rolled_back("7f3c", HOUR / 2)]))
        }
        "updates-available" | "updates-long" | "updates-long-open" | "updates-rich"
        | "updates-rich-open" | "overview-update" | "update-dot" | "update-dot-page"
        | "home-update" => offered(),
        // Signed by another publisher: the setup is downloaded by hand.
        "updates-manual" => status(
            Some(Available {
                manual_download: true,
                ..release(0)
            }),
            earlier.clone(),
        ),
        "updates-downloading" | "overview-update-downloading" => UpdateStatus {
            phase: Phase::Downloading { percent: 40 },
            ..offered()
        },
        "updates-preparing" => UpdateStatus {
            phase: Phase::Preparing,
            ..offered()
        },
        "updates-restarting" => UpdateStatus {
            phase: Phase::Restarting,
            ..offered()
        },
        "updates-failed" => UpdateStatus {
            phase: Phase::Failed {
                message: "The connection dropped during the download".to_owned(),
                attempt: Attempt::Update,
            },
            ..offered()
        },
        "updates-stopped" => status(
            Some(release(0)),
            with(vec![LastUpdate {
                reason: Some("The new package isn't signed by the publisher of yours".to_owned()),
                log_tail: vec![
                    "[guardian] transaction 6b02: checking the package of 0.1.0-alpha.9".to_owned(),
                    "[guardian] signature: publisher mismatch".to_owned(),
                    "[guardian] aborted before the swap: 0.1.0-alpha.8 untouched".to_owned(),
                ],
                ..entry(
                    "6b02",
                    LastState::Aborted,
                    ("0.1.0-alpha.8", "0.1.0-alpha.9"),
                    HOUR,
                )
            }]),
        ),
        "updates-current"
        | "updates-themes"
        | "updates-themes-folded"
        | "updates-themes-answered"
        | "updates-themes-all"
        | "updates-themes-back"
        | "updates-current-open"
        | "updates-channel-open"
        | "overview-update-current"
        | "home"
        | "home-many"
        | "home-offscreen"
        | "home-down" => status(None, earlier.clone()),
        "updates-checking" => UpdateStatus {
            phase: Phase::Checking,
            ..status(None, earlier.clone())
        },
        "updates-never" => UpdateStatus {
            checked_unix_ms: None,
            channel_latest: None,
            auto_check: false,
            ..status(None, earlier.clone())
        },
        "updates-check-failed" => UpdateStatus {
            phase: Phase::Failed {
                message: "gloof.app didn't answer".to_owned(),
                attempt: Attempt::Check,
            },
            checked_unix_ms: Some(now - 3 * HOUR),
            ..status(None, earlier.clone())
        },
        // Moved to a more stable channel that has nothing newer yet: the note under Channel.
        "updates-channel-beta" => UpdateStatus {
            channel: Some(Channel::Beta),
            channel_latest: Some("0.1.0-alpha.3".to_owned()),
            ..status(None, earlier.clone())
        },
        "updates-blocked" => UpdateStatus {
            blocked: Some(
                "Development build: only an installed release updates itself.".to_owned(),
            ),
            checked_unix_ms: None,
            channel: None,
            channel_latest: None,
            ..status(None, Vec::new())
        },
        _ => return None,
    })
}

/// Puts the shell in an update demo (see [`apply_demo`]). Whether `name` is one.
fn apply_update_demo(shell: &mut Shell, name: &str, cx: &mut gpui::Context<Shell>) -> bool {
    use loof_settings_model::route::{Element, Route};
    let Some(status) = demo_update(name) else {
        return false;
    };
    shell.conn.update = Some(status);
    shell.sync_update_dot(cx);
    if (name.starts_with("updates") || name == "update-dot-page") && shell.dev.is_none() {
        shell.navigate(Route::new(Element::Updates), cx);
    }
    if name.starts_with("overview-update") && shell.dev.is_none() {
        shell.navigate(Route::new(Element::Overview), cx);
    }
    // Home: the core is joined (the update status and Start with Windows are known), whatever the
    // desktop does. `home-no-core` is the other state, below.
    if name == "home-many" {
        crate::home::demo_more_effects(4);
        crate::home::demo_more_cards(2, 12);
    }
    // Home with the second display gone (unplugged or turned off): the Status bar on it, and a Dock
    // of its own, are set apart under the map.
    if name == "home-offscreen" {
        let mut snapshot = demo_snapshot();
        snapshot.monitors = json!([
            { "target": "primary", "label": "Primary display", "primary": true, "connected": true },
            { "target": "edid-primary", "label": "Studio display · DISPLAY1 · primary",
              "device": "DISPLAY1", "primary": true, "connected": true,
              "bounds": { "x": 0, "y": 0, "width": 2560, "height": 1440 } }
        ]);
        if let Some(surfaces) = snapshot.config["surface"].as_array_mut() {
            surfaces.push(json!({ "type": "dock", "name": "side-screen-dock", "edge": "bottom", "monitor": "edid-side" }));
        }
        shell.apply_notice(Notice::Snapshot(Box::new(snapshot)), cx);
    }
    if name.starts_with("home") {
        shell.advanced.system.autostart = Some(loof_ipc::maintenance::AutostartStatus {
            enabled: true,
            ..Default::default()
        });
        if shell.dev.is_none() {
            shell.navigate(Route::new(Element::Overview), cx);
        }
    }
    // `Updates › Themes`: the library with four updates waiting, then the gestures of the scenario.
    crate::updates_themes_demo::apply(shell, name, cx);
    if name == "updates-long-open" || name == "updates-rich-open" {
        shell.updates.notes_expanded = true;
    }
    if name == "updates-current-open" {
        shell.updates.installed_open = true;
    }
    if name == "updates-channel-open" {
        shell.updates.channel_open = true;
    }
    if name == "updates-diagnostic" {
        shell.updates.details = Some("7f3c".to_owned());
    }
    if name == "updates-confirm" {
        shell.open_update_confirm("0.1.0-alpha.9".to_owned(), cx);
    }
    true
}

/// The build the core would report, chosen by `LOOF_SETTINGS_GPUI_BUILD`: `daily` (the
/// promoted installation), `dev` (a development build, uncommitted changes) or, by default, the
/// public release, which the existing demos keep showing.
fn demo_build(kind: Option<&str>) -> loof_ipc::settings::BuildInfo {
    use loof_ipc::settings::{BuildInfo, Provenance};
    let home = std::env::var("USERPROFILE").unwrap_or_else(|_| r"C:\Users\demo".to_owned());
    let local = format!(r"{home}\AppData\Local");
    match kind {
        Some("daily") => BuildInfo {
            provenance: Provenance::Daily,
            commit: "1a2b3c4d".to_owned(),
            built: "2026-10-20".to_owned(),
            exe: format!(r"{local}\gloof-daily\bin\gloof-core.exe"),
            ..Default::default()
        },
        Some("dev") => BuildInfo {
            provenance: Provenance::Development,
            commit: "1a2b3c4d".to_owned(),
            dirty: true,
            built: "2026-10-20".to_owned(),
            exe: r"D:\src\loof\feature-x\target\debug\gloof-core.exe".to_owned(),
            profile: "dev-test".to_owned(),
        },
        _ => BuildInfo {
            provenance: Provenance::Public,
            built: "2026-10-08".to_owned(),
            exe: format!(r"{local}\gloof\current\gloof-core.exe"),
            ..Default::default()
        },
    }
}

/// Loads the demonstration snapshot if `LOOF_SETTINGS_GPUI_OFFLINE` is set.
pub fn load_if_requested(handle: WindowHandle<Shell>, cx: &mut App) {
    if std::env::var_os("LOOF_SETTINGS_GPUI_OFFLINE").is_none() {
        return;
    }
    let _ = handle.update(cx, |shell, window, cx| {
        let demo = std::env::var("LOOF_SETTINGS_GPUI_SHELL_DEMO");
        shell.conn.build = demo_build(std::env::var("LOOF_SETTINGS_GPUI_BUILD").ok().as_deref());
        // A user with no core has no registry, no display, no update status and no version: nothing
        // of the demonstration's snapshot is adopted, and the link is down (`home-no-core`).
        if demo
            .as_deref()
            .is_ok_and(|demo| demo.starts_with("home-no-core"))
        {
            shell.conn.link = crate::model::Link::Disconnected("the core does not answer".into());
        } else {
            shell.conn.core_version = Some("0.1.0-alpha.8".to_owned());
            shell.apply_notice(Notice::Snapshot(Box::new(demo_snapshot())), cx);
            // The nominal state (`LOOF_SETTINGS_GPUI_OFFLINE_LINK=connected`): the core is joined, so
            // that no banner of the link is on the page. Nothing is asked of a core that is not there.
            if link_held() {
                shell.conn.link = crate::model::Link::Connected;
                // No `core_pid`: the page would ask the core what it knows (Start with Windows, the
                // repair), and none answers. What it would read is given here.
                shell.advanced.system.autostart = Some(loof_ipc::maintenance::AutostartStatus {
                    enabled: true,
                    ..Default::default()
                });
            }
            // What the cards of the Setups draw: the answers the core would give.
            crate::library::demo::adopt_setup_analyses(shell);
        }
        if let Ok(name) = demo {
            apply_demo(shell, &name, window, cx);
        }
        // `LOOF_SETTINGS_GPUI_ROW_WINDOW=<target id>` (`rw-cfg-…`, `rw-look-…`): the window of that
        // row opens on the page of the demonstration, pinned, once the page has settled; a capture
        // can then show the window of any real row.
        if let Ok(id) = std::env::var("LOOF_SETTINGS_GPUI_ROW_WINDOW") {
            cx.spawn(async move |shell, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(1_500))
                    .await;
                shell
                    .update(cx, |shell, cx| {
                        shell.row_window_follow(id.into());
                        cx.notify();
                    })
                    .ok();
            })
            .detach();
        }
    });
}

/// Puts the shell in a demonstration state, for the demonstration without a core
/// (`LOOF_SETTINGS_GPUI_SHELL_DEMO`): `edited` (a configuration value ↻ and a Theme one ◐ modified,
/// Home open), `changes` (same, changes panel open), `changes-live` (live only: Theme and an
/// Effect, panel open), `close` (same as `edited`, close dialog), `overview-edited` (Overview, with an added Dock, a
/// configuration value, a Theme one and an Effect modified), `overview-changes` (same, panel open),
/// `sidebar-collapsed` (same as `edited`, sidebar folded into a column of icons),
/// `adopted` and `restored` (toasts of the adoption of a core state), `advanced`,
/// `advanced-edited` and `advanced-error` (Advanced page, see below),
/// `advanced-about` (same, with the About part open; `LOOF_SETTINGS_GPUI_BUILD=daily|dev`
/// changes the reported build), `advanced-danger` (with `Reset and remove` open),
/// `advanced-folded` (every part folded), `advanced-perf`, `advanced-perf-result` and
/// `advanced-perf-confirm` (the Developer part with a made-up run of the performance recipe).
/// Carve, the compact mode of the window: `carve` (a Dock selected) and
/// `carve-edited` (same, a value modified: the one Save is on). Meant for the off-screen capture,
/// see `carve::demo`.
/// Navigation: `goto` (palette open) and `goto:<text>` (palette with this text).
/// Another build: `other-build` (the `edited` state with the banner of a window of another
/// build) and `other-build-restart` (the same, after `Restart Settings`: the recap sheet).
/// Reading of `gloof.toml`: `config-set-aside` (two values set aside), `config-fallback`
/// (complete fallback) and `config-read-only` (dev build on the default profile).
/// Update, on the Updates page, one state of the status block each: `updates-current`
/// (up to date; `updates-current-open`, installed notes unfolded), `updates-never` (never checked,
/// automatic check turned off), `updates-checking`, `updates-check-failed`, `updates-available`,
/// `updates-downloading`, `updates-preparing`, `updates-restarting`, `updates-failed`,
/// `updates-stopped` (stopped before the swap), `updates-rolled-back` (once), `updates` or
/// `updates-twice` (twice: *Apply anyway…*), `updates-confirm` (same, dialog open),
/// `updates-diagnostic` (same, History *Details* unfolded), `updates-channel-beta` (switch to a
/// more stable channel, its note), `updates-channel-open` (channel list open) and
/// `updates-blocked`, and `Themes` of the page: `updates-themes`, `updates-themes-folded`,
/// `updates-themes-answered`, `updates-themes-all`, `updates-themes-back` (see `updates_themes_demo`).
/// Overview card: `overview-update`,
/// `overview-update-current`, `overview-update-downloading`, `overview-update-rolled-back`. The
/// release notes: `updates-available` shows the real alpha.8 notes, `updates-long` and
/// `updates-long-open` those of alpha.6 folded then unfolded, `updates-rich` each construct of
/// the subset.
/// The update dot: `update-dot` (Home, dot on the Updates entry of the sidebar) and
/// `update-dot-page` (Updates page: the entry is the page, no more dot).
/// Home: `home` (the core joined, gloof up to date, the desktop up), `home-update` (a release on
/// offer), `home-down` (the desktop stopped: the banner) and `home-no-core` (no core: no registry,
/// no display, no update status; the rows say `Needs the core`), `home-no-core-down` (the same with
/// the desktop stopped: one banner only).
/// System: `advanced-windows-draft` (a draft on one line of the Windows part, which is open)
/// and `advanced-folded-draft` (the same draft, every part folded: the `warn` dot on the part).
/// The link: the demonstrations leave the core out of reach (a banner says so);
/// `LOOF_SETTINGS_GPUI_OFFLINE_LINK=connected` joins it, for the captures of the nominal state.
/// Without one of them, the demonstration has no update state.
fn apply_demo(
    shell: &mut Shell,
    name: &str,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<Shell>,
) {
    use loof_settings_model::route::{Element, Route};
    // Home reads the desktop from the system: the demonstration says what it is.
    crate::home::apply_demo(name);
    // The window of a row on fixture rows.
    if crate::carve::row_window::demo::apply(shell, name, cx) {
        return;
    }
    // Carve's Options face, then Carve, the compact mode.
    if crate::carve::options::demo::apply(shell, name, window, cx) {
        return;
    }
    if crate::carve::demo::apply(shell, name, window, cx) {
        return;
    }
    // The row board of Carve's Look face, then the face itself.
    if crate::carve::look::board::apply(shell, name, window, cx) {
        return;
    }
    if crate::carve::look::demo::apply(shell, name, window, cx) {
        return;
    }
    if apply_update_demo(shell, name, cx) {
        return;
    }
    // Advanced › Repair & recovery › Repair gloof.
    if shell.apply_repair_demo(name, cx) {
        return;
    }
    // Advanced › Troubleshooting › Activity log.
    if shell.apply_activity_demo(name, cx) {
        return;
    }
    // Advanced › Developer › Performance recipe.
    if shell.apply_perf_demo(name, cx) {
        return;
    }
    if crate::library::demo::apply(shell, name, window, cx) {
        return;
    }
    // The adoption of a core state that sets two draft sections aside: the
    // "Keep my changes" toast (`adopted`), then the toast that follows its click (`restored`).
    if matches!(name, "adopted" | "restored") {
        shell.edit_param("dock.defaults.thickness", "72", cx);
        shell.edit_param("palette.primary.500", "#3366ff", cx);
        let mut snapshot = demo_snapshot();
        snapshot.revision = "offline-demo-2".to_owned();
        shell.apply_notice(Notice::Snapshot(Box::new(snapshot)), cx);
        if name == "restored"
            && let Some(token) = shell.settings.dropped_drafts().map(|summary| summary.token)
        {
            shell.keep_dropped_changes(token, cx);
        }
        return;
    }
    if let Some(kind) = name.strip_prefix("config-") {
        let set_aside = vec![
            "surface[0].monitor (surface \"main\"): invalid type: integer `2`, expected a string"
                .to_owned(),
            "defaults.bar.thickness: invalid type: string \"big\", expected f32".to_owned(),
        ];
        let config_load = match kind {
            "set-aside" => Some(loof_ipc::settings::ConfigLoad {
                set_aside,
                ..Default::default()
            }),
            "fallback" => Some(loof_ipc::settings::ConfigLoad {
                fallback: Some(
                    "unreadable `version`: invalid type: string \"twelve\", expected u32".to_owned(),
                ),
                ..Default::default()
            }),
            "read-only" => Some(loof_ipc::settings::ConfigLoad {
                read_only: Some("gloof.toml is at schema v11 and this development build would write v12, which the installed gloof may not read".to_owned()),
                ..Default::default()
            }),
            _ => None,
        };
        if let Some(config_load) = config_load {
            let mut snapshot = demo_snapshot();
            snapshot.config_load = config_load;
            shell.apply_notice(Notice::Snapshot(Box::new(snapshot)), cx);
            return;
        }
    }
    let edited = matches!(
        name,
        "edited"
            | "changes"
            | "close"
            | "overview-edited"
            | "overview-changes"
            | "sidebar-collapsed"
            | "other-build"
            | "other-build-restart"
    );
    if edited {
        shell.edit_param("dock.defaults.thickness", "72", cx);
        shell.edit_param("palette.primary.500", "#3366ff", cx);
    }
    // The sidebar folded into a column of icons, on the `edited` state.
    if name == "sidebar-collapsed" {
        shell.set_sidebar_collapsed(true, cx);
    }
    if matches!(name, "overview-edited" | "overview-changes") {
        // A new Dock (dotted on the card) and an enabled Effect: three sections, two costs.
        shell.obj_add_instance(loof_settings_model::nav::ObjectKind::Dock, cx);
        shell.navigate(Route::new(Element::Overview), cx);
        shell.edit_effects(cx, |draft| {
            draft.set_effect_enabled("gloof-dock-app-response", true);
        });
    }
    if name == "tokens" {
        // A Theme whose palette is blue and whose radii are rounder: the Settings tokens
        // follow the composed values of the active Theme (`tokens`).
        let mut appearance = demo_appearance();
        appearance["library"]["composed_values"] = json!({
            "palette.primary.300": "#8fbdf5",
            "palette.primary.400": "#4f8fe8",
            "palette.primary.500": "#2f7de1",
            "palette.primary.600": "#1f5fbf",
            "palette.primary.700": "#17478f",
            "shape.radius": "14px",
        });
        let _ = shell.settings.adopt_appearance(&appearance, None);
        shell.changed(cx);
    }
    if name == "changes-live" {
        shell.edit_param("palette.primary.500", "#3366ff", cx);
        shell.edit_param("palette.plane.surface", "#101216", cx);
        shell.edit_effects(cx, |draft| {
            draft.set_effect_enabled("gloof-dock-app-response", true);
        });
    }
    // Advanced: `advanced` (nothing edited), `advanced-edited` (two settings modified: "modified
    // here" rows, in the Windows part), `advanced-error` (same and a validation problem
    // on the Performance field, as `settings.validate` would report it).
    if matches!(
        name,
        "advanced-edited" | "advanced-error" | "advanced-changes"
    ) {
        shell.edit_param("behavior.hide-taskbar", "true", cx);
        shell.edit_param("behavior.fullscreen-saving", "standby", cx);
    }
    if name == "advanced-error" {
        shell.show_demo_validation_issue(cx);
    }
    if matches!(name, "advanced-windows-draft" | "advanced-folded-draft") {
        shell.edit_param("behavior.hide-taskbar", "true", cx);
    }
    // A development page requested by `LOOF_SETTINGS_GPUI_PAGE` stays displayed.
    if shell.dev.is_none() {
        match name {
            "advanced" => shell.navigate(Route::new(Element::Advanced), cx),
            // The modified rows are in the Windows part: it is the one that opens.
            "advanced-edited" | "advanced-error" | "advanced-changes" => {
                shell.navigate(Route::new(Element::Advanced), cx);
                shell.pick_advanced_section("windows", None, cx);
            }
            // The About part open; the build is chosen by `LOOF_SETTINGS_GPUI_BUILD`. The
            // Reset and remove part, far from the first screen, open.
            "advanced-about" | "advanced-danger" => {
                let part = if name == "advanced-about" {
                    "about"
                } else {
                    "reset-and-remove"
                };
                shell.navigate(Route::new(Element::Advanced), cx);
                shell.pick_advanced_section(part, None, cx);
            }
            // Every part folded: what the page says of each (`advanced-folded`).
            "advanced-folded" | "advanced-folded-draft" => {
                shell.navigate(Route::new(Element::Advanced), cx);
                shell.advanced.parts.fold();
            }
            // The Third-party licenses page, on a component with a source link.
            "licenses" => {
                shell.navigate(Route::new(Element::Licenses), cx);
            }
            "advanced-windows-draft" => {
                shell.navigate(Route::new(Element::Advanced), cx);
                shell.pick_advanced_section("windows", None, cx);
            }
            // Developer mode active (without saving it), the Developer part open, and the UI kit
            // open in its own window.
            "advanced-developer" => {
                shell.navigate(Route::new(Element::Advanced), cx);
                shell.developer_mode = true;
                shell.pick_advanced_section("developer", None, cx);
                shell.open_ui_kit(cx);
            }
            "edited"
            | "changes"
            | "close"
            | "changes-live"
            | "sidebar-collapsed"
            | "home"
            | "home-down"
            | "home-offscreen"
            | "home-update"
            | "home-no-core"
            | "home-no-core-down"
            | "other-build"
            | "other-build-restart" => shell.navigate(Route::new(Element::Overview), cx),
            // The materials verdict is read where the material is chosen: Carve's Glass.
            "materials-blocked" | "materials" => {
                crate::carve::look::demo::apply(shell, "carve-look-glass", window, cx);
            }
            _ => {}
        }
    }
    if matches!(
        name,
        "changes" | "advanced-changes" | "changes-live" | "overview-changes"
    ) {
        shell.toggle_changes(window, cx);
    }
    if name == "close" {
        shell.open_close_prompt(cx);
    }
    // A Settings of another build asked for this window while it held the `edited` changes:
    // the banner (`other-build`), then the recap sheet its `Restart Settings` opens
    // (`other-build-restart`). The demonstration never starts anything when it ends.
    if matches!(name, "other-build" | "other-build-restart") {
        shell.other_build = Some(crate::instance::OtherBuild {
            exe: Some(std::path::PathBuf::from(
                r"C:\Users\demo\AppData\Local\gloof\bin\gloof-settings.exe",
            )),
            request: crate::launch::Request::default(),
        });
        if name == "other-build-restart" {
            shell.restart_settings(window, cx);
            crate::instance::set_relaunch(None);
        }
    }
    crate::navbar::apply_demo(shell, name, window, cx);
}

#[cfg(test)]
mod tests {
    use loof_settings_model::{SettingsModel, Snapshot as ModelSnapshot};

    use super::*;

    #[test]
    fn the_demo_builds_cover_the_three_provenances() {
        use loof_settings_model::about::card_line;
        assert_eq!(card_line(&demo_build(None)), None);
        assert_eq!(
            card_line(&demo_build(Some("daily"))).as_deref(),
            Some("Daily install \u{b7} 1a2b3c4d")
        );
        assert_eq!(
            card_line(&demo_build(Some("dev"))).as_deref(),
            Some("Development build \u{b7} 1a2b3c4d (uncommitted changes)")
        );
    }

    #[test]
    fn the_demo_snapshot_is_adopted_by_the_model() {
        let demo = demo_snapshot();
        let mut model = SettingsModel::new();
        model
            .adopt_snapshot(&ModelSnapshot {
                revision: demo.revision,
                config: demo.config,
                registry: demo.registry,
                appearance: demo.appearance,
                effects: demo.effects,
            })
            .expect("the demo snapshot is valid");
        assert!(!model.registry().params().is_empty());
        assert!(!model.has_pending_changes());
        // The kinds page demonstration finds its settings in place.
        assert_eq!(model.param_value("dock.defaults.thickness").unwrap(), "60");
        assert_eq!(model.param_value("behavior.hide-taskbar").unwrap(), "false");
    }
}
