//! WebSocket server core → surfaces (topology B).
//!
//! Listens on `127.0.0.1:0` (ephemeral port, never exposed to the network → no firewall prompt),
//! protected by a **token** required in the query string (`?token=…`). Each surface opens **its
//! own** connection; a **thread per connection** owns its `WebSocket`: it reads with a short
//! **read timeout** and, between two reads, **drains the write queue** fed by the [`Publisher`] (a
//! sync `WebSocket` cannot be shared between concurrent reads/writes — this model avoids it without
//! an async runtime).
//!
//! The application protocol is **unchanged** ([`loof_ipc`]): only the transport differs from v1.

use std::collections::HashMap;
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use loof_ipc::{PROTOCOL_VERSION, SurfaceId, ToCore, ToUi};
use serde_json::json;
use tungstenite::Message;
use tungstenite::handshake::server::{Request, Response};
use tungstenite::protocol::WebSocketConfig;

use crate::publisher::{Outbox, Publisher};
use crate::session_health::SessionHealth;
use crate::{dock, notifications, settings, systray};

/// How long the writer of a connection may sleep with nothing to write. It checks
/// the active generation, the Hello and the saturation each time it wakes: a message, a saturation
/// and the end of the read wake it through its outbox, a new generation through
/// [`SessionHealth::on_new_generation`]; only the Hello still to come has a deadline. A connection
/// past its Hello therefore sleeps until something happens (it looked every 500 ms).
fn writer_sleep(awaiting_hello: bool, connected_for: Duration) -> Option<Duration> {
    awaiting_hello.then(|| {
        HELLO_TIMEOUT
            .saturating_sub(connected_for)
            .max(Duration::from_millis(1))
    })
}

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(3);
const HELLO_TIMEOUT: Duration = Duration::from_secs(3);
const WRITE_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_CONNECTIONS: usize = 16;
// A `.gloof-effect` archive is capped at 1 MiB before base64 encoding. Keep the transport bound
// narrow while leaving room for that encoding and the Settings command envelope.
const MAX_INCOMING_MESSAGE_BYTES: usize = 2 * 1024 * 1024;
const MAX_CLOSE_DETAIL_CHARS: usize = 256;

#[derive(Debug)]
struct ConnectionEnd {
    kind: &'static str,
    detail: Option<String>,
}

impl ConnectionEnd {
    fn plain(kind: &'static str) -> Self {
        Self { kind, detail: None }
    }

    fn error(kind: &'static str, error: &tungstenite::Error) -> Self {
        Self {
            kind,
            detail: Some(bounded_close_detail(&error.to_string())),
        }
    }
}

fn bounded_close_detail(value: &str) -> String {
    value.chars().take(MAX_CLOSE_DETAIL_CHARS).collect()
}
/// Bound of what a connection may have written and not yet sent. A message larger than this can never
/// be sent: the connection closes on it. The Settings snapshot (registry, configuration, Themes,
/// Effects, Modules) already outgrew 512 KiB on a real configuration, so the bound
/// leaves it a wide margin. A default snapshot passed 1 MiB with the icon treatment of every object
/// and module: the bound doubled to keep its eightfold margin.
const MAX_WRITE_BUFFER_BYTES: usize = 16 * 1024 * 1024;

struct ConnectionPermit(Arc<AtomicUsize>);

impl Drop for ConnectionPermit {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

fn try_acquire_connection(active: &Arc<AtomicUsize>) -> Option<ConnectionPermit> {
    active
        .fetch_update(Ordering::AcqRel, Ordering::Acquire, |count| {
            (count < MAX_CONNECTIONS).then_some(count + 1)
        })
        .ok()
        .map(|_| ConnectionPermit(active.clone()))
}

#[derive(Debug, Default, PartialEq, Eq)]
enum ConnectionPhase {
    #[default]
    AwaitHello,
    Ready(SurfaceRole),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceRole {
    Bar,
    Dock,
    Popup,
    Settings,
}

impl SurfaceRole {
    fn allows_topic(self, topic: &str) -> bool {
        match self {
            Self::Bar => matches!(
                topic,
                "cpu"
                    | "ram"
                    | "disk"
                    | "net"
                    | "bat"
                    | "vol"
                    | "systray"
                    | "notifications"
                    | "windows"
                    // The Bar Modules, subscribed only while a Bar declares them.
                    | "media"
                    | "windows_update"
                    | "privacy"
                    | "language"
                    | "mic"
                    | "gpu"
                    | "bluetooth"
                    | "brightness"
                    | "weather"
                    // The timer of the Date & time Module, while a Bar declares it.
                    | "datetime"
            ),
            // The Modules a Dock shares with the Bar, subscribed only while it declares
            // them.
            Self::Dock => matches!(
                topic,
                "windows" | "attention" | "systray" | "vol" | "media" | "weather"
            ),
            // `launcher`: the open/close order of the keyboard Launcher, for the host's
            // popup connection only. `shell`: the exit of the surfaces before the host stops, for
            // the same connection.
            Self::Popup => matches!(
                topic,
                "notifications" | "systray" | "launcher" | loof_ipc::shell::TOPIC
            ),
            // Settings may render live, read-only illustrations of the first-party resource
            // Modules. Keep this allow-list intentionally narrower than the shell surfaces: no
            // window, notification, battery, or systray state crosses the internal connection.
            Self::Settings => matches!(topic, "cpu" | "ram" | "disk" | "net" | "vol"),
        }
    }

    fn allows_method(self, method: &str) -> bool {
        use loof_ipc::dock::method as dock;
        use loof_ipc::launcher::method as launcher;
        use loof_ipc::notifications::method as notifications;
        use loof_ipc::settings::method as settings;
        use loof_ipc::system::method as system;
        use loof_ipc::systray::method as systray;
        use loof_ipc::update::method as update;

        // Settings looks for the place of a Weather Module; the Bar has no use for it.
        if matches!(
            method,
            loof_ipc::weather::SEARCH | loof_ipc::weather::LOCATE
        ) {
            return self == Self::Settings;
        }
        // The commands of the Bar Modules and of their Flyouts, which ask through the
        // link of their surface: `module.<type>.<name>` for a type of the namespace only, and on
        // a Dock for a Module a Dock hosts.
        if let Some((module, _)) = loof_ipc::bar_modules::parse_module_command(method) {
            return match self {
                Self::Bar => true,
                Self::Dock => matches!(
                    module,
                    loof_ipc::module_detail::DetailModule::Media
                        | loof_ipc::module_detail::DetailModule::Weather
                ),
                Self::Popup | Self::Settings => false,
            };
        }
        // Pick: Settings turns it on and off, asks for outlines and for the entry sweep; the
        // shell tells what is under the pointer, what was clicked and what was dropped.
        match method {
            loof_ipc::pick::method::START
            | loof_ipc::pick::method::END
            | loof_ipc::pick::method::SHOW
            | loof_ipc::pick::method::SWEEP
            | loof_ipc::pick::method::QUIET
            | loof_ipc::pick::method::FOCUS
            | loof_ipc::pick::method::WALKED
            | loof_ipc::pick::method::VEIL
            | loof_ipc::pick::method::RELEASE
            | loof_ipc::pick::method::SAMPLE
            | loof_ipc::pick::method::LAYER => return self == Self::Settings,
            // The sample is the Popup connection's: it alone holds the popups and the Launcher.
            loof_ipc::pick::method::SAMPLED => return self == Self::Popup,
            loof_ipc::pick::method::HOVER
            | loof_ipc::pick::method::SELECT
            | loof_ipc::pick::method::DROP
            | loof_ipc::pick::method::PLACED
            | loof_ipc::pick::method::EDGE_PLACED
            | loof_ipc::pick::method::WALK
            | loof_ipc::pick::method::CANCEL => {
                return matches!(self, Self::Bar | Self::Dock | Self::Popup);
            }
            _ => {}
        }
        match self {
            Self::Bar => matches!(
                method,
                system::START_MENU
                    | system::OPEN_SETTINGS
                    | system::QUICK_SETTINGS
                    | system::VOLUME_UP
                    | system::VOLUME_DOWN
                    | system::TASK_MANAGER
                    | system::STORAGE_SETTINGS
                    | system::BATTERY_SETTINGS
                    // The module Flyouts of the Bar: their details, their bottom actions
                    // and the controls of the Volume Flyout.
                    | system::MODULE_DETAIL
                    | system::NETWORK_SETTINGS
                    | system::AVAILABLE_NETWORKS
                    | system::SOUND_SETTINGS
                    | system::VOLUME_MIXER
                    | system::OPEN_DRIVE
                    | system::SET_VOLUME
                    | system::SET_MUTE
                    | system::SET_OUTPUT
                    // The date and time module, `click = "tool"`.
                    | system::DATETIME_SETTINGS
                    | systray::ACTIVATE
                    | systray::REORDER
                    | systray::PINS
                    | dock::MINIMIZE
                    | dock::FOCUS
                    | dock::MAXIMIZE
                    | dock::CLOSE
                    // A pinned application without a window launches on a click.
                    // Pinning goes through the Popup link, as for every menu command.
                    | dock::LAUNCH
                    // Where its applications' icons are, for the windows to minimize into.
                    | dock::ICONS
                    // The Bar's update element; the offer itself is pushed to one Bar only.
                    | update::OFFER_DISMISS
                    | update::THEMES_DISMISS
                    // The Start button, when it opens the Launcher.
                    | launcher::TOGGLE
            ),
            // `system::OPEN_SETTINGS`: the Dock's context menu opens Settings on the Dock's own
            // page; the core validates the route and the action it carries.
            Self::Dock => matches!(
                method,
                system::START_MENU
                    | system::OPEN_SETTINGS
                    // The date and time module, `click = "tool"`.
                    | system::DATETIME_SETTINGS
                    // The Volume Module of a Dock and the Flyouts of its Modules.
                    | system::QUICK_SETTINGS
                    | system::VOLUME_UP
                    | system::VOLUME_DOWN
                    | system::MODULE_DETAIL
                    | system::SOUND_SETTINGS
                    | system::VOLUME_MIXER
                    | system::SET_VOLUME
                    | system::SET_MUTE
                    | system::SET_OUTPUT
                    | dock::FOCUS
                    | dock::MINIMIZE
                    | dock::RESTORE
                    | dock::MAXIMIZE
                    | dock::CLOSE
                    | dock::LAUNCH
                    | dock::PREVIEW_SHOW
                    | dock::PREVIEW_MOVE
                    | dock::PREVIEW_HIDE
                    | dock::REORDER
                    | dock::PIN
                    | dock::GROUP
                    | dock::UNGROUP
                    | dock::RENAME
                    // The icon contrast of an application, from the Dock or its menus.
                    | dock::ICON_CONTRAST
                    | dock::PIN_PATH
                    | dock::FOLDER
                    | dock::FOLDER_OPEN
                    | dock::FOLDER_ICONS
                    // Where its applications' icons are, for the windows to minimize into.
                    | dock::ICONS
                    | systray::ACTIVATE
                    | systray::REORDER
                    | systray::PINS
                    // The Start button, when it opens the Launcher.
                    | launcher::TOGGLE
            ),
            // `system::OPEN_SETTINGS`: the shared popup hosts the context menus of every surface.
            Self::Popup => matches!(
                method,
                system::OPEN_SETTINGS
                    | system::LOCK
                    | system::SLEEP
                    | system::SIGN_OUT
                    | system::RESTART
                    | system::SHUTDOWN
                    | system::NOTIFICATIONS_SETTINGS
                    // The bottom action of the calendar Flyout, opened from a Bar or a Dock.
                    | system::DATETIME_SETTINGS
                    | systray::ACTIVATE
                    | systray::INFO
                    | systray::REORDER
                    | systray::PINS
                    | notifications::DISMISS
                    | notifications::CLEAR
                    | notifications::ACTIVATE
                    | dock::FOCUS
                    | dock::MINIMIZE
                    | dock::CLOSE
                    | dock::LAUNCH
                    | dock::PIN
                    | dock::GROUP
                    | dock::UNGROUP
                    | dock::RENAME
                    | dock::ICON_CONTRAST
                    | dock::JUMPLIST
                    | dock::JUMPLIST_EXEC
                    | dock::PIN_PATH
                    | dock::FOLDER
                    | dock::FOLDER_OPEN
                    | dock::FOLDER_ICONS
                    // "Hide until the next version" in the menu of the Bar's update element.
                    | update::OFFER_DISMISS
                    | update::THEMES_DISMISS
                    // The keyboard Launcher is a view of the host's popup.
                    | launcher::HOME
                    | launcher::QUERY
                    | launcher::ICONS
                    | launcher::ACTIVATE
                    | launcher::FAVORITE
                    // The host's surfaces are painted, then have played their exit.
                    | loof_ipc::shell::method::READY
                    | loof_ipc::shell::method::LEFT
            ),
            Self::Settings => matches!(
                method,
                settings::VALIDATE
                    | settings::SCRATCHPAD_TOGGLE
                    | settings::SCRATCHPAD_APPEND
                    | settings::APPLICATIONS_LIST
                    | settings::APPLICATIONS_ICONS
                    | settings::APPLICATIONS_PIN
                    | settings::APPLICATIONS_PIN_PATH
                    | settings::APPLICATIONS_PINNED
                    | settings::APPLICATIONS_UNPIN
                    | settings::APPLICATIONS_GROUP
                    | settings::APPLICATIONS_UNGROUP
                    | settings::APPLICATIONS_REORDER
                    | settings::APPLICATIONS_RENAME
                    | settings::SAVE
                    // Carve hidden with a draft: the dot on the notification-area icon.
                    | settings::CARVE_HIDDEN
                    // The activity log: a light batch of gestures, and its reading.
                    | settings::ACTIVITY_RECORD
                    | settings::ACTIVITY_READ
                    | settings::RELOAD
                    | settings::LAYOUT_DEFAULT
                    | settings::MONITORS
                    | settings::THEME_PREVIEW
                    | settings::THEME_PREVIEW_END
                    | settings::EFFECTS_PREVIEW
                    | settings::EFFECTS_PREVIEW_END
                    | settings::CONFIG_PREVIEW
                    | settings::CONFIG_PREVIEW_END
                    | settings::THEME_ACTIVATE
                    | settings::THEME_RESTORE
                    | settings::THEME_BRING_BACK
                    | settings::THEME_LAYER_TOGGLE
                    | settings::THEME_DUPLICATE
                    | settings::THEME_DELETE
                    | settings::THEME_EXPORT
                    | settings::THEME_IMPORT
                    | settings::EFFECT_INSPECT
                    | settings::EFFECT_EXPORT
                    | settings::EFFECT_DUPLICATE
                    // Setups: inspect, import, export and delete `.gloof-setup`
                    // archives; the core alone opens them.
                    | settings::SETUP_INSPECT
                    | settings::SETUP_IMPORT
                    | settings::SETUP_EXPORT
                    | settings::SETUP_DELETE
                    | settings::MODULE_IMPORT
                    | settings::MODULE_DELETE
                    | update::STATUS
                    | update::CHECK
                    | update::APPLY
                    | update::DISMISS
                    | update::SET_CHANNEL
                    | update::SET_AUTO_CHECK
                    // Start with Windows, the diagnostic bundle and Repair gloof.
                    | loof_ipc::maintenance::method::AUTOSTART
                    | loof_ipc::maintenance::method::AUTOSTART_SET
                    | loof_ipc::maintenance::method::DIAGNOSTICS_EXPORT
                    | loof_ipc::maintenance::method::REPAIR_DIAGNOSE
                    | loof_ipc::maintenance::method::REPAIR_START
                    | loof_ipc::maintenance::method::REPAIR_STATUS
                    // The crash of the previous core, on Home.
                    | loof_ipc::maintenance::method::CRASH
                    | loof_ipc::maintenance::method::CRASH_DISMISS
                    // The Launcher page: status, shortcut check, history.
                    | launcher::SETTINGS_STATUS
                    | launcher::SETTINGS_CHECK_SHORTCUT
                    | launcher::SETTINGS_HISTORY_CLEAR
                    // `Try it` on the Launcher's page opens it as the shortcut would.
                    | launcher::TOGGLE
            ),
        }
    }
}

/// What the connection handler needs to answer the handshake.
pub struct ServerConfig {
    /// Layout per surface name ("bar" → config value pushed as `ToUi::Config`). A save whose
    /// changes apply without a restart replaces the Modules of a surface.
    pub surfaces: RwLock<HashMap<SurfaceId, serde_json::Value>>,
    /// Server-owned role for each configured surface. It is never accepted from the renderer. A Save
    /// that changes the set of surfaces replaces the public ones before the host is relaunched
    /// ([`ServerConfig::replace_public_surfaces`]).
    pub roles: RwLock<HashMap<SurfaceId, SurfaceRole>>,
    /// Validated installed Effects, resolved after the composed Theme (no CSS
    /// file any more, `settings_state` carries the current Theme).
    pub effect_runtime: Option<Arc<crate::effects::EffectRuntime>>,
    /// Mutable configuration capability reachable only through the private Settings role.
    pub settings_state: Option<Arc<settings::SettingsState>>,
}

impl ServerConfig {
    /// The role of `surface`, if the core knows it.
    fn role_of(&self, surface: &SurfaceId) -> Option<SurfaceRole> {
        self.roles.read().ok()?.get(surface).copied()
    }

    /// The surfaces whose role is one of `wanted`.
    fn surfaces_of(&self, wanted: &[SurfaceRole]) -> Vec<SurfaceId> {
        self.roles
            .read()
            .map(|roles| {
                roles
                    .iter()
                    .filter(|(_, role)| wanted.contains(role))
                    .map(|(surface, _)| surface.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// A preview of Settings brings a surface the running shell has not: its connection is
    /// accepted from now on, with `layout` as its handshake declaration.
    pub fn add_surface(&self, surface: SurfaceId, layout: serde_json::Value, role: SurfaceRole) {
        if let Ok(mut roles) = self.roles.write() {
            roles.insert(surface.clone(), role);
        }
        if let Ok(mut surfaces) = self.surfaces.write() {
            surfaces.insert(surface, layout);
        }
    }

    /// The preview that brought `surface` ended: it is refused at its next `Hello`.
    pub fn withdraw_surface(&self, surface: &SurfaceId) {
        if let Ok(mut roles) = self.roles.write() {
            roles.remove(surface);
        }
        if let Ok(mut surfaces) = self.surfaces.write() {
            surfaces.remove(surface);
        }
    }

    /// The set of surfaces changed without a restart of the core: the Bars and Docks
    /// become `layouts`, each with its handshake declaration and role, before the host is relaunched
    /// with them. The popups and Settings stay. A surface that left is refused at its next `Hello`.
    pub fn replace_public_surfaces(
        &self,
        layouts: Vec<(SurfaceId, serde_json::Value, SurfaceRole)>,
    ) {
        let public = |role: &SurfaceRole| matches!(role, SurfaceRole::Bar | SurfaceRole::Dock);
        if let Ok(mut roles) = self.roles.write() {
            roles.retain(|_, role| !public(role));
            roles.extend(
                layouts
                    .iter()
                    .map(|(surface, _, role)| (surface.clone(), *role)),
            );
        }
        let kept = self.surfaces_of(&[SurfaceRole::Popup, SurfaceRole::Settings]);
        if let Ok(mut surfaces) = self.surfaces.write() {
            surfaces.retain(|surface, _| kept.contains(surface));
            surfaces.extend(
                layouts
                    .into_iter()
                    .map(|(surface, layout, _)| (surface, layout)),
            );
        }
    }
}

/// Starts the server (accept thread + one thread per connection). Returns `(port, token)` to pass
/// to the host, which hands them to its surfaces.
pub fn start_server(
    publisher: Arc<Publisher>,
    config: Arc<ServerConfig>,
    health: Arc<SessionHealth>,
) -> std::io::Result<(u16, String, String)> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    let token = generate_token()?;
    let settings_token = generate_token()?;
    if settings_token == token {
        return Err(std::io::Error::other(
            "secure token generator returned duplicate role credentials",
        ));
    }

    // A new generation wakes every writer: those of the previous host close at once.
    let woken = Arc::downgrade(&publisher);
    health.on_new_generation(move || {
        if let Some(publisher) = woken.upgrade() {
            publisher.wake_all_connections();
        }
    });
    let token_srv = token.clone();
    let settings_token_srv = settings_token.clone();
    std::thread::spawn(move || {
        crate::service_supervisor::describe_current_thread("loof-ws-accept");
        let next_id = AtomicU64::new(1);
        let active_connections = Arc::new(AtomicUsize::new(0));
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            let Some(permit) = try_acquire_connection(&active_connections) else {
                eprintln!("[loof-core] WS connection refused: limit of {MAX_CONNECTIONS} reached");
                continue;
            };
            let id = next_id.fetch_add(1, Ordering::Relaxed);
            let publisher = publisher.clone();
            let config = config.clone();
            let token = token_srv.clone();
            let settings_token = settings_token_srv.clone();
            let health = health.clone();
            std::thread::spawn(move || {
                crate::service_supervisor::describe_current_thread(&format!("loof-ws-{id}"));
                let _permit = permit;
                serve_connection(
                    stream,
                    id,
                    &publisher,
                    &config,
                    &token,
                    &settings_token,
                    &health,
                );
            });
        }
    });

    eprintln!("[loof-core] WS server on 127.0.0.1:{port}");
    Ok((port, token, settings_token))
}

/// Generate a 128-bit bearer token. Authentication must never fall back to predictable entropy.
fn generate_token() -> std::io::Result<String> {
    generate_token_with(|bytes| {
        getrandom::fill(bytes).map_err(|error| {
            std::io::Error::other(format!("secure token generation failed: {error}"))
        })
    })
}

fn generate_token_with(
    fill: impl FnOnce(&mut [u8]) -> std::io::Result<()>,
) -> std::io::Result<String> {
    let mut bytes = [0u8; 16];
    fill(&mut bytes)?;
    Ok(hex_token(bytes))
}

fn hex_token(bytes: [u8; 16]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Loop of a connection: handshake (token checked), then read + write drain until
/// closing.
// The callback's error type (`http::Response<Option<String>>`) is imposed by `accept_hdr` — it
// cannot be boxed, hence the lint exception.
#[allow(clippy::result_large_err)]
fn serve_connection(
    stream: TcpStream,
    id: u64,
    publisher: &Arc<Publisher>,
    config: &ServerConfig,
    token: &str,
    settings_token: &str,
    health: &Arc<SessionHealth>,
) {
    let _ = stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT));
    let _ = stream.set_write_timeout(Some(HANDSHAKE_TIMEOUT));
    // Handshake with token verification in the URI: the callback only returns `Ok` if the token
    // is valid → `accept_hdr` only yields `Ok(ws)` for an authorized connection (otherwise 401).
    let mut accepted_generation = None;
    let mut accepted_settings = false;
    let accepted = tungstenite::accept_hdr_with_config(
        stream,
        |req: &Request, resp: Response| {
            let generation = request_generation(req);
            if token_ok(req, settings_token) {
                accepted_settings = true;
                Ok(resp)
            } else if token_ok(req, token)
                && generation.is_some_and(|value| health.is_active(value))
            {
                accepted_generation = generation;
                Ok(resp)
            } else {
                let deny = tungstenite::http::Response::builder()
                    .status(401)
                    .body(Some("unauthorized".to_string()))
                    .unwrap();
                Err(deny)
            }
        },
        Some(websocket_config()),
    );
    let mut ws = match accepted {
        Ok(ws) => ws,
        Err(_) => return, // failed handshake or refused token
    };
    let generation = accepted_generation.unwrap_or_default();
    if !accepted_settings && generation == 0 {
        return;
    }

    // The read blocks without a timeout on a thread of the same scope; this thread writes, and
    // sleeps until a message to send or the next health check.
    // The handshake timeout no longer applies: a quiet connection (popups, without heartbeat)
    // must be able to wait indefinitely for its next message.
    let _ = ws.get_ref().set_read_timeout(None);
    let _ = ws.get_ref().set_write_timeout(Some(WRITE_TIMEOUT));
    let (Ok(writer_stream), Ok(shutdown_stream)) =
        (private_clone(ws.get_ref()), private_clone(ws.get_ref()))
    else {
        return;
    };
    let mut writer = tungstenite::WebSocket::from_raw_socket(
        writer_stream,
        tungstenite::protocol::Role::Server,
        Some(websocket_config()),
    );

    let outbox = Arc::new(Outbox::new());
    publisher.add_connection(id, outbox.clone());
    let phase = std::sync::Mutex::new(ConnectionPhase::AwaitHello);
    let read_end = std::sync::Mutex::new(None::<ConnectionEnd>);
    let connected_at = Instant::now();
    eprintln!("[loof-core] ws #{id} connected");

    let end = std::thread::scope(|scope| {
        let reader = scope.spawn(|| {
            let end = loop {
                match ws.read() {
                    Ok(Message::Text(t)) => {
                        let mut phase = phase.lock().unwrap();
                        if !handle_incoming(
                            t.as_str(),
                            id,
                            generation,
                            &mut phase,
                            publisher,
                            config,
                            health,
                        ) {
                            break ConnectionEnd::plain("incoming_rejected");
                        }
                    }
                    Ok(Message::Close(frame)) => {
                        let detail = frame.map(|frame| {
                            bounded_close_detail(&format!(
                                "code={} reason={}",
                                u16::from(frame.code),
                                frame.reason
                            ))
                        });
                        break ConnectionEnd {
                            kind: "peer_close",
                            detail,
                        };
                    }
                    Ok(_) => {} // ping/pong/binary: ignored
                    Err(tungstenite::Error::Io(error))
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) => {}
                    Err(error) => break ConnectionEnd::error("read_error", &error),
                }
            };
            *read_end.lock().unwrap() = Some(end);
            outbox.wake();
        });
        let end = 'connection: loop {
            if let Some(end) = read_end.lock().unwrap().take() {
                break end;
            }
            if !accepted_settings && !health.is_active(generation) {
                break ConnectionEnd::plain("generation_inactive");
            }
            if matches!(*phase.lock().unwrap(), ConnectionPhase::AwaitHello)
                && connected_at.elapsed() >= HELLO_TIMEOUT
            {
                eprintln!("[loof-core] ws #{id} closed: Hello timed out");
                break ConnectionEnd::plain("hello_timeout");
            }
            if !outbox.is_healthy() {
                eprintln!("[loof-core] ws #{id} closed: outbox full");
                break ConnectionEnd::plain("outbox_saturated");
            }
            // Drain the bounded mailbox. RPC responses are returned before coalesced state updates.
            while let Some(out) = outbox.try_take() {
                if let Err(error) = writer.send(Message::text(out)) {
                    break 'connection ConnectionEnd::error("write_error", &error);
                }
            }
            let awaiting_hello = matches!(*phase.lock().unwrap(), ConnectionPhase::AwaitHello);
            outbox.wait_at_most(writer_sleep(awaiting_hello, connected_at.elapsed()));
        };
        // Unblocks the read, then waits for it.
        let _ = shutdown_stream.shutdown(std::net::Shutdown::Both);
        let _ = reader.join();
        end
    });
    let phase = phase.into_inner().unwrap_or(ConnectionPhase::AwaitHello);

    // The Scratchpad exists only for Settings: its closing, even abrupt, closes it too.
    if matches!(phase, ConnectionPhase::Ready(SurfaceRole::Settings)) {
        close_what_settings_opened(publisher, config);
        // Carve's hidden draft is the connection's: the icon loses its dot with it.
        crate::control_tray::note_carve_hidden(false, None);
    }
    if matches!(phase, ConnectionPhase::Ready(SurfaceRole::Settings))
        && config
            .settings_state
            .as_ref()
            .is_some_and(|state| state.end_previews(id))
    {
        broadcast_typed_style(publisher, config, false);
    }
    // A Settings window that leaves takes its configuration preview with it.
    if matches!(phase, ConnectionPhase::Ready(SurfaceRole::Settings)) {
        show_modules(publisher, config, false);
    }
    let surface = publisher.surface_of(id);
    let connected_ms = connected_at.elapsed().as_millis();
    eprintln!(
        "[loof-core] ws #{id} closed: kind={}, surface={surface:?}, detail={:?}, duration={} ms",
        end.kind, end.detail, connected_ms
    );
    crate::diagnostics::record(
        "ws_connection_closed",
        json!({
            "connection_id": id,
            "generation": generation,
            "surface": surface,
            "kind": end.kind,
            "detail": end.detail,
            "connected_ms": connected_ms,
            "settings": accepted_settings,
        }),
    );
    publisher.remove_connection(id);
    health.disconnect(id);
    // Its icons no longer receive the windows that minimize.
    if let Some(surface) = &surface {
        dock::forget_icons(surface.as_str());
    }
}

fn websocket_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .write_buffer_size(0)
        .max_write_buffer_size(MAX_WRITE_BUFFER_BYTES)
        .max_message_size(Some(MAX_INCOMING_MESSAGE_BYTES))
        .max_frame_size(Some(MAX_INCOMING_MESSAGE_BYTES))
}

/// Handles an incoming message of a connection. `false` = close the connection.
fn handle_incoming(
    text: &str,
    conn_id: u64,
    generation: u64,
    phase: &mut ConnectionPhase,
    publisher: &Arc<Publisher>,
    config: &ServerConfig,
    health: &Arc<SessionHealth>,
) -> bool {
    // UI-host generations are strictly positive; zero is reserved for the independently
    // authenticated, on-demand Settings credential.
    let settings_credential = generation == 0;
    let message = match serde_json::from_str::<ToCore>(text) {
        Ok(message) => message,
        Err(error) => {
            eprintln!("[loof-core] ws #{conn_id} invalid message refused ({error})");
            return false;
        }
    };

    if matches!(phase, ConnectionPhase::AwaitHello) && !matches!(&message, ToCore::Hello { .. }) {
        eprintln!("[loof-core] ws #{conn_id} message received before Hello");
        return false;
    }

    match message {
        ToCore::Hello { protocol, surface } => {
            if matches!(phase, ConnectionPhase::Ready(_)) {
                eprintln!("[loof-core] ws #{conn_id} second Hello refused");
                return false;
            }
            eprintln!("[loof-core] ws #{conn_id} hello (surface={surface}, proto={protocol})");
            if protocol != PROTOCOL_VERSION {
                eprintln!(
                    "[loof-core] ws #{conn_id} incompatible protocol: received {protocol}, expected {PROTOCOL_VERSION}"
                );
                return false;
            }
            if !config
                .surfaces
                .read()
                .is_ok_and(|surfaces| surfaces.contains_key(&surface))
            {
                eprintln!("[loof-core] ws #{conn_id} unknown surface refused: {surface}");
                return false;
            }
            let Some(role) = config.role_of(&surface) else {
                eprintln!("[loof-core] ws #{conn_id} surface without a role refused: {surface}");
                return false;
            };
            if settings_credential != (role == SurfaceRole::Settings) {
                eprintln!("[loof-core] ws #{conn_id} role {role:?} refused for this native token");
                return false;
            }
            if !settings_credential && !health.connect(conn_id, generation, &surface) {
                eprintln!("[loof-core] ws #{conn_id} stale session generation");
                return false;
            }
            // Associates the connection with its surface → CSS live reload will be routed to it
            // (per surface).
            publisher.set_surface(conn_id, &surface);
            *phase = ConnectionPhase::Ready(role);
            publisher.send_to(
                conn_id,
                &ToUi::Welcome {
                    protocol: PROTOCOL_VERSION,
                },
            );
            if role == SurfaceRole::Popup {
                announce_fullscreen_saving(publisher, config, true);
                announce_customize_modifier(publisher, config, true);
                // A host relaunched while a preview brings surfaces opens them again.
                if let Some(state) = &config.settings_state {
                    for (_, spec) in state.seated_arrivals().iter() {
                        let open = loof_ipc::shell::ShellEvent::Open {
                            surface: spec.clone(),
                        };
                        tell_shell(publisher, &open);
                    }
                }
            }
            if role == SurfaceRole::Settings {
                // The shell readies the veil of `Select on desktop` while Settings is open.
                tell_editor(publisher, config, true);
                if let Some(state) = &config.settings_state {
                    match state.snapshot() {
                        Ok(snapshot) => publisher.send_to(conn_id, &snapshot),
                        Err(error) => {
                            eprintln!("[loof-core] Settings snapshot failed: {error}")
                        }
                    }
                }
                return true;
            }
            // Config **of this surface** (multi-surface is native: one connection = one surface).
            let layout = config
                .surfaces
                .read()
                .ok()
                .and_then(|surfaces| surfaces.get(&surface).cloned())
                .unwrap_or_else(|| json!({}));
            publisher.send_to(
                conn_id,
                &ToUi::Config {
                    surface: layout,
                    immediate: true,
                },
            );
            // Typed style of this surface, snapshot at the handshake.
            if let Some(style) = typed_style(config, &surface) {
                publisher.send_to(
                    conn_id,
                    &ToUi::Style {
                        style,
                        immediate: true,
                    },
                );
            }
            // The update on offer: only the target Bar gets it, `null` included.
            if role == SurfaceRole::Bar {
                crate::update::session::offer_at_handshake(conn_id, &surface);
            }
        }
        ToCore::Subscribe { topics } => {
            let ConnectionPhase::Ready(role) = phase else {
                unreachable!("pre-Hello traffic is rejected above")
            };
            if topics.iter().any(|topic| !role.allows_topic(topic)) {
                eprintln!("[loof-core] ws #{conn_id} out-of-role subscription refused");
                return false;
            }
            publisher.subscribe(conn_id, &topics);
            // The notifications polling stops without a subscriber: the replayed snapshot may be
            // old.
            if topics
                .iter()
                .any(|topic| topic == loof_ipc::notifications::TOPIC_NOTIFICATIONS)
            {
                crate::notifications::request_refresh();
            }
        }
        ToCore::Unsubscribe { topics } => {
            let ConnectionPhase::Ready(role) = phase else {
                unreachable!("pre-Hello traffic is rejected above")
            };
            if topics.iter().any(|topic| !role.allows_topic(topic)) {
                eprintln!("[loof-core] ws #{conn_id} out-of-role unsubscription refused");
                return false;
            }
            publisher.unsubscribe(conn_id, &topics);
        }
        ToCore::Heartbeat { .. } => {
            if !settings_credential {
                health.heartbeat(conn_id);
            }
        }
        ToCore::Command {
            id,
            method,
            params,
            target_surface,
        } => {
            let ConnectionPhase::Ready(role) = phase else {
                unreachable!("pre-Hello traffic is rejected above")
            };
            if !crate::candidate::owns_system_effects()
                && !crate::candidate::allows_command(&method)
            {
                publisher.send_to(
                    conn_id,
                    &ToUi::err(
                        id,
                        -32004,
                        format!("method refused in a candidate session: {method}"),
                    ),
                );
                return true;
            }
            if !role.allows_method(&method) {
                publisher.send_to(
                    conn_id,
                    &ToUi::err(
                        id,
                        -32003,
                        format!("method forbidden for {role:?}: {method}"),
                    ),
                );
                return true;
            }
            // A Launcher query answers from its own worker, where the latest wins.
            if crate::launcher::is_offloaded(&method) {
                crate::launcher::submit(publisher, conn_id, id, &params);
                return true;
            }
            // The slow Flyout commands answer from their own worker, not from this read thread.
            if crate::system_worker::is_offloaded(&method) {
                crate::system_worker::submit(publisher, conn_id, id, method, params);
                return true;
            }
            // Prefix routing: surface-independent global commands first, then dock commands.
            let outcome = if method == loof_ipc::shell::method::LEFT {
                // The supervision waits for it before stopping the host.
                crate::shell_lifecycle::acknowledge(&params);
                Ok(json!({}))
            } else if method == loof_ipc::shell::method::READY {
                // The supervision handles the taskbar, then lets the surfaces enter.
                crate::shell_lifecycle::note_ready(&params);
                Ok(json!({}))
            } else if method == loof_ipc::settings::method::THEME_PREVIEW {
                let outcome = config
                    .settings_state
                    .as_ref()
                    .ok_or_else(|| loof_ipc::RpcError {
                        code: -32000,
                        message: "Settings state unavailable".into(),
                    })
                    .and_then(|state| state.preview_theme_command(conn_id, &params));
                if outcome.is_ok() {
                    broadcast_typed_style(publisher, config, immediate_hint(&params));
                }
                outcome
            } else if method == loof_ipc::settings::method::THEME_PREVIEW_END {
                let ended = config
                    .settings_state
                    .as_ref()
                    .is_some_and(|state| state.end_theme_preview(conn_id));
                if ended {
                    broadcast_typed_style(publisher, config, immediate_hint(&params));
                }
                Ok(json!({ "status": "ended", "restored": ended }))
            } else if method == loof_ipc::settings::method::EFFECTS_PREVIEW {
                let outcome = config
                    .settings_state
                    .as_ref()
                    .ok_or_else(|| loof_ipc::RpcError {
                        code: -32000,
                        message: "Settings state unavailable".into(),
                    })
                    .and_then(|state| state.preview_effects_command(conn_id, &params));
                if outcome
                    .as_ref()
                    .is_ok_and(|result| result["status"] == "previewing")
                {
                    broadcast_typed_style(publisher, config, immediate_hint(&params));
                }
                outcome
            } else if method == loof_ipc::settings::method::EFFECTS_PREVIEW_END {
                let ended = config
                    .settings_state
                    .as_ref()
                    .is_some_and(|state| state.end_effects_preview(conn_id));
                if ended {
                    broadcast_typed_style(publisher, config, immediate_hint(&params));
                }
                Ok(json!({ "status": "ended", "restored": ended }))
            } else if method == loof_ipc::settings::method::CONFIG_PREVIEW {
                let outcome = config
                    .settings_state
                    .as_ref()
                    .ok_or_else(|| loof_ipc::RpcError {
                        code: -32000,
                        message: "Settings state unavailable".into(),
                    })
                    .and_then(|state| state.preview_config_command(conn_id, &params));
                if outcome.is_ok() {
                    show_modules(publisher, config, immediate_hint(&params));
                }
                outcome
            } else if method == loof_ipc::settings::method::CONFIG_PREVIEW_END {
                let ended = config
                    .settings_state
                    .as_ref()
                    .is_some_and(|state| state.end_config_preview(conn_id));
                if ended {
                    show_modules(publisher, config, immediate_hint(&params));
                }
                Ok(json!({ "status": "ended", "restored": ended }))
            } else if method == loof_ipc::settings::method::SCRATCHPAD_TOGGLE {
                publisher.broadcast_to_surface(
                    &SurfaceId::internal_popup(),
                    &ToUi::event(
                        loof_ipc::settings::SCRATCHPAD_TOPIC,
                        0,
                        json!({ "action": loof_ipc::settings::SCRATCHPAD_TOGGLE_ACTION }),
                    ),
                );
                Ok(json!({ "status": "sent" }))
            } else if method == loof_ipc::settings::method::ACTIVITY_RECORD
                || method == loof_ipc::settings::method::ACTIVITY_READ
            {
                // The core owns the file; the write is queued, nothing here touches the disk.
                crate::activity_log::handle_command(&method, &params)
            } else if method == loof_ipc::settings::method::CARVE_HIDDEN {
                loof_ipc::carve::Hidden::from_params(&params)
                    .map(|hidden| {
                        crate::control_tray::note_carve_hidden(hidden.hidden, hidden.color);
                        json!({ "status": "ok" })
                    })
                    .map_err(|message| loof_ipc::RpcError {
                        code: -32602,
                        message: format!("invalid carve.hidden params: {message}"),
                    })
            } else if let Some(event) = loof_ipc::pick::PickEvent::from_command(&method, &params) {
                relay_pick(publisher, config, event)
            } else if method == loof_ipc::settings::method::SCRATCHPAD_APPEND {
                scratchpad_append_event(&params).map(|event| {
                    publisher.broadcast_to_surface(&SurfaceId::internal_popup(), &event);
                    json!({ "status": "sent" })
                })
            } else if method == loof_ipc::system::method::OPEN_SETTINGS {
                // A running Settings gets the page as an event; see `system::open_settings`.
                crate::system::open_settings_command(&params, publisher)
            } else if method.starts_with("settings.applications.") {
                crate::installed_apps::handle_command(&method, &params)
            } else if method.starts_with("launcher.") || method.starts_with("settings.launcher.") {
                // Before the generic `settings.` branch: the Launcher's state is the core's, not a
                // configuration draft.
                crate::launcher::handle_command(&method, &params)
            } else if method.starts_with("settings.update.")
                || method == loof_ipc::update::method::OFFER_DISMISS
                || method == loof_ipc::update::method::THEMES_DISMISS
            {
                // Not a configuration write: no restyle to rebroadcast, and the service answers
                // and pushes on its own ([`crate::update::session`]). The Bar's dismissal of its
                // update element goes the same way.
                crate::update::session::handle_command(&method, &params)
            } else if method == loof_ipc::maintenance::method::DIAGNOSTICS_EXPORT {
                // Settings asks, the core writes the zip: no configuration write.
                crate::diagnostic_bundle::handle_command(&params)
            } else if method == loof_ipc::maintenance::method::CRASH
                || method == loof_ipc::maintenance::method::CRASH_DISMISS
            {
                // The crash the previous core's host wrote down: no configuration write.
                crate::crash_notice::handle_command(&method, &params)
            } else if method.starts_with("settings.system.repair.") {
                // Repair gloof: the update service diagnoses and hands over.
                crate::update::session::handle_repair_command(&method, &params)
            } else if method.starts_with("settings.system.autostart") {
                crate::autostart::handle_command(&method, &params)
            } else if method.starts_with("settings.") {
                let outcome = config
                    .settings_state
                    .as_ref()
                    .ok_or_else(|| loof_ipc::RpcError {
                        code: -32000,
                        message: "Settings state unavailable".into(),
                    })
                    .and_then(|state| state.handle_command(&method, &params));
                if method == loof_ipc::settings::method::SAVE && outcome.is_ok() {
                    show_modules(publisher, config, false);
                }
                // The core no longer has a file watcher to notice a Theme write and
                // push a restyle on its own — every `settings.*` command that can touch the Theme
                // (activation, layer toggle, save, duplicate, delete, import) republishes directly
                // here on success. Recomposing `Style` is cheap (in-memory maps, no I/O); a command
                // that didn't touch appearance just republishes the same values.
                if outcome.is_ok() {
                    broadcast_typed_style(publisher, config, false);
                    // A save may have answered a Theme update the Bar's element shows.
                    if crate::theme_update_notice::may_change_updates(&method) {
                        crate::update::session::refresh_offer();
                    }
                }
                outcome
            } else if method.starts_with("systray.") {
                systray::handle_command(&method, &params)
            } else if method.starts_with("notifications.") {
                // gloof's own notification opens Settings on its page.
                notifications::handle_command(&method, &params, |params| {
                    crate::system::open_settings_command(params, publisher)
                })
            } else if method.starts_with("system.") {
                crate::system::handle_command(&method, &params)
            } else {
                // Window targets are bound to the emitter's latest snapshot. Dock state mutations
                // additionally act on that Dock's own persisted state.
                match dock_command_surface(
                    publisher.surface_of(conn_id).as_ref(),
                    target_surface.as_ref(),
                    config,
                ) {
                    Ok(surface) => dock::handle_command(&method, &params, surface.as_str()),
                    Err(error) => Err(error),
                }
            };
            if let Err(e) = &outcome {
                eprintln!(
                    "[loof-core] ws #{conn_id} command '{method}' → {}",
                    e.message
                );
            }
            publisher.send_to(conn_id, &dock::command_response(id, outcome));
        }
    }
    true
}

/// The `scratchpad` event for `settings.scratchpad.append`: `{ text }` must be one
/// non-empty line of at most [`loof_ipc::settings::SCRATCHPAD_APPEND_MAX_BYTES`] bytes. The core
/// only relays: whether the Scratchpad is open is the host's to know, and it ignores the line when
/// it is closed.
fn scratchpad_append_event(params: &serde_json::Value) -> Result<ToUi, loof_ipc::RpcError> {
    let invalid = |message: &str| loof_ipc::RpcError {
        code: -32602,
        message: message.into(),
    };
    let text = params
        .get("text")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| invalid("`text` must be a string"))?;
    if text.trim().is_empty() {
        return Err(invalid("`text` is empty"));
    }
    if text.len() > loof_ipc::settings::SCRATCHPAD_APPEND_MAX_BYTES {
        return Err(invalid("`text` is too long"));
    }
    if text.chars().any(char::is_control) {
        return Err(invalid(
            "`text` must be one line without control characters",
        ));
    }
    Ok(ToUi::event(
        loof_ipc::settings::SCRATCHPAD_TOPIC,
        0,
        json!({
            "action": loof_ipc::settings::SCRATCHPAD_APPEND_ACTION,
            "text": text,
        }),
    ))
}

/// The `immediate` hint of a preview command: `true` only for a live edit that Settings sent
/// through its debounce; absent or not a boolean reads `false` (the host may animate).
fn immediate_hint(params: &serde_json::Value) -> bool {
    params
        .get("immediate")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

/// Brings the Modules each surface shows to what it must show: the Settings preview of the
/// configuration while one is open, otherwise the running configuration, which a save of
/// live options alone advances. Only a surface whose Modules change gets a new declaration,
/// and rebuilds them from it as at the handshake. Its geometry goes with it: the window follows the
/// preview, the band it reserves (`reservation`) the running configuration. A save
/// that asks for a restart left the running configuration as is: nothing moves. `immediate` is the
/// hint carried by the message (a live edit applies at once).
fn show_modules(publisher: &Publisher, config: &ServerConfig, immediate: bool) {
    let Some(state) = config.settings_state.as_ref() else {
        return;
    };
    let Some(running) = state.running_surfaces() else {
        return;
    };
    // What the preview brings opens first, and what it no longer brings closes.
    seat_arrivals(publisher, config, state);
    let preview = state.config_preview_surfaces();
    let put_away = state.config_preview_put_away();
    let shown: Vec<(SurfaceId, serde_json::Value)> = running
        .into_iter()
        .map(|(surface, running)| {
            let mut declaration = preview
                .as_ref()
                .and_then(|preview| preview.iter().find(|(previewed, _)| *previewed == surface))
                .map_or_else(|| running.clone(), |(_, previewed)| previewed.clone());
            // A preview moves the window at once. The band it reserves stays the running
            // configuration's, which a Save advances; the band the preview would reserve
            // goes beside it, and the host takes it once the gesture has settled.
            if let (Some(declaration), Some(reservation)) = (
                declaration.as_object_mut(),
                running.get(crate::config::RESERVATION_KEY),
            ) {
                // Only a band that differs from the running one: a preview of anything else
                // pushes nothing more to the surface.
                let previewed = declaration
                    .get(crate::config::RESERVATION_KEY)
                    .filter(|previewed| preview.is_some() && *previewed != reservation)
                    .cloned();
                if let Some(previewed) = previewed {
                    declaration
                        .insert(crate::config::RESERVATION_PREVIEW_KEY.to_owned(), previewed);
                }
                declaration.insert(
                    crate::config::RESERVATION_KEY.to_owned(),
                    reservation.clone(),
                );
            }
            // A surface the preview removes or puts in standby is put away meanwhile.
            if let Some(declaration) = declaration.as_object_mut() {
                if put_away.contains(&surface) {
                    declaration.insert(crate::config::PUT_AWAY_KEY.to_owned(), true.into());
                } else {
                    declaration.remove(crate::config::PUT_AWAY_KEY);
                }
            }
            (surface, declaration)
        })
        // A surface the preview brings follows it whole: its geometry and its band are its own.
        .chain(state.config_preview_arrivals().iter().map(|surface| {
            (
                surface.surface_id(),
                crate::config::surface_payload(surface),
            )
        }))
        .collect();
    // A Bar given an `applications` Module keeps pins before its Modules arrive.
    for (surface, declaration) in &shown {
        if config.role_of(surface) == Some(SurfaceRole::Bar) && lists_applications(declaration) {
            crate::dock::ensure_bar_pins(surface.as_str());
        }
    }
    let Ok(mut layouts) = config.surfaces.write() else {
        return;
    };
    for (surface, declaration) in shown {
        let Some(layout) = layouts
            .get_mut(&surface)
            .and_then(serde_json::Value::as_object_mut)
        else {
            continue;
        };
        let mut changed = false;
        // The zones, and what else the surface applies live: a Dock's auto-hide and handle, the
        // geometry and the band it reserves.
        for key in crate::config::LIVE_DECLARATION_KEYS {
            let Some(value) = declaration.get(key) else {
                continue;
            };
            if layout.get(key) != Some(value) {
                layout.insert(key.to_owned(), value.clone());
                changed = true;
            }
        }
        // The band a preview would reserve goes with the preview, and so does a surface it
        // puts away.
        for key in [
            crate::config::RESERVATION_PREVIEW_KEY,
            crate::config::PUT_AWAY_KEY,
        ] {
            match declaration.get(key) {
                Some(value) if layout.get(key) != Some(value) => {
                    layout.insert(key.to_owned(), value.clone());
                    changed = true;
                }
                None if layout.remove(key).is_some() => changed = true,
                _ => {}
            }
        }
        if changed {
            eprintln!("[loof-core] Modules and live options of {surface} shown without a restart");
            publisher.broadcast_to_surface(
                &surface,
                &ToUi::Config {
                    surface: serde_json::Value::Object(layout.clone()),
                    immediate,
                },
            );
        }
    }
    drop(layouts);
    // The windows each surface lists follow its new scope (`applications.windows`, ...).
    if let Some(scopes) = state.shown_window_scopes()
        && crate::dock::set_window_scopes(scopes)
    {
        crate::dock::republish();
    }
    if let Some(launcher) = state.shown_launcher() {
        crate::launcher::reconfigure(&launcher);
    }
    announce_fullscreen_saving(publisher, config, false);
    announce_customize_modifier(publisher, config, false);
}

/// Tells the host of the `fullscreen_saving` the shell shows: the host holds it, the surfaces
/// follow it. With `all`, whatever the host was last told, for one that has just connected, and
/// whose launch argument is that of the core's start.
fn announce_fullscreen_saving(publisher: &Publisher, config: &ServerConfig, all: bool) {
    let Some(mode) = config
        .settings_state
        .as_ref()
        .and_then(|state| state.fullscreen_saving_to_announce(all))
    else {
        return;
    };
    publisher.broadcast_to_surface(
        &SurfaceId::internal_popup(),
        &ToUi::event(
            loof_ipc::live_config::FULLSCREEN_SAVING_TOPIC,
            0,
            json!({ "mode": mode }),
        ),
    );
}

/// Tells the host, on its Popup connection, to open or close a surface of a preview.
fn tell_shell(publisher: &Publisher, event: &loof_ipc::shell::ShellEvent) {
    publisher.broadcast_to_surface(
        &SurfaceId::internal_popup(),
        &ToUi::event(
            loof_ipc::shell::TOPIC,
            0,
            serde_json::to_value(event).unwrap_or_default(),
        ),
    );
}

/// Brings the surfaces the host shows for a preview to those the preview in progress brings:
/// a Bar or a Dock the draft adds or takes out of standby gets its role
/// and its handshake declaration, then the host is told to open it; one the preview no longer
/// brings is closed and withdrawn. One a Save made real is only forgotten: the host relaunched for
/// the Save shows it. A new Dock comes without pinned applications, which are written at Save.
fn seat_arrivals(publisher: &Publisher, config: &ServerConfig, state: &settings::SettingsState) {
    use loof_ipc::shell::ShellEvent;
    let wanted = state.config_preview_arrivals();
    let running: Vec<String> = state
        .running_surface_configs()
        .map(|surfaces| crate::surface_set::shown_surfaces(&surfaces))
        .unwrap_or_default()
        .into_iter()
        .map(|surface| surface.name)
        .collect();
    let same = |a: &crate::config::SurfaceConfig, b: &crate::config::SurfaceConfig| {
        crate::surface_set::host_set(std::slice::from_ref(a))
            == crate::surface_set::host_set(std::slice::from_ref(b))
    };
    let mut seated = state.seated_arrivals();
    let mut kept = Vec::new();
    for (surface, spec) in seated.drain(..) {
        if wanted.iter().any(|wanted| same(wanted, &surface)) {
            kept.push((surface, spec));
        } else if !running.contains(&surface.name) {
            config.withdraw_surface(&surface.surface_id());
            tell_shell(
                publisher,
                &ShellEvent::Close {
                    name: surface.name.clone(),
                },
            );
        }
    }
    for surface in &wanted {
        if kept.iter().any(|(seated, _)| same(seated, surface)) {
            continue;
        }
        let layouts = crate::surface_layouts(
            std::slice::from_ref(surface),
            HashMap::new(),
            state.module_library(),
        );
        let Some((id, layout, role)) = layouts.into_iter().next() else {
            continue;
        };
        config.add_surface(id, layout, role);
        let spec = crate::host_surface(surface);
        tell_shell(
            publisher,
            &ShellEvent::Open {
                surface: spec.clone(),
            },
        );
        kept.push((surface.clone(), spec));
    }
    *seated = kept;
}

/// Tells the host of the `customize_modifier` the shell shows, as
/// [`announce_fullscreen_saving`] does for its own key.
fn announce_customize_modifier(publisher: &Publisher, config: &ServerConfig, all: bool) {
    let Some(modifier) = config
        .settings_state
        .as_ref()
        .and_then(|state| state.customize_modifier_to_announce(all))
    else {
        return;
    };
    publisher.broadcast_to_surface(
        &SurfaceId::internal_popup(),
        &ToUi::event(
            loof_ipc::live_config::CUSTOMIZE_MODIFIER_TOPIC,
            0,
            json!({ "modifier": modifier }),
        ),
    );
}

/// Does a surface declaration hold an `applications` Module?
fn lists_applications(declaration: &serde_json::Value) -> bool {
    ["start", "center", "end"]
        .iter()
        .filter_map(|zone| declaration.get(zone)?.as_array())
        .flatten()
        .any(|module| {
            module.get("type").and_then(serde_json::Value::as_str) == Some("applications")
        })
}

/// What a Settings connection that closes leaves on the desktop goes with it: the Scratchpad, the
/// clicks Pick took, the layer of the desktop (the places of an object being placed and
/// the footprints of the new objects of a draft that dies with the editor), Carve's quiet outline and
/// the sample a page held open.
fn close_what_settings_opened(publisher: &Publisher, config: &ServerConfig) {
    publisher.broadcast_to_surface(
        &SurfaceId::internal_popup(),
        &ToUi::event(
            loof_ipc::settings::SCRATCHPAD_TOPIC,
            0,
            json!({ "action": loof_ipc::settings::SCRATCHPAD_CLOSE_ACTION }),
        ),
    );
    // The events of Pick keep their order in the mailbox of a connection, so each one is
    // heard: the object brought out is let go, the quiet outline goes, the layer is emptied, then
    // Pick ends.
    use loof_ipc::pick::PickEvent;
    let empty_layer = PickEvent::Layer {
        name: String::new(),
        places: Vec::new(),
        drafts: Vec::new(),
        hot: None,
        under: None,
        accent: None,
        info: None,
        danger: None,
    };
    for event in [
        PickEvent::Editor { open: false },
        PickEvent::Focus {
            target: None,
            accent: None,
            also: Vec::new(),
            release: false,
            strip: false,
        },
        PickEvent::Sample {
            kind: None,
            width: None,
            release: false,
        },
        PickEvent::Quiet { visible: false },
        empty_layer,
        PickEvent::End,
    ] {
        let _ = relay_pick(publisher, config, Ok(event));
    }
}

/// The shell is told that the Settings connection opened or closed: its Popup connection
/// keeps the windows of the veil of `Select on desktop` ready while Settings is open.
fn tell_editor(publisher: &Publisher, config: &ServerConfig, open: bool) {
    let event = loof_ipc::pick::PickEvent::Editor { open };
    let message = ToUi::event(loof_ipc::pick::TOPIC_PICK, 0, event.to_payload());
    for surface in config.surfaces_of(&[SurfaceRole::Popup]) {
        publisher.broadcast_to_surface(&surface, &message);
    }
}

/// Pick: a command of Settings goes to every Bar, Dock and Popup connection, one of the
/// host goes to Settings. The core keeps no Pick state; a Settings that closes ends Pick.
fn relay_pick(
    publisher: &Publisher,
    config: &ServerConfig,
    event: Result<loof_ipc::pick::PickEvent, serde_json::Error>,
) -> Result<serde_json::Value, loof_ipc::RpcError> {
    let event = event.map_err(|error| loof_ipc::RpcError {
        code: -32602,
        message: format!("invalid pick params: {error}"),
    })?;
    let message = ToUi::event(loof_ipc::pick::TOPIC_PICK, 0, event.to_payload());
    if event.for_settings() {
        publisher.broadcast_to_surface(&SurfaceId::internal_settings(), &message);
    } else {
        for surface in
            config.surfaces_of(&[SurfaceRole::Dock, SurfaceRole::Bar, SurfaceRole::Popup])
        {
            publisher.broadcast_to_surface(&surface, &message);
        }
    }
    Ok(json!({ "status": "sent" }))
}

fn broadcast_typed_style(publisher: &Publisher, config: &ServerConfig, immediate: bool) {
    let surfaces = config.surfaces_of(&[SurfaceRole::Dock, SurfaceRole::Bar, SurfaceRole::Popup]);
    // One reading of the Theme and of the layers of the instances for every surface.
    let snapshot = config
        .settings_state
        .as_ref()
        .and_then(|state| state.style_snapshot());
    for surface in &surfaces {
        if let Some(style) = typed_style_in(config, snapshot.as_ref(), surface) {
            publisher.broadcast_to_surface(surface, &ToUi::Style { style, immediate });
        }
    }
}

/// Typed style of a Dock, a Bar or the popups (registry L3); no other surface receives one.
/// The composed Theme and the layer of the instance come from `SettingsState`:
/// no CSS file to read here any more.
fn typed_style(config: &ServerConfig, surface: &SurfaceId) -> Option<loof_style::Style> {
    let snapshot = config
        .settings_state
        .as_ref()
        .and_then(|state| state.style_snapshot());
    typed_style_in(config, snapshot.as_ref(), surface)
}

/// [`typed_style`] on a reading of the style sources that the caller keeps for several surfaces. The
/// composition itself is [`crate::style::composed_style`], which the Effects watcher calls too.
fn typed_style_in(
    config: &ServerConfig,
    snapshot: Option<&crate::style::StyleSnapshot>,
    surface: &SurfaceId,
) -> Option<loof_style::Style> {
    let slice = match config.role_of(surface).as_ref() {
        Some(SurfaceRole::Dock) => crate::style::Slice::Dock,
        Some(SurfaceRole::Bar) => crate::style::Slice::Bar,
        Some(SurfaceRole::Popup) => crate::style::Slice::Popup,
        _ => return None,
    };
    Some(crate::style::composed_style(
        slice,
        snapshot,
        config.effect_runtime.as_deref(),
        surface,
    ))
}

fn dock_command_surface(
    emitter: Option<&SurfaceId>,
    target: Option<&SurfaceId>,
    config: &ServerConfig,
) -> Result<SurfaceId, loof_ipc::RpcError> {
    match emitter {
        Some(emitter) if emitter.is_internal_popup() => match target {
            Some(target)
                if matches!(
                    config.role_of(target),
                    Some(SurfaceRole::Dock | SurfaceRole::Bar)
                ) =>
            {
                Ok(target.clone())
            }
            Some(target) => Err(loof_ipc::RpcError {
                code: -32602,
                message: format!("unknown popup target surface: {target}"),
            }),
            None => Err(loof_ipc::RpcError {
                code: -32602,
                message: "popup command without a target surface".into(),
            }),
        },
        Some(surface) => Ok(surface.clone()),
        None => Err(loof_ipc::RpcError {
            code: -32002,
            message: "command received before the handshake (unknown surface)".into(),
        }),
    }
}

/// A second handle on a connection, kept in this process. On Windows `TcpStream::try_clone` returns
/// an inheritable handle: a process launched meanwhile (the replacement core of `Restart gloof`, an
/// application) would keep the connection open after this core is gone, and a client that outlives
/// it, like Carve, would wait for answers on it instead of joining the new core.
fn private_clone(stream: &TcpStream) -> std::io::Result<TcpStream> {
    use std::os::windows::io::AsRawSocket;
    use windows::Win32::Foundation::{
        HANDLE, HANDLE_FLAG_INHERIT, HANDLE_FLAGS, SetHandleInformation,
    };
    let clone = stream.try_clone()?;
    // SAFETY: the handle is the socket `clone` owns, alive for the whole call.
    unsafe {
        SetHandleInformation(
            HANDLE(clone.as_raw_socket() as *mut std::ffi::c_void),
            HANDLE_FLAG_INHERIT.0,
            HANDLE_FLAGS(0),
        )
    }
    .map_err(std::io::Error::other)?;
    Ok(clone)
}

/// Is the expected token present in the query of the upgrade request?
fn token_ok(req: &Request, expected: &str) -> bool {
    req.uri()
        .query()
        .map(|q| {
            q.split('&').any(|kv| {
                let mut it = kv.splitn(2, '=');
                it.next() == Some("token") && it.next() == Some(expected)
            })
        })
        .unwrap_or(false)
}

fn request_generation(req: &Request) -> Option<u64> {
    req.uri().query()?.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key == "session").then_some(value)?.parse().ok()
    })
}

#[cfg(test)]
mod tests {
    /// Past its Hello, a connection's writer has no deadline (it woke every 500 ms); before,
    /// it wakes for the end of the Hello's time and never past it.
    #[test]
    fn only_a_hello_still_to_come_gives_the_writer_a_deadline() {
        use std::time::Duration;
        assert_eq!(super::writer_sleep(false, Duration::ZERO), None);
        assert_eq!(super::writer_sleep(false, Duration::from_secs(60)), None);
        assert_eq!(
            super::writer_sleep(true, Duration::from_millis(500)),
            Some(super::HELLO_TIMEOUT - Duration::from_millis(500))
        );
        assert_eq!(
            super::writer_sleep(true, Duration::from_secs(10)),
            Some(Duration::from_millis(1))
        );
    }

    /// A child launched while a connection is open does not keep it open once the core has
    /// let it go, so a client that outlives the core sees it close.
    #[test]
    fn a_child_process_does_not_keep_a_closed_connection_open() {
        use std::io::Read;
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (accepted, _) = listener.accept().unwrap();
        let clones = (
            super::private_clone(&accepted).unwrap(),
            super::private_clone(&accepted).unwrap(),
        );
        let mut child = std::process::Command::new("cmd")
            .args(["/c", "ping -n 4 127.0.0.1 >nul"])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .unwrap();
        drop((accepted, clones));
        client
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        let read = client.read(&mut [0_u8; 1]);
        let _ = child.kill();
        let _ = child.wait();
        assert!(
            !read
                .as_ref()
                .is_err_and(|error| error.kind() == std::io::ErrorKind::TimedOut),
            "the connection is still open: {read:?}"
        );
    }

    use super::*;

    fn test_layouts<const N: usize>(
        layouts: [(SurfaceId, serde_json::Value); N],
    ) -> RwLock<HashMap<SurfaceId, serde_json::Value>> {
        RwLock::new(HashMap::from(layouts))
    }

    /// A draft that only changes a live option shows on the surface before Save,
    /// and its save answers without a restart; what the Save applies by relaunching the host alone
    /// (the set of surfaces) shows nothing before it, and needs no restart either.
    #[test]
    fn a_live_module_option_reaches_the_running_dock_without_a_restart() {
        let dir = std::env::temp_dir().join(format!("loof-live-save-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut cfg: crate::config::Config = toml::from_str(
            r#"
            [[surface]]
            type = "dock"
            name = "dock-main"
            center = ["applications"]
            "#,
        )
        .unwrap();
        cfg.version = crate::config::CURRENT_CONFIG_VERSION;
        let running = cfg.effective_surfaces().unwrap();
        let dock = running[0].surface_id();
        let settings_state =
            Arc::new(settings::SettingsState::new_at(dir.join("gloof.toml"), cfg).unwrap());
        let settings_id = SurfaceId::internal_settings();
        let config = ServerConfig {
            surfaces: test_layouts([
                (settings_id.clone(), json!({ "type": "settings" })),
                (dock.clone(), crate::config::surface_payload(&running[0])),
                (SurfaceId::internal_popup(), json!({ "type": "popup" })),
            ]),
            roles: HashMap::from([
                (settings_id.clone(), SurfaceRole::Settings),
                (dock.clone(), SurfaceRole::Dock),
                (SurfaceId::internal_popup(), SurfaceRole::Popup),
            ])
            .into(),
            effect_runtime: None,
            settings_state: Some(settings_state),
        };
        let publisher = Arc::new(Publisher::new());
        let settings_outbox = test_connection(&publisher, 41);
        let dock_outbox = test_connection(&publisher, 42);
        let popup_outbox = test_connection(&publisher, 43);
        let health = Arc::new(SessionHealth::new([dock.clone()]));
        let hello = |surface: SurfaceId| {
            serde_json::to_string(&ToCore::Hello {
                protocol: PROTOCOL_VERSION,
                surface,
            })
            .unwrap()
        };
        let mut settings_phase = ConnectionPhase::AwaitHello;
        assert!(handle_incoming(
            &hello(settings_id),
            41,
            0,
            &mut settings_phase,
            &publisher,
            &config,
            &health,
        ));
        let mut dock_phase = ConnectionPhase::AwaitHello;
        let generation = health.begin_session();
        assert!(handle_incoming(
            &hello(dock.clone()),
            42,
            generation,
            &mut dock_phase,
            &publisher,
            &config,
            &health,
        ));
        let mut popup_phase = ConnectionPhase::AwaitHello;
        assert!(handle_incoming(
            &hello(SurfaceId::internal_popup()),
            43,
            generation,
            &mut popup_phase,
            &publisher,
            &config,
            &health,
        ));
        // A host that connects is told of the mode the shell shows, whatever it was last told.
        let saving_events = |outbox: &Outbox| -> Vec<serde_json::Value> {
            drain(outbox)
                .into_iter()
                .filter_map(
                    |message| match serde_json::from_str::<ToUi>(&message).ok()? {
                        ToUi::Event { topic, payload, .. }
                            if topic == loof_ipc::live_config::FULLSCREEN_SAVING_TOPIC =>
                        {
                            Some(payload["mode"].clone())
                        }
                        _ => None,
                    },
                )
                .collect()
        };
        assert_eq!(saving_events(&popup_outbox), [json!("economy")]);
        let (mut revision, mut document) = drain(&settings_outbox)
            .into_iter()
            .find_map(
                |message| match serde_json::from_str::<ToUi>(&message).ok()? {
                    ToUi::SettingsSnapshot {
                        revision, config, ..
                    } => Some((revision, config)),
                    _ => None,
                },
            )
            .expect("the Settings snapshot");
        let _ = drain(&dock_outbox);
        let pushed_with_hints = |outbox: &Outbox| -> Vec<(serde_json::Value, bool)> {
            drain(outbox)
                .into_iter()
                .filter_map(
                    |message| match serde_json::from_str::<ToUi>(&message).ok()? {
                        ToUi::Config { surface, immediate } => Some((surface, immediate)),
                        _ => None,
                    },
                )
                .collect()
        };
        let pushed_declarations = |outbox: &Outbox| -> Vec<serde_json::Value> {
            pushed_with_hints(outbox)
                .into_iter()
                .map(|(surface, _)| surface)
                .collect()
        };
        let mut call = |id: u64, method: &str, params: serde_json::Value| {
            let command = serde_json::to_string(&ToCore::Command {
                id,
                method: method.to_owned(),
                params,
                target_surface: None,
            })
            .unwrap();
            assert!(handle_incoming(
                &command,
                41,
                0,
                &mut settings_phase,
                &publisher,
                &config,
                &health,
            ));
            match serde_json::from_str(&settings_outbox.try_take().expect("a Response")).unwrap() {
                ToUi::Response {
                    result: Some(result),
                    error: None,
                    ..
                } => result,
                other => panic!("{method} failed: {other:?}"),
            }
        };
        let save = |document: &serde_json::Value, revision: &str| json!({ "config_changed": true, "expected_revision": revision, "config": document });
        let layout_of = |declaration: &serde_json::Value| {
            declaration["center"][0]["options"]["preview_layout"].clone()
        };
        use loof_ipc::settings::method::{CONFIG_PREVIEW, CONFIG_PREVIEW_END, SAVE};

        // The draft shows on the Dock before Save, and its end brings back what runs.
        document["surface"][0]["center"] =
            json!([{ "type": "applications", "preview_layout": "grid" }]);
        let previewed = call(1, CONFIG_PREVIEW, json!({ "config": document }));
        assert_eq!(previewed["status"], "previewing", "{previewed}");
        let pushed_hinted = pushed_with_hints(&dock_outbox);
        assert_eq!(pushed_hinted.len(), 1);
        assert!(!pushed_hinted[0].1, "no key: the host may animate");
        let pushed = [pushed_hinted[0].0.clone()];
        assert_eq!(layout_of(&pushed[0]), "grid");
        assert_eq!(
            pushed[0]["edge"], "bottom",
            "the rest of the declaration stays"
        );
        assert!(call(2, CONFIG_PREVIEW, json!({ "config": document }))["status"] == "previewing");
        assert!(
            pushed_declarations(&dock_outbox).is_empty(),
            "the same preview moves nothing"
        );
        let ended = call(3, CONFIG_PREVIEW_END, json!({}));
        assert_eq!(ended["restored"], true);
        let pushed = pushed_declarations(&dock_outbox);
        assert_eq!(pushed.len(), 1);
        assert!(
            layout_of(&pushed[0]).is_null(),
            "back to the running Modules"
        );

        // A live edit and its end carry the hint.
        let live = call(
            30,
            CONFIG_PREVIEW,
            json!({ "config": document, "immediate": true }),
        );
        assert_eq!(live["status"], "previewing", "{live}");
        let pushed = pushed_with_hints(&dock_outbox);
        assert_eq!(pushed.len(), 1);
        assert!(pushed[0].1, "a live edit is immediate");
        call(31, CONFIG_PREVIEW_END, json!({ "immediate": true }));
        let pushed = pushed_with_hints(&dock_outbox);
        assert_eq!(pushed.len(), 1);
        assert!(pushed[0].1, "the end of a live edit is immediate");

        // A save of live options alone answers without a restart; the Dock, which already
        // shows the draft, gets nothing more, and neither does the end of the preview.
        call(4, CONFIG_PREVIEW, json!({ "config": document }));
        let _ = pushed_declarations(&dock_outbox);
        let saved = call(5, SAVE, save(&document, &revision));
        assert_eq!(saved["status"], "saved", "{saved}");
        assert_eq!(saved["restart_required"], false);
        assert!(pushed_declarations(&dock_outbox).is_empty());
        call(6, CONFIG_PREVIEW_END, json!({}));
        assert!(pushed_declarations(&dock_outbox).is_empty());
        revision = saved["revision"].as_str().unwrap().to_owned();

        // The auto-hide of a Dock and the fullscreen saving show before Save, then stay.
        let hiding_of = |declaration: &serde_json::Value| declaration["auto_hide_delay"].clone();
        assert_eq!(
            drain(&dock_outbox).len(),
            0,
            "nothing pending before the next draft"
        );
        document["surface"][0]["auto_hide"] = json!(true);
        document["surface"][0]["auto_hide_delay"] = json!(1500);
        document["surface"][0]["collapsed_hint"] = json!("none");
        document["fullscreen_saving"] = json!("standby");
        let previewed = call(10, CONFIG_PREVIEW, json!({ "config": document }));
        assert_eq!(previewed["status"], "previewing", "{previewed}");
        assert_eq!(previewed["partial"], false, "all of it is live");
        let pushed = pushed_declarations(&dock_outbox);
        assert_eq!(pushed.len(), 1);
        assert_eq!(pushed[0]["auto_hide"], true);
        assert_eq!(hiding_of(&pushed[0]), 1500);
        assert_eq!(pushed[0]["collapsed_hint"], "none");
        assert_eq!(saving_events(&popup_outbox), [json!("standby")]);
        call(11, CONFIG_PREVIEW, json!({ "config": document }));
        assert!(pushed_declarations(&dock_outbox).is_empty());
        assert!(
            saving_events(&popup_outbox).is_empty(),
            "the same mode is not told twice"
        );
        call(12, CONFIG_PREVIEW_END, json!({}));
        let pushed = pushed_declarations(&dock_outbox);
        assert_eq!(pushed.len(), 1);
        assert_eq!(pushed[0]["auto_hide"], false, "back to the running Dock");
        assert_eq!(hiding_of(&pushed[0]), 800);
        assert_eq!(saving_events(&popup_outbox), [json!("economy")]);
        call(13, CONFIG_PREVIEW, json!({ "config": document }));
        let _ = (
            pushed_declarations(&dock_outbox),
            saving_events(&popup_outbox),
        );
        let saved = call(14, SAVE, save(&document, &revision));
        assert_eq!(saved["status"], "saved", "{saved}");
        assert_eq!(saved["restart_required"], false);
        assert!(pushed_declarations(&dock_outbox).is_empty());
        assert!(saving_events(&popup_outbox).is_empty());
        call(15, CONFIG_PREVIEW_END, json!({}));
        assert!(pushed_declarations(&dock_outbox).is_empty());
        assert!(saving_events(&popup_outbox).is_empty());
        revision = saved["revision"].as_str().unwrap().to_owned();

        // `hide_taskbar` applies at Save, never at a preview, and needs no restart.
        assert!(!crate::taskbar::wanted());
        document["hide_taskbar"] = json!(true);
        let previewed = call(16, CONFIG_PREVIEW, json!({ "config": document }));
        assert_eq!(previewed["partial"], false, "{previewed}");
        assert!(
            !crate::taskbar::wanted(),
            "a draft never hides the user's taskbar"
        );
        call(17, CONFIG_PREVIEW_END, json!({}));
        let saved = call(18, SAVE, save(&document, &revision));
        assert_eq!(saved["status"], "saved", "{saved}");
        assert_eq!(saved["restart_required"], false);
        assert!(
            crate::taskbar::wanted(),
            "Save asks for the taskbar to be hidden"
        );
        revision = saved["revision"].as_str().unwrap().to_owned();
        document["hide_taskbar"] = json!(false);
        let saved = call(19, SAVE, save(&document, &revision));
        assert_eq!(saved["restart_required"], false);
        assert!(!crate::taskbar::wanted(), "and to give it back");
        revision = saved["revision"].as_str().unwrap().to_owned();

        // The geometry of the Dock shows at once, the band it reserves waits for Save.
        let running_band = json!({
            "edge": "bottom", "thickness": 110.0, "reserved": 64.0, "reserves_space": false,
        });
        let moved_band = json!({
            "edge": "left", "thickness": 72.0, "reserved": 80.0, "reserves_space": true,
        });
        let geometry_of = |declaration: &serde_json::Value| {
            json!({
                "edge": declaration["edge"],
                "thickness": declaration["thickness"],
                "reserved": declaration["reserved"],
                "reserves_space": declaration["reserves_space"],
            })
        };
        assert!(pushed_declarations(&dock_outbox).is_empty());
        document["surface"][0]["edge"] = json!("left");
        document["surface"][0]["thickness"] = json!(72);
        document["surface"][0]["reserved"] = json!(80);
        document["surface"][0]["reserves_space"] = json!(true);
        // An auto-hiding Dock reserves nothing: the Dock stops hiding to reserve its band.
        document["surface"][0]["auto_hide"] = json!(false);
        let previewed = call(20, CONFIG_PREVIEW, json!({ "config": document }));
        assert_eq!(
            previewed["partial"], false,
            "the geometry is live: {previewed}"
        );
        let pushed = pushed_declarations(&dock_outbox);
        assert_eq!(pushed.len(), 1);
        assert_eq!(
            geometry_of(&pushed[0]),
            moved_band,
            "the window moves at once"
        );
        assert_eq!(
            pushed[0]["reservation"], running_band,
            "the band of the running configuration is still told"
        );
        assert_eq!(
            pushed[0]["reservation_preview"], moved_band,
            "with the band the preview would reserve, for the host to take once settled"
        );
        assert_eq!(
            pushed[0]["auto_hide"], false,
            "the reserving Dock no longer hides"
        );
        assert_eq!(pushed[0]["on_top"], true, "it stays above the windows");
        // Discarded: the Dock comes back where it runs.
        call(21, CONFIG_PREVIEW_END, json!({}));
        let pushed = pushed_declarations(&dock_outbox);
        assert_eq!(pushed.len(), 1);
        assert_eq!(geometry_of(&pushed[0]), running_band);
        assert_eq!(pushed[0]["reservation"], running_band);
        assert!(pushed[0].get("reservation_preview").is_none(), "no preview");
        // Saved while the preview shows it: the band follows, without a restart.
        call(22, CONFIG_PREVIEW, json!({ "config": document }));
        let _ = pushed_declarations(&dock_outbox);
        let saved = call(23, SAVE, save(&document, &revision));
        assert_eq!(saved["status"], "saved", "{saved}");
        assert_eq!(saved["restart_required"], false);
        let pushed = pushed_declarations(&dock_outbox);
        assert_eq!(pushed.len(), 1, "the band is renegotiated once");
        assert_eq!(geometry_of(&pushed[0]), moved_band);
        assert_eq!(pushed[0]["reservation"], moved_band);
        call(24, CONFIG_PREVIEW_END, json!({}));
        assert!(
            pushed_declarations(&dock_outbox).is_empty(),
            "the end of a preview of what runs moves nothing"
        );
        // A handshake after the Save gives the saved geometry and band.
        let layout = config.surfaces.read().unwrap()[&dock].clone();
        assert_eq!(geometry_of(&layout), moved_band);
        assert_eq!(layout["reservation"], moved_band);
        revision = saved["revision"].as_str().unwrap().to_owned();

        // The screen of the Dock waits for the Save, which relaunches the host alone
        // with it; the live part of the same draft shows before.
        let relaunches = crate::surface_set::relaunch_requests();
        document["surface"][0]["monitor"] = json!("\\\\.\\DISPLAY2");
        document["surface"][0]["thickness"] = json!(90);
        document["surface"][0]["center"] =
            json!([{ "type": "applications", "preview_layout": "row" }]);
        let partial = call(7, CONFIG_PREVIEW, json!({ "config": document }));
        assert_eq!(partial["status"], "previewing", "{partial}");
        assert_eq!(partial["partial"], true, "the screen waits for the Save");
        let pushed = pushed_declarations(&dock_outbox);
        assert_eq!(pushed.len(), 1);
        assert_eq!(layout_of(&pushed[0]), "row");
        assert_eq!(
            pushed[0]["thickness"], 90.0,
            "the geometry is live, it shows"
        );
        assert_eq!(
            pushed[0]["reservation"], moved_band,
            "and the band waits for the Save"
        );
        assert_eq!(
            crate::surface_set::relaunch_requests(),
            relaunches,
            "a preview never relaunches the host"
        );
        let saved = call(8, SAVE, save(&document, &revision));
        assert_eq!(saved["status"], "saved", "{saved}");
        assert_eq!(saved["restart_required"], false, "the core stays");
        assert_eq!(
            crate::surface_set::relaunch_requests(),
            relaunches + 1,
            "the host is relaunched with the Dock on its new screen"
        );
        let pushed = pushed_declarations(&dock_outbox);
        assert_eq!(pushed.len(), 1, "the band follows the Save");
        assert_eq!(pushed[0]["reservation"]["thickness"], 90.0);
        call(9, CONFIG_PREVIEW_END, json!({}));
        let _ = pushed_declarations(&dock_outbox);
        revision = saved["revision"].as_str().unwrap().to_owned();

        // Renamed, with a Status bar added beside it. The preview
        // puts the running Dock away and opens what comes; the Save keeps the Dock's pins under
        // its new name and relaunches the host alone.
        let pins = dir.join("dock-main-taskbar.json");
        std::fs::write(&pins, r#"{ "pinned": [], "order": ["a"] }"#).unwrap();
        document["surface"][0]["name"] = json!("dock-side");
        document["surface"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "type": "bar", "name": "top", "center": ["datetime"] }));
        let previewed = call(25, CONFIG_PREVIEW, json!({ "config": document }));
        assert_eq!(previewed["status"], "previewing", "{previewed}");
        assert_eq!(previewed["partial"], true);
        let pushed = pushed_declarations(&dock_outbox);
        assert_eq!(pushed.len(), 1);
        assert_eq!(
            pushed[0]["put_away"], true,
            "the Dock the draft renames away is put away meanwhile"
        );
        let (side, top) = (
            SurfaceId::new_public("dock-side").unwrap(),
            SurfaceId::new_public("top").unwrap(),
        );
        assert_eq!(
            (config.role_of(&side), config.role_of(&top)),
            (Some(SurfaceRole::Dock), Some(SurfaceRole::Bar)),
            "what the draft brings may connect"
        );
        assert_eq!(
            config.surfaces.read().unwrap()[&top]["center"][0]["type"],
            "datetime"
        );
        assert!(
            !pins.with_file_name("dock-side-taskbar.json").exists(),
            "a preview writes no pins"
        );
        // Discarded: the Dock comes back, what came may no longer connect.
        call(26, CONFIG_PREVIEW_END, json!({}));
        let pushed = pushed_declarations(&dock_outbox);
        assert_eq!(pushed.len(), 1);
        assert!(pushed[0].get("put_away").is_none(), "the Dock is back");
        assert_eq!((config.role_of(&side), config.role_of(&top)), (None, None));
        assert!(!config.surfaces.read().unwrap().contains_key(&top));
        let saved = call(27, SAVE, save(&document, &revision));
        assert_eq!(saved["status"], "saved", "{saved}");
        assert_eq!(saved["restart_required"], false);
        assert_eq!(crate::surface_set::relaunch_requests(), relaunches + 2);
        assert!(
            pushed_declarations(&dock_outbox).is_empty(),
            "the Dock that goes is not told anything: its host is relaunched"
        );
        assert!(!pins.exists());
        assert_eq!(
            std::fs::read_to_string(dir.join("dock-side-taskbar.json")).unwrap(),
            r#"{ "pinned": [], "order": ["a"] }"#,
            "the pins follow the new name"
        );
        // What the relaunched host is given: the new set, its Bar and its Dock declared again.
        config.replace_public_surfaces(vec![(
            SurfaceId::new_public("dock-side").unwrap(),
            json!({ "type": "dock" }),
            SurfaceRole::Dock,
        )]);
        assert_eq!(config.role_of(&dock), None, "the old name is refused");
        assert_eq!(
            config.role_of(&SurfaceId::new_public("dock-side").unwrap()),
            Some(SurfaceRole::Dock)
        );
        assert_eq!(
            config.role_of(&SurfaceId::internal_popup()),
            Some(SurfaceRole::Popup),
            "the popups and Settings stay"
        );
        assert!(!config.surfaces.read().unwrap().contains_key(&dock));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn websocket_close_details_are_bounded_by_unicode_characters() {
        let detail = bounded_close_detail(&"é".repeat(MAX_CLOSE_DETAIL_CHARS + 10));
        assert_eq!(detail.chars().count(), MAX_CLOSE_DETAIL_CHARS);
        assert!(detail.is_char_boundary(detail.len()));
    }

    fn test_connection(publisher: &Publisher, id: u64) -> Arc<Outbox> {
        let outbox = Arc::new(Outbox::new());
        publisher.add_connection(id, outbox.clone());
        outbox
    }

    fn drain(outbox: &Outbox) -> Vec<String> {
        std::iter::from_fn(|| outbox.try_take()).collect()
    }

    #[test]
    fn bearer_token_is_full_width_lowercase_hex() {
        assert_eq!(
            hex_token([
                0x00, 0x01, 0xab, 0xff, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15
            ]),
            "0001abff0405060708090a0b0c0d0e0f"
        );
    }

    #[test]
    fn bearer_token_generation_fails_closed_without_entropy() {
        let result = generate_token_with(|_| Err(std::io::Error::other("entropy unavailable")));
        assert!(result.is_err());
    }

    #[test]
    fn transport_budgets_are_explicit_and_connection_permits_are_released() {
        let config = websocket_config();
        assert_eq!(config.max_message_size, Some(2 * 1024 * 1024));
        assert_eq!(config.max_frame_size, Some(2 * 1024 * 1024));
        assert_eq!(config.max_write_buffer_size, 16 * 1024 * 1024);

        let active = Arc::new(AtomicUsize::new(0));
        let mut permits: Vec<_> = (0..MAX_CONNECTIONS)
            .map(|_| try_acquire_connection(&active).expect("within connection budget"))
            .collect();
        assert!(try_acquire_connection(&active).is_none());
        assert_eq!(active.load(Ordering::Acquire), MAX_CONNECTIONS);
        permits.pop();
        assert_eq!(active.load(Ordering::Acquire), MAX_CONNECTIONS - 1);
        assert!(try_acquire_connection(&active).is_some());
        drop(permits);
        assert_eq!(active.load(Ordering::Acquire), 0);
    }

    #[test]
    fn the_bar_modules_topics_and_commands_belong_to_their_surfaces_alone() {
        use loof_ipc::bar_modules::module_command;
        use loof_ipc::module_detail::DetailModule;

        for module in DetailModule::BAR_MODULES {
            let topic = module.slug();
            assert!(SurfaceRole::Bar.allows_topic(topic), "{topic}");
            let command = module_command(topic, "open");
            assert!(SurfaceRole::Bar.allows_method(&command), "{command}");
            // A Dock hosts Media and Weather, and no other of them.
            let on_a_dock = matches!(module, DetailModule::Media | DetailModule::Weather);
            assert_eq!(SurfaceRole::Dock.allows_topic(topic), on_a_dock, "{topic}");
            assert_eq!(
                SurfaceRole::Dock.allows_method(&command),
                on_a_dock,
                "{command}"
            );
            for role in [SurfaceRole::Popup, SurfaceRole::Settings] {
                assert!(!role.allows_topic(topic), "{role:?} {topic}");
                assert!(!role.allows_method(&command), "{role:?} {command}");
            }
        }
        // The Volume Module of a Dock and its Flyout, which a popup may not ask for.
        use loof_ipc::system::method as system;
        for method in [
            system::QUICK_SETTINGS,
            system::VOLUME_UP,
            system::VOLUME_DOWN,
            system::MODULE_DETAIL,
            system::SOUND_SETTINGS,
            system::VOLUME_MIXER,
            system::SET_VOLUME,
            system::SET_MUTE,
            system::SET_OUTPUT,
        ] {
            assert!(SurfaceRole::Dock.allows_method(method), "{method}");
        }
        assert!(SurfaceRole::Dock.allows_topic("vol"));
        // Only a type of the namespace, and only a well-formed name.
        for refused in [
            "module.toaster.open",
            "module.cpu.open",
            "module.windows-update.open",
            "module.weather",
            "module.weather.Open",
        ] {
            assert!(!SurfaceRole::Bar.allows_method(refused), "{refused}");
        }
        assert!(!SurfaceRole::Bar.allows_topic("toaster"));
    }

    #[test]
    fn only_settings_looks_for_a_weather_place() {
        for method in [loof_ipc::weather::SEARCH, loof_ipc::weather::LOCATE] {
            assert!(SurfaceRole::Settings.allows_method(method), "{method}");
            assert!(!SurfaceRole::Bar.allows_method(method), "{method}");
            assert!(!SurfaceRole::Dock.allows_method(method), "{method}");
        }
        assert!(SurfaceRole::Bar.allows_method(loof_ipc::weather::WATCH));
        assert!(!SurfaceRole::Settings.allows_method(loof_ipc::weather::WATCH));
    }

    #[test]
    fn surface_roles_have_closed_topic_and_method_sets() {
        assert!(SurfaceRole::Bar.allows_topic("cpu"));
        // Guards the regression where the bar dropped the shipped `net` module topic
        // (default config subscribes to it): every provider topic a bar module mounts
        // must stay allowlisted, or the whole bar connection is refused.
        assert!(SurfaceRole::Bar.allows_topic("net"));
        assert!(SurfaceRole::Bar.allows_method("systray.activate"));
        assert!(SurfaceRole::Bar.allows_topic("windows"));
        assert!(SurfaceRole::Bar.allows_method("window.minimize"));
        assert!(SurfaceRole::Bar.allows_method("window.maximize"));
        assert!(SurfaceRole::Bar.allows_method("window.close"));
        assert!(SurfaceRole::Bar.allows_method("window.focus"));
        assert!(SurfaceRole::Bar.allows_method("system.open_settings"));
        assert!(SurfaceRole::Bar.allows_method("system.quick_settings"));
        assert!(SurfaceRole::Bar.allows_method("system.volume_up"));
        assert!(SurfaceRole::Bar.allows_method("system.volume_down"));
        assert!(SurfaceRole::Bar.allows_method("system.task_manager"));
        assert!(SurfaceRole::Bar.allows_method("system.storage_settings"));
        assert!(SurfaceRole::Bar.allows_method("system.battery_settings"));
        assert!(!SurfaceRole::Bar.allows_method("system.shutdown"));
        // The module Flyouts of the Bar; the Dock has those of its Modules only.
        for method in [
            "system.module_detail",
            "system.sound_settings",
            "system.volume_mixer",
            "system.set_volume",
            "system.set_mute",
            "system.set_output",
        ] {
            assert!(SurfaceRole::Bar.allows_method(method), "{method}");
            assert!(SurfaceRole::Dock.allows_method(method), "{method}");
        }
        for method in [
            "system.network_settings",
            "system.available_networks",
            "system.open_drive",
        ] {
            assert!(SurfaceRole::Bar.allows_method(method), "{method}");
            assert!(!SurfaceRole::Dock.allows_method(method), "{method}");
        }
        // The date and time module: its Windows settings straight from a Bar or a Dock,
        // and from the bottom action of its calendar Flyout, which the shared popup hosts.
        for role in [SurfaceRole::Bar, SurfaceRole::Dock, SurfaceRole::Popup] {
            assert!(role.allows_method("system.datetime_settings"), "{role:?}");
        }
        // Pinning on a Bar: the Bar launches a pinned application that has no window,
        // and pins and unpins through the Popup link like every other menu command. It reorders,
        // groups and previews nothing.
        assert!(SurfaceRole::Bar.allows_method("app.launch"));
        assert!(SurfaceRole::Popup.allows_method("dock.pin"));
        for method in [
            "dock.pin",
            "dock.reorder",
            "dock.group",
            "dock.ungroup",
            "dock.rename",
            "dock.icon_contrast",
            "dock.jumplist",
            "dock.jumplist.exec",
            "window.restore",
            "preview.show",
        ] {
            assert!(!SurfaceRole::Bar.allows_method(method), "{method}");
        }

        assert!(SurfaceRole::Dock.allows_topic("windows"));
        assert!(SurfaceRole::Dock.allows_topic("systray"));
        assert!(SurfaceRole::Dock.allows_method("systray.activate"));
        assert!(SurfaceRole::Dock.allows_method("systray.reorder"));
        assert!(SurfaceRole::Dock.allows_method("systray.pins"));
        assert!(SurfaceRole::Dock.allows_method("window.close"));
        assert!(SurfaceRole::Dock.allows_method("window.maximize"));
        assert!(!SurfaceRole::Dock.allows_topic("notifications"));
        assert!(!SurfaceRole::Dock.allows_method("notifications.clear"));

        assert!(SurfaceRole::Popup.allows_topic("notifications"));
        assert!(SurfaceRole::Popup.allows_topic("systray"));
        assert!(SurfaceRole::Popup.allows_method("system.shutdown"));
        assert!(SurfaceRole::Popup.allows_method("system.notifications_settings"));
        assert!(SurfaceRole::Popup.allows_method("systray.activate"));
        assert!(SurfaceRole::Popup.allows_method("systray.reorder"));
        assert!(SurfaceRole::Popup.allows_method("systray.pins"));
        // The context_menu popup view maps its "New instance" action to `app.launch`
        // scoped to the owner dock via `target_surface`; the role must
        // allow it or the action always fails with -32003.
        assert!(SurfaceRole::Popup.allows_method("app.launch"));
        assert!(SurfaceRole::Popup.allows_method("window.focus"));
        assert!(SurfaceRole::Popup.allows_method("window.minimize"));
        assert!(!SurfaceRole::Popup.allows_topic("windows"));
        assert!(!SurfaceRole::Popup.allows_method("system.unknown"));

        assert!(SurfaceRole::Settings.allows_topic("vol"));
        assert!(SurfaceRole::Settings.allows_topic("cpu"));
        assert!(SurfaceRole::Settings.allows_topic("ram"));
        assert!(SurfaceRole::Settings.allows_topic("disk"));
        assert!(SurfaceRole::Settings.allows_topic("net"));
        assert!(!SurfaceRole::Settings.allows_topic("bat"));
        assert!(!SurfaceRole::Settings.allows_topic("windows"));
        assert!(!SurfaceRole::Settings.allows_topic("notifications"));
        assert!(SurfaceRole::Settings.allows_method("settings.validate"));
        assert!(SurfaceRole::Settings.allows_method("settings.scratchpad.toggle"));
        assert!(!SurfaceRole::Bar.allows_method("settings.scratchpad.toggle"));
        assert!(SurfaceRole::Settings.allows_method("settings.scratchpad.append"));
        for role in [SurfaceRole::Bar, SurfaceRole::Dock, SurfaceRole::Popup] {
            assert!(
                !role.allows_method("settings.scratchpad.append"),
                "{role:?}"
            );
        }
        assert!(SurfaceRole::Settings.allows_method("settings.save"));
        assert!(SurfaceRole::Settings.allows_method("settings.reload"));
        assert!(SurfaceRole::Settings.allows_method("settings.theme.activate"));
        assert!(SurfaceRole::Settings.allows_method("settings.theme.restore"));
        assert!(SurfaceRole::Settings.allows_method("settings.theme.bring_back"));
        assert!(SurfaceRole::Settings.allows_method("settings.theme.layer.toggle"));
        // Updates are answered by `settings.save` (`theme_updates`), never at once.
        assert!(!SurfaceRole::Settings.allows_method("settings.theme.update.accept"));
        assert!(!SurfaceRole::Settings.allows_method("settings.theme.update.keep"));
        assert!(SurfaceRole::Settings.allows_method("settings.theme.duplicate"));
        assert!(SurfaceRole::Settings.allows_method("settings.theme.delete"));
        assert!(SurfaceRole::Settings.allows_method("settings.theme.export"));
        assert!(SurfaceRole::Settings.allows_method("settings.theme.import"));
        assert!(!SurfaceRole::Settings.allows_method("settings.theme.css.open"));
        assert!(SurfaceRole::Settings.allows_method("settings.effect.inspect"));
        assert!(SurfaceRole::Settings.allows_method("settings.effect.export"));
        assert!(SurfaceRole::Settings.allows_method("settings.effect.duplicate"));
        assert!(!SurfaceRole::Bar.allows_method("settings.effect.duplicate"));
        assert!(SurfaceRole::Settings.allows_method("settings.effects.preview"));
        assert!(SurfaceRole::Settings.allows_method("settings.effects.preview.end"));
        assert!(!SurfaceRole::Bar.allows_method("settings.effects.preview"));
        // Groups: the Dock and its menus group and ungroup; the Bar and Settings do not.
        for method in ["dock.group", "dock.ungroup", "dock.rename"] {
            assert!(SurfaceRole::Dock.allows_method(method), "{method}");
            assert!(SurfaceRole::Popup.allows_method(method), "{method}");
            assert!(!SurfaceRole::Bar.allows_method(method), "{method}");
            assert!(!SurfaceRole::Settings.allows_method(method), "{method}");
        }
        // The icon contrast: chosen from the Dock and from every menu, never by the Bar's own
        // link nor by Settings.
        for role in [SurfaceRole::Dock, SurfaceRole::Popup] {
            assert!(role.allows_method("dock.icon_contrast"), "{role:?}");
        }
        for role in [SurfaceRole::Bar, SurfaceRole::Settings] {
            assert!(!role.allows_method("dock.icon_contrast"), "{role:?}");
        }
        // Pinning a path and reading a pinned folder: the Dock and its menus
        // do; the Bar and Settings do not (Settings has its own `settings.applications.pin_path`).
        for method in [
            "dock.pin_path",
            "dock.folder",
            "dock.folder.open",
            "dock.folder.icons",
        ] {
            assert!(SurfaceRole::Dock.allows_method(method), "{method}");
            assert!(SurfaceRole::Popup.allows_method(method), "{method}");
            assert!(!SurfaceRole::Bar.allows_method(method), "{method}");
            assert!(!SurfaceRole::Settings.allows_method(method), "{method}");
        }
        // Installed applications: Settings lists and pins them; no shell surface may.
        for method in [
            "settings.applications.list",
            "settings.applications.icons",
            "settings.applications.pin",
            "settings.applications.pin_path",
            "settings.applications.pinned",
            "settings.applications.unpin",
            "settings.applications.group",
            "settings.applications.ungroup",
            "settings.applications.reorder",
            "settings.applications.rename",
        ] {
            assert!(SurfaceRole::Settings.allows_method(method), "{method}");
            for role in [SurfaceRole::Bar, SurfaceRole::Dock, SurfaceRole::Popup] {
                assert!(!role.allows_method(method), "{role:?} {method}");
            }
        }
        // The Bar hides its update element, with its cross or from its menu, which the
        // shared popup runs; the Dock and Settings never do.
        // The same for the Theme updates it shows.
        for dismiss in [
            loof_ipc::update::method::OFFER_DISMISS,
            loof_ipc::update::method::THEMES_DISMISS,
        ] {
            assert!(SurfaceRole::Bar.allows_method(dismiss), "{dismiss}");
            assert!(SurfaceRole::Popup.allows_method(dismiss), "{dismiss}");
            for role in [SurfaceRole::Dock, SurfaceRole::Settings] {
                assert!(!role.allows_method(dismiss), "{role:?} {dismiss}");
            }
        }
        // In-app update: Settings asks, no shell surface may; the pushed status needs no
        // subscription, so no role learns the topic.
        for method in [
            loof_ipc::update::method::STATUS,
            loof_ipc::update::method::CHECK,
            loof_ipc::update::method::APPLY,
            loof_ipc::update::method::DISMISS,
            loof_ipc::update::method::SET_CHANNEL,
            loof_ipc::update::method::SET_AUTO_CHECK,
        ] {
            assert!(SurfaceRole::Settings.allows_method(method), "{method}");
            for role in [SurfaceRole::Bar, SurfaceRole::Dock, SurfaceRole::Popup] {
                assert!(!role.allows_method(method), "{role:?} {method}");
            }
        }
        // Start with Windows, the diagnostic bundle and Repair gloof: Settings
        // only.
        for method in [
            loof_ipc::maintenance::method::AUTOSTART,
            loof_ipc::maintenance::method::AUTOSTART_SET,
            loof_ipc::maintenance::method::DIAGNOSTICS_EXPORT,
            loof_ipc::maintenance::method::REPAIR_DIAGNOSE,
            loof_ipc::maintenance::method::REPAIR_START,
            loof_ipc::maintenance::method::REPAIR_STATUS,
            loof_ipc::maintenance::method::CRASH,
            loof_ipc::maintenance::method::CRASH_DISMISS,
        ] {
            assert!(SurfaceRole::Settings.allows_method(method), "{method}");
            for role in [SurfaceRole::Bar, SurfaceRole::Dock, SurfaceRole::Popup] {
                assert!(!role.allows_method(method), "{role:?} {method}");
            }
        }
        for role in [
            SurfaceRole::Bar,
            SurfaceRole::Dock,
            SurfaceRole::Popup,
            SurfaceRole::Settings,
        ] {
            assert!(
                !role.allows_topic(loof_ipc::update::UPDATE_TOPIC),
                "{role:?}"
            );
            assert!(
                !role.allows_topic(loof_ipc::update::OFFER_TOPIC),
                "{role:?}"
            );
            assert!(
                !role.allows_topic(loof_ipc::maintenance::REPAIR_TOPIC),
                "{role:?}"
            );
        }
        assert!(!SurfaceRole::Settings.allows_method("app.launch"));
        assert!(!SurfaceRole::Settings.allows_method("system.shutdown"));
    }

    /// `system.open_settings` carries a page (`route`, `action`): the shell surfaces that host a
    /// context menu may ask for it, Settings itself may not (it is the one that gets the event).
    #[test]
    fn open_settings_is_open_to_the_shell_surfaces_only() {
        let method = loof_ipc::system::method::OPEN_SETTINGS;
        for role in [SurfaceRole::Bar, SurfaceRole::Dock, SurfaceRole::Popup] {
            assert!(role.allows_method(method), "{role:?}");
        }
        assert!(!SurfaceRole::Settings.allows_method(method));
        // The event goes to the Settings connection without a subscription (like the Scratchpad
        // event to the Popup): no role learns a new topic from it.
        for role in [
            SurfaceRole::Bar,
            SurfaceRole::Dock,
            SurfaceRole::Popup,
            SurfaceRole::Settings,
        ] {
            assert!(
                !role.allows_topic(loof_ipc::system::OPEN_SETTINGS_TOPIC),
                "{role:?}"
            );
        }
        assert!(crate::candidate::allows_command(method));
    }

    #[test]
    fn the_open_settings_event_reaches_only_the_settings_connection() {
        let publisher = Publisher::new();
        let settings = test_connection(&publisher, 41);
        let dock = test_connection(&publisher, 42);
        let popup = test_connection(&publisher, 43);
        publisher.set_surface(41, &SurfaceId::internal_settings());
        publisher.set_surface(42, &SurfaceId::new_public("dock-main").unwrap());
        publisher.set_surface(43, &SurfaceId::internal_popup());

        let route = "objects/docks/main-dock/modules";
        let outcome = crate::system::open_settings_with_launcher(
            &json!({ "route": route, "action": "manage-applications" }),
            &publisher,
            |arguments| {
                assert_eq!(arguments.len(), 2);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(outcome, json!({ "opened": true }));

        // The Settings connection never subscribed: the event is addressed to it.
        let received = drain(&settings);
        assert_eq!(received.len(), 1, "{received:?}");
        let ToUi::Event { topic, payload, .. } = serde_json::from_str(&received[0]).unwrap() else {
            panic!("expected an event")
        };
        assert_eq!(topic, loof_ipc::system::OPEN_SETTINGS_TOPIC);
        assert_eq!(
            payload,
            json!({ "route": route, "action": "manage-applications" })
        );
        assert!(drain(&dock).is_empty());
        assert!(drain(&popup).is_empty());

        // Without a page there is nothing to tell a running Settings.
        crate::system::open_settings_with_launcher(&json!({}), &publisher, |_| Ok(())).unwrap();
        assert!(drain(&settings).is_empty());
    }

    #[test]
    fn pick_is_turned_on_by_settings_and_answered_by_the_shell() {
        use loof_ipc::pick::method;
        for asked in [
            method::START,
            method::END,
            method::SHOW,
            method::SWEEP,
            method::QUIET,
            method::FOCUS,
            method::WALKED,
            method::LAYER,
        ] {
            assert!(SurfaceRole::Settings.allows_method(asked));
            for role in [SurfaceRole::Bar, SurfaceRole::Dock, SurfaceRole::Popup] {
                assert!(!role.allows_method(asked), "{role:?} {asked}");
            }
        }
        for told in [
            method::HOVER,
            method::SELECT,
            method::DROP,
            method::PLACED,
            method::EDGE_PLACED,
            method::WALK,
            method::CANCEL,
        ] {
            assert!(!SurfaceRole::Settings.allows_method(told));
            for role in [SurfaceRole::Bar, SurfaceRole::Dock, SurfaceRole::Popup] {
                assert!(role.allows_method(told), "{role:?} {told}");
            }
        }
    }

    #[test]
    fn the_activity_log_is_for_settings_alone() {
        use loof_ipc::settings::method::{ACTIVITY_READ, ACTIVITY_RECORD};
        for method in [ACTIVITY_RECORD, ACTIVITY_READ] {
            assert!(SurfaceRole::Settings.allows_method(method));
            for role in [SurfaceRole::Bar, SurfaceRole::Dock, SurfaceRole::Popup] {
                assert!(!role.allows_method(method), "{role:?} {method}");
            }
        }
    }

    #[test]
    fn the_carve_dot_is_for_settings_alone() {
        use loof_ipc::settings::method::CARVE_HIDDEN;
        assert!(SurfaceRole::Settings.allows_method(CARVE_HIDDEN));
        for role in [SurfaceRole::Bar, SurfaceRole::Dock, SurfaceRole::Popup] {
            assert!(!role.allows_method(CARVE_HIDDEN), "{role:?}");
        }
    }

    /// Setups are managed by Settings alone: no shell surface may read, write or delete one.
    #[test]
    fn setup_methods_are_open_to_settings_only() {
        use loof_ipc::setup::method;
        for name in [
            method::INSPECT,
            method::IMPORT,
            method::EXPORT,
            method::DELETE,
        ] {
            assert!(SurfaceRole::Settings.allows_method(name), "{name}");
            for role in [SurfaceRole::Bar, SurfaceRole::Dock, SurfaceRole::Popup] {
                assert!(!role.allows_method(name), "{role:?} {name}");
            }
        }
    }

    /// The four Setup methods reach the core through the Settings credential, like the other
    /// `settings.*` commands, and answer with their own error code.
    #[test]
    fn setup_commands_are_dispatched_to_the_settings_state() {
        use loof_ipc::setup::method;
        let dir =
            std::env::temp_dir().join(format!("loof-setup-dispatch-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let settings_state = Arc::new(
            settings::SettingsState::new_at(
                dir.join("gloof.toml"),
                crate::config::Config::default(),
            )
            .unwrap(),
        );
        let settings_id = SurfaceId::internal_settings();
        let config = ServerConfig {
            surfaces: test_layouts([(settings_id.clone(), json!({ "type": "settings" }))]),
            roles: HashMap::from([(settings_id.clone(), SurfaceRole::Settings)]).into(),
            effect_runtime: None,
            settings_state: Some(settings_state),
        };
        let publisher = Arc::new(Publisher::new());
        let outbox = test_connection(&publisher, 21);
        let health = Arc::new(SessionHealth::new([]));
        let hello = serde_json::to_string(&ToCore::Hello {
            protocol: PROTOCOL_VERSION,
            surface: settings_id,
        })
        .unwrap();
        let mut phase = ConnectionPhase::AwaitHello;
        assert!(handle_incoming(
            &hello, 21, 0, &mut phase, &publisher, &config, &health
        ));
        let _handshake = drain(&outbox);
        let mut send = |id: u64, method: &str, params: serde_json::Value| -> ToUi {
            let command = serde_json::to_string(&ToCore::Command {
                id,
                method: method.to_owned(),
                params,
                target_surface: None,
            })
            .unwrap();
            assert!(handle_incoming(
                &command, 21, 0, &mut phase, &publisher, &config, &health
            ));
            serde_json::from_str(&outbox.try_take().expect("a Response")).unwrap()
        };

        // A Setup gloof ships can be read and is a valid one.
        let ToUi::Response {
            result: Some(inspected),
            error: None,
            ..
        } = send(1, method::INSPECT, json!({ "id": "daylight-studio" }))
        else {
            panic!("inspect must succeed")
        };
        assert_eq!(inspected["status"], "valid");
        assert_eq!(inspected["analysis"]["manifest"]["id"], "daylight-studio");
        // What it cannot do answers with the code of Setups, a malformed request with the usual one.
        for (id, name, params, code) in [
            (
                2,
                method::DELETE,
                json!({ "id": "daylight-studio" }),
                -32020,
            ),
            (3, method::INSPECT, json!({ "id": "nothing-here" }), -32020),
            (
                4,
                method::IMPORT,
                json!({ "archive_base64": "AAAA" }),
                -32602,
            ),
        ] {
            let ToUi::Response {
                result: None,
                error: Some(error),
                ..
            } = send(id, name, params)
            else {
                panic!("{name} must fail")
            };
            assert_eq!(i64::from(error.code), code, "{name}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A sweep and the accent of Start go to every shell surface, a drop goes to Settings alone.
    #[test]
    fn pick_sweep_and_start_reach_the_shell_and_a_drop_reaches_settings() {
        use loof_ipc::pick::{PickEvent, method};
        let publisher = Publisher::new();
        let settings = test_connection(&publisher, 61);
        let dock = test_connection(&publisher, 62);
        let bar = test_connection(&publisher, 63);
        let popup = test_connection(&publisher, 64);
        let dock_id = SurfaceId::new_public("dock-main").unwrap();
        let bar_id = SurfaceId::new_public("bar-top").unwrap();
        publisher.set_surface(61, &SurfaceId::internal_settings());
        publisher.set_surface(62, &dock_id);
        publisher.set_surface(63, &bar_id);
        publisher.set_surface(64, &SurfaceId::internal_popup());
        let config = ServerConfig {
            surfaces: test_layouts([]),
            roles: HashMap::from([
                (SurfaceId::internal_settings(), SurfaceRole::Settings),
                (dock_id, SurfaceRole::Dock),
                (bar_id, SurfaceRole::Bar),
                (SurfaceId::internal_popup(), SurfaceRole::Popup),
            ])
            .into(),
            effect_runtime: None,
            settings_state: None,
        };
        let payload_of = |received: &[String]| {
            assert_eq!(received.len(), 1, "{received:?}");
            let ToUi::Event { topic, payload, .. } = serde_json::from_str(&received[0]).unwrap()
            else {
                panic!("expected an event")
            };
            assert_eq!(topic, loof_ipc::pick::TOPIC_PICK);
            payload
        };
        let relay = |name: &str, params: serde_json::Value| {
            let event = PickEvent::from_command(name, &params).unwrap();
            relay_pick(&publisher, &config, event).unwrap()
        };

        // Settings asks: Start with the Theme's accent, then the sweep.
        for (name, action) in [(method::START, "start"), (method::SWEEP, "sweep")] {
            assert_eq!(
                relay(name, json!({ "accent": "#a78bfa" })),
                json!({ "status": "sent" })
            );
            for shell in [&dock, &bar, &popup] {
                let payload = payload_of(&drain(shell));
                assert_eq!(payload, json!({ "action": action, "accent": "#a78bfa" }));
            }
            assert!(drain(&settings).is_empty());
        }
        // The sweep carries where Carve was called and the objects it edits; Quiet hides the
        // outline. Both go to the shell alone.
        relay(
            method::SWEEP,
            json!({
                "calling": { "x": 960, "y": 1040 },
                "outline": [{ "node": "dock", "instance": "dock-main" }],
            }),
        );
        for shell in [&dock, &bar, &popup] {
            let payload = payload_of(&drain(shell));
            assert_eq!(payload["calling"], json!({ "x": 960, "y": 1040 }));
            assert_eq!(payload["outline"][0]["node"], "dock");
        }
        relay(method::QUIET, json!({ "visible": false }));
        for shell in [&dock, &bar, &popup] {
            let payload = payload_of(&drain(shell));
            assert_eq!(payload, json!({ "action": "quiet", "visible": false }));
        }
        assert!(drain(&settings).is_empty());
        // The object Carve has selected is told to the shell alone, and let go with an empty one.
        relay(
            method::FOCUS,
            json!({ "target": { "node": "dock", "instance": "dock-main" } }),
        );
        for shell in [&dock, &bar, &popup] {
            let payload = payload_of(&drain(shell));
            assert_eq!(payload["action"], "focus");
            assert_eq!(payload["target"]["instance"], "dock-main");
        }
        relay(method::FOCUS, json!({}));
        for shell in [&dock, &bar, &popup] {
            assert_eq!(payload_of(&drain(shell)), json!({ "action": "focus" }));
        }
        assert!(drain(&settings).is_empty());
        // A bad accent is refused before anything is sent.
        let refused = relay_pick(
            &publisher,
            &config,
            PickEvent::from_command(method::SWEEP, &json!({ "accent": "red; calc" })).unwrap(),
        );
        assert_eq!(refused.unwrap_err().code, -32602);
        for connection in [&settings, &dock, &bar, &popup] {
            assert!(drain(connection).is_empty());
        }

        // The host tells a drop: Settings alone hears it.
        let dropped = json!({
            "surface": "bar-top",
            "from": [{ "node": "modules.cpu.chip", "instance": "start:1" }],
            "to": { "node": "bar.end", "instance": "bar-top", "index": 0 },
        });
        relay(method::DROP, dropped);
        let payload = payload_of(&drain(&settings));
        assert_eq!(payload["action"], "drop");
        assert_eq!(payload["to"]["index"], 0);
        assert_eq!(payload["outside"], false);
        for shell in [&dock, &bar, &popup] {
            assert!(drain(shell).is_empty());
        }

        // Settings carries a module to place: the shell hears it with its name; a click on a zone
        // comes back as `placed`, to Settings alone.
        relay(
            method::SHOW,
            json!({ "targets": [{ "node": "bar.end" }], "carry": "Battery" }),
        );
        for shell in [&dock, &bar, &popup] {
            let payload = payload_of(&drain(shell));
            assert_eq!(payload["carry"], "Battery");
        }
        assert!(drain(&settings).is_empty());
        relay(
            method::PLACED,
            json!({ "surface": "bar-top", "to": { "node": "bar.end", "instance": "bar-top", "index": 2 } }),
        );
        let payload = payload_of(&drain(&settings));
        assert_eq!(payload["action"], "placed");
        assert_eq!(payload["to"]["index"], 2);
        for shell in [&dock, &bar, &popup] {
            assert!(drain(shell).is_empty());
        }

        // The layer of the desktop goes to the whole shell (the Popup connection opens the windows),
        // a click on a place and a cancel come back to Settings alone.
        relay(
            method::LAYER,
            json!({
                "name": "Dock",
                "places": [{ "kind": "dock", "monitor": "primary", "edge": "left",
                             "thickness": 110.0, "label": "Left" }],
                "hot": 0,
            }),
        );
        for shell in [&dock, &bar, &popup] {
            let payload = payload_of(&drain(shell));
            assert_eq!(payload["action"], "layer");
            assert_eq!(payload["places"][0]["edge"], "left");
        }
        assert!(drain(&settings).is_empty());
        let refused = relay_pick(
            &publisher,
            &config,
            PickEvent::from_command(method::LAYER, &json!({ "places": [], "hot": 3 })).unwrap(),
        );
        assert_eq!(refused.unwrap_err().code, -32602);
        relay(
            method::EDGE_PLACED,
            json!({ "kind": "dock", "monitor": "primary", "edge": "left" }),
        );
        let payload = payload_of(&drain(&settings));
        assert_eq!(payload["action"], "edge_placed");
        assert_eq!(payload["edge"], "left");
        relay(method::CANCEL, json!({}));
        assert_eq!(payload_of(&drain(&settings))["action"], "cancel");
        for shell in [&dock, &bar, &popup] {
            assert!(drain(shell).is_empty());
        }
    }

    /// A Settings that closes, even abruptly, ends Pick for every shell connection, the Popup one
    /// that holds the layer included, and empties the layer: nothing of the editor outlives it.
    #[test]
    fn a_settings_that_closes_ends_pick_and_empties_the_layer_for_every_connection() {
        let publisher = Publisher::new();
        let settings = test_connection(&publisher, 81);
        let dock = test_connection(&publisher, 82);
        let popup = test_connection(&publisher, 83);
        let dock_id = SurfaceId::new_public("dock-main").unwrap();
        publisher.set_surface(81, &SurfaceId::internal_settings());
        publisher.set_surface(82, &dock_id);
        publisher.set_surface(83, &SurfaceId::internal_popup());
        let config = ServerConfig {
            surfaces: test_layouts([]),
            roles: HashMap::from([
                (SurfaceId::internal_settings(), SurfaceRole::Settings),
                (dock_id, SurfaceRole::Dock),
                (SurfaceId::internal_popup(), SurfaceRole::Popup),
            ])
            .into(),
            effect_runtime: None,
            settings_state: None,
        };
        close_what_settings_opened(&publisher, &config);
        let actions = |connection: &Arc<Outbox>| -> Vec<(String, String)> {
            drain(connection)
                .into_iter()
                .filter_map(|message| match serde_json::from_str(&message).unwrap() {
                    ToUi::Event { topic, payload, .. } => Some((
                        topic,
                        payload["action"].as_str().unwrap_or_default().to_owned(),
                    )),
                    _ => None,
                })
                .collect()
        };
        for shell in [&dock, &popup] {
            // Every event is heard, in order: the layer is emptied before Pick ends.
            let told: Vec<String> = actions(shell)
                .into_iter()
                .map(|(_, action)| action)
                .collect();
            assert!(
                told.ends_with(&[
                    "sample".into(),
                    "quiet".into(),
                    "layer".into(),
                    "end".into()
                ]),
                "{told:?}"
            );
            // The shell lets the veil's windows go a while later.
            assert!(told.contains(&"editor".to_owned()), "{told:?}");
        }
        assert!(drain(&settings).is_empty());
    }

    /// Settings asks for a sample, the Popup connection alone answers whether it can show one.
    #[test]
    fn a_sample_is_asked_by_settings_and_answered_by_the_popup_connection() {
        use loof_ipc::pick::method;
        assert!(SurfaceRole::Settings.allows_method(method::SAMPLE));
        assert!(!SurfaceRole::Bar.allows_method(method::SAMPLE));
        assert!(SurfaceRole::Popup.allows_method(method::SAMPLED));
        assert!(!SurfaceRole::Bar.allows_method(method::SAMPLED));
        assert!(!SurfaceRole::Settings.allows_method(method::SAMPLED));
    }

    /// Carve rides the command line alone: no `open_settings` event reaches the Settings
    /// connection, whatever the surface sent (the running window gets it from its second
    /// instance).
    #[test]
    fn a_carve_open_settings_request_sends_no_event() {
        let publisher = Publisher::new();
        let settings = test_connection(&publisher, 71);
        publisher.set_surface(71, &SurfaceId::internal_settings());
        let mut launched = Vec::new();
        let outcome = crate::system::open_settings_with_launcher(
            &json!({
                "route": "objects/docks/main-dock/appearance",
                "presentation": "carve",
                "anchor": { "x": 960, "y": 1040 },
                "avoid": [600, 1010, 1320, 1080],
            }),
            &publisher,
            |arguments| {
                launched = arguments.to_vec();
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(outcome, json!({ "opened": true }));
        assert!(drain(&settings).is_empty());
        assert_eq!(launched.first().map(String::as_str), Some("--carve"));
        assert_eq!(launched.len(), 4);
        // The roles that may ask are the ones that could before: Carve adds no capability.
        let method = loof_ipc::system::method::OPEN_SETTINGS;
        for role in [SurfaceRole::Bar, SurfaceRole::Dock, SurfaceRole::Popup] {
            assert!(role.allows_method(method), "{role:?}");
        }
        assert!(!SurfaceRole::Settings.allows_method(method));
    }

    #[test]
    fn scratchpad_append_relays_one_line_to_the_popup_only() {
        let event = scratchpad_append_event(&json!({ "text": "dock.frame.radius" })).unwrap();
        let ToUi::Event { topic, payload, .. } = event else {
            panic!("expected an event")
        };
        assert_eq!(topic, loof_ipc::settings::SCRATCHPAD_TOPIC);
        assert_eq!(
            payload,
            json!({ "action": "append", "text": "dock.frame.radius" })
        );

        // The popup connection gets it without any subscription; no other surface does.
        let publisher = Publisher::new();
        let popup = test_connection(&publisher, 51);
        let dock = test_connection(&publisher, 52);
        publisher.set_surface(51, &SurfaceId::internal_popup());
        publisher.set_surface(52, &SurfaceId::new_public("dock-main").unwrap());
        let event = scratchpad_append_event(&json!({ "text": "shape.radius-lg" })).unwrap();
        publisher.broadcast_to_surface(&SurfaceId::internal_popup(), &event);
        assert_eq!(drain(&popup).len(), 1);
        assert!(drain(&dock).is_empty());
    }

    #[test]
    fn scratchpad_append_refuses_what_is_not_one_short_line() {
        let long = "k".repeat(loof_ipc::settings::SCRATCHPAD_APPEND_MAX_BYTES + 1);
        for params in [
            json!({}),
            json!({ "text": 3 }),
            json!({ "text": "" }),
            json!({ "text": "   " }),
            json!({ "text": "two
lines" }),
            json!({ "text": "tab	bed" }),
            json!({ "text": long }),
        ] {
            let error = scratchpad_append_event(&params).unwrap_err();
            assert_eq!(error.code, -32602, "{params}");
        }
        let longest = "k".repeat(loof_ipc::settings::SCRATCHPAD_APPEND_MAX_BYTES);
        assert!(scratchpad_append_event(&json!({ "text": longest })).is_ok());
    }

    #[test]
    fn websocket_upgrade_requires_token_and_session_generation() {
        let request = Request::builder()
            .uri("/?token=secret&session=42")
            .body(())
            .unwrap();
        assert!(token_ok(&request, "secret"));
        assert_eq!(request_generation(&request), Some(42));

        let missing = Request::builder().uri("/?token=secret").body(()).unwrap();
        assert_eq!(request_generation(&missing), None);
    }

    #[test]
    fn websocket_refuses_messages_before_hello() {
        let publisher = Arc::new(Publisher::new());
        let _outbox = test_connection(&publisher, 1);
        let config = ServerConfig {
            surfaces: test_layouts([(SurfaceId::internal_popup(), json!({}))]),
            roles: HashMap::from([(SurfaceId::internal_popup(), SurfaceRole::Popup)]).into(),
            effect_runtime: None,
            settings_state: None,
        };
        let health = Arc::new(SessionHealth::new([]));
        let generation = health.begin_session();
        let mut phase = ConnectionPhase::AwaitHello;
        let subscribe = serde_json::to_string(&ToCore::Subscribe {
            topics: vec!["windows".into()],
        })
        .unwrap();

        assert!(!handle_incoming(
            &subscribe, 1, generation, &mut phase, &publisher, &config, &health,
        ));
        assert_eq!(phase, ConnectionPhase::AwaitHello);
        assert_eq!(publisher.surface_of(1), None);
    }

    #[test]
    fn websocket_refuses_protocol_mismatch_and_duplicate_hello_but_ignores_a_legacy_backend() {
        let publisher = Arc::new(Publisher::new());
        let _outbox = test_connection(&publisher, 2);
        let config = ServerConfig {
            surfaces: test_layouts([(SurfaceId::internal_popup(), json!({}))]),
            roles: HashMap::from([(SurfaceId::internal_popup(), SurfaceRole::Popup)]).into(),
            effect_runtime: None,
            settings_state: None,
        };
        let health = Arc::new(SessionHealth::new([]));
        let generation = health.begin_session();
        let mut phase = ConnectionPhase::AwaitHello;
        let incompatible = serde_json::to_string(&ToCore::Hello {
            protocol: PROTOCOL_VERSION + 1,
            surface: SurfaceId::internal_popup(),
        })
        .unwrap();
        assert!(!handle_incoming(
            &incompatible,
            2,
            generation,
            &mut phase,
            &publisher,
            &config,
            &health,
        ));
        assert_eq!(phase, ConnectionPhase::AwaitHello);

        // A host that still announces the old `backend` field is not refused.
        let mut hello = serde_json::to_value(ToCore::Hello {
            protocol: PROTOCOL_VERSION,
            surface: SurfaceId::internal_popup(),
        })
        .unwrap();
        hello["backend"] = json!("legacy");
        let hello = hello.to_string();
        assert!(handle_incoming(
            &hello, 2, generation, &mut phase, &publisher, &config, &health,
        ));
        assert_eq!(phase, ConnectionPhase::Ready(SurfaceRole::Popup));
        assert!(!handle_incoming(
            &hello, 2, generation, &mut phase, &publisher, &config, &health,
        ));
    }

    #[test]
    fn websocket_rejects_a_command_outside_the_surface_role_before_dispatch() {
        let surface = SurfaceId::new_public("bar").unwrap();
        let publisher = Arc::new(Publisher::new());
        let outbox = test_connection(&publisher, 3);
        let config = ServerConfig {
            surfaces: test_layouts([(surface.clone(), json!({}))]),
            roles: HashMap::from([(surface.clone(), SurfaceRole::Bar)]).into(),
            effect_runtime: None,
            settings_state: None,
        };
        let health = Arc::new(SessionHealth::new([surface.clone()]));
        let generation = health.begin_session();
        let mut phase = ConnectionPhase::AwaitHello;
        let hello = serde_json::to_string(&ToCore::Hello {
            protocol: PROTOCOL_VERSION,
            surface,
        })
        .unwrap();
        assert!(handle_incoming(
            &hello, 3, generation, &mut phase, &publisher, &config, &health,
        ));
        let _handshake = drain(&outbox);

        let command = serde_json::to_string(&ToCore::Command {
            id: 91,
            method: "system.shutdown".into(),
            params: json!({}),
            target_surface: None,
        })
        .unwrap();
        assert!(handle_incoming(
            &command, 3, generation, &mut phase, &publisher, &config, &health,
        ));
        let response: ToUi = serde_json::from_str(&outbox.try_take().unwrap()).unwrap();
        assert!(matches!(
            response,
            ToUi::Response {
                id: 91,
                error: Some(loof_ipc::RpcError { code: -32003, .. }),
                ..
            }
        ));
    }

    #[test]
    fn the_shell_exit_belongs_to_the_popup_connection() {
        assert!(SurfaceRole::Popup.allows_topic(loof_ipc::shell::TOPIC));
        assert!(SurfaceRole::Popup.allows_method(loof_ipc::shell::method::LEFT));
        assert!(SurfaceRole::Popup.allows_method(loof_ipc::shell::method::READY));
        for role in [SurfaceRole::Bar, SurfaceRole::Dock, SurfaceRole::Settings] {
            assert!(!role.allows_topic(loof_ipc::shell::TOPIC), "{role:?}");
            for method in [
                loof_ipc::shell::method::LEFT,
                loof_ipc::shell::method::READY,
            ] {
                assert!(!role.allows_method(method), "{role:?} {method}");
            }
        }
        // A candidate session plays its entrance and its exit too.
        assert!(crate::candidate::allows_command(
            loof_ipc::shell::method::LEFT
        ));
        assert!(crate::candidate::allows_command(
            loof_ipc::shell::method::READY
        ));
    }

    #[test]
    fn the_launcher_belongs_to_the_popup_and_is_opened_from_the_bar_and_the_dock() {
        use loof_ipc::launcher::method as l;
        // The host's popup draws the Launcher and asks the core for everything it shows.
        for method in [l::HOME, l::QUERY, l::ICONS, l::ACTIVATE, l::FAVORITE] {
            assert!(SurfaceRole::Popup.allows_method(method), "{method}");
            for role in [SurfaceRole::Bar, SurfaceRole::Dock, SurfaceRole::Settings] {
                assert!(!role.allows_method(method), "{role:?} {method}");
            }
        }
        // The Start button of a Bar or a Dock, and `Try it` on the Launcher's page of Settings,
        // only ask the core to open it.
        assert!(SurfaceRole::Bar.allows_method(l::TOGGLE));
        assert!(SurfaceRole::Dock.allows_method(l::TOGGLE));
        assert!(SurfaceRole::Settings.allows_method(l::TOGGLE));
        assert!(!SurfaceRole::Popup.allows_method(l::TOGGLE));
        // Settings checks the shortcut and clears the history; no one else does.
        for method in [
            l::SETTINGS_STATUS,
            l::SETTINGS_CHECK_SHORTCUT,
            l::SETTINGS_HISTORY_CLEAR,
        ] {
            assert!(SurfaceRole::Settings.allows_method(method), "{method}");
            for role in [SurfaceRole::Bar, SurfaceRole::Dock, SurfaceRole::Popup] {
                assert!(!role.allows_method(method), "{role:?} {method}");
            }
        }
        // The order to open reaches the Popup connection only.
        assert!(SurfaceRole::Popup.allows_topic(loof_ipc::launcher::LAUNCHER_TOPIC));
        for role in [SurfaceRole::Bar, SurfaceRole::Dock, SurfaceRole::Settings] {
            assert!(
                !role.allows_topic(loof_ipc::launcher::LAUNCHER_TOPIC),
                "{role:?}"
            );
        }
        // A candidate session serves none of it, the Settings side included.
        for method in [
            l::HOME,
            l::QUERY,
            l::ICONS,
            l::ACTIVATE,
            l::FAVORITE,
            l::TOGGLE,
            l::SETTINGS_STATUS,
            l::SETTINGS_CHECK_SHORTCUT,
            l::SETTINGS_HISTORY_CLEAR,
        ] {
            assert!(!crate::candidate::allows_command(method), "{method}");
        }
    }

    /// Sends `method` as `role` on an already established connection and returns the answer.
    fn answer_as(role: SurfaceRole, method: &str, params: serde_json::Value) -> ToUi {
        let surface = SurfaceId::new_public("bar").unwrap();
        let publisher = Arc::new(Publisher::new());
        let outbox = test_connection(&publisher, 5);
        publisher.set_surface(5, &surface);
        let config = ServerConfig {
            surfaces: test_layouts([(surface.clone(), json!({}))]),
            roles: HashMap::from([(surface.clone(), role)]).into(),
            effect_runtime: None,
            settings_state: None,
        };
        let health = Arc::new(SessionHealth::new([surface]));
        let generation = health.begin_session();
        let mut phase = ConnectionPhase::Ready(role);
        let command = serde_json::to_string(&ToCore::Command {
            id: 17,
            method: method.into(),
            params,
            target_surface: None,
        })
        .unwrap();
        assert!(handle_incoming(
            &command, 5, generation, &mut phase, &publisher, &config, &health,
        ));
        serde_json::from_str(&outbox.try_take().expect("an answer")).unwrap()
    }

    #[test]
    fn launcher_commands_are_routed_to_the_launcher_not_to_the_dock_or_settings_state() {
        // No Launcher is installed in a test: the refusal is the Launcher's own, which proves the
        // command reached it (the dock fallback would ask for a target surface, the generic
        // `settings.` branch for the Settings state).
        for (role, method) in [
            (SurfaceRole::Popup, "launcher.home"),
            (SurfaceRole::Popup, "launcher.query"),
            (SurfaceRole::Popup, "launcher.activate"),
            (SurfaceRole::Bar, "launcher.toggle"),
            (SurfaceRole::Dock, "launcher.toggle"),
            (SurfaceRole::Settings, "launcher.toggle"),
            (SurfaceRole::Settings, "settings.launcher.status"),
            (SurfaceRole::Settings, "settings.launcher.check_shortcut"),
        ] {
            let ToUi::Response {
                id: 17,
                error: Some(error),
                ..
            } = answer_as(role, method, json!({ "query": "x", "seq": 1 }))
            else {
                panic!("{method}: expected an error response")
            };
            assert_eq!(error.message, "Launcher unavailable", "{method}");
        }
        // A command outside the role never reaches the Launcher.
        let ToUi::Response {
            error: Some(error), ..
        } = answer_as(SurfaceRole::Bar, "launcher.home", json!({}))
        else {
            panic!("expected an error response")
        };
        assert_eq!(error.code, -32003);
    }

    #[test]
    fn popup_handshake_receives_typed_style_on_its_private_surface() {
        let publisher = Arc::new(Publisher::new());
        let outbox = test_connection(&publisher, 7);
        let config = ServerConfig {
            surfaces: test_layouts([(SurfaceId::internal_popup(), json!({ "type": "popup" }))]),
            roles: HashMap::from([(SurfaceId::internal_popup(), SurfaceRole::Popup)]).into(),
            effect_runtime: None,
            settings_state: None,
        };
        let health = Arc::new(SessionHealth::new([]));
        let generation = health.begin_session();
        let hello = serde_json::to_string(&ToCore::Hello {
            protocol: PROTOCOL_VERSION,
            surface: SurfaceId::internal_popup(),
        })
        .unwrap();
        let mut phase = ConnectionPhase::AwaitHello;
        assert!(handle_incoming(
            &hello, 7, generation, &mut phase, &publisher, &config, &health,
        ));

        let messages: Vec<ToUi> = drain(&outbox)
            .into_iter()
            .map(|message| serde_json::from_str(&message).unwrap())
            .collect();
        assert!(messages.iter().any(|message| matches!(
            message,
            ToUi::Config { surface, .. } if surface["type"] == "popup"
        )));
        assert!(
            messages
                .iter()
                .any(|message| matches!(message, ToUi::Style { .. }))
        );
        assert!(messages.iter().any(|message| matches!(
            message,
            ToUi::Welcome { protocol } if *protocol == PROTOCOL_VERSION
        )));
        assert_eq!(publisher.surface_of(7), Some(SurfaceId::internal_popup()));
    }

    #[test]
    fn public_surface_handshake_receives_effect_tokens_in_its_typed_style() {
        let dir =
            std::env::temp_dir().join(format!("loof-effect-handshake-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let effects = dir.join("effects");
        let outline = effects.join("outline");
        std::fs::create_dir_all(&outline).unwrap();
        std::fs::write(
            outline.join("effect.toml"),
            r#"format = 3
id = "outline"
name = "Outline"
version = "1.0.0"
targets = ["dock"]
zones = ["dock.icon.outline"]

[values]
"dock.motion.wave.scale" = "1.5"
"#,
        )
        .unwrap();
        std::fs::write(
            effects.join("library.toml"),
            r#"format = 1
[[effects]]
effect = "outline"
scope = { kind = "all_docks" }
"#,
        )
        .unwrap();

        let surface = SurfaceId::new_public("dock-main").unwrap();
        let effect_runtime = Arc::new(
            crate::effects::EffectRuntime::open_or_create(
                effects,
                [(surface.clone(), crate::effects::EffectTarget::Dock)],
            )
            .unwrap(),
        );
        let publisher = Arc::new(Publisher::new());
        let outbox = test_connection(&publisher, 9);
        let config = ServerConfig {
            surfaces: test_layouts([(surface.clone(), json!({ "type": "dock" }))]),
            roles: HashMap::from([(surface.clone(), SurfaceRole::Dock)]).into(),
            effect_runtime: Some(effect_runtime),
            settings_state: None,
        };
        let health = Arc::new(SessionHealth::new([surface.clone()]));
        let generation = health.begin_session();
        let hello = serde_json::to_string(&ToCore::Hello {
            protocol: PROTOCOL_VERSION,
            surface,
        })
        .unwrap();
        let mut phase = ConnectionPhase::AwaitHello;
        assert!(handle_incoming(
            &hello, 9, generation, &mut phase, &publisher, &config, &health,
        ));

        let messages = drain(&outbox)
            .into_iter()
            .map(|message| serde_json::from_str::<ToUi>(&message).unwrap())
            .collect::<Vec<_>>();
        assert!(messages.iter().any(|message| matches!(
            message,
            ToUi::Style { style, .. }
                if style
                    .values
                    .values()
                    .any(|resolved| resolved.origin == loof_style::Origin::Effect)
        )));

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `settings.effects.preview` pushes the candidate style to the real surfaces
    /// (here a Dock) and `settings.effects.preview.end` rebroadcasts the persisted style; the Dock
    /// role has no access to these methods.
    #[test]
    fn effects_preview_restyles_the_real_surfaces_and_ends_with_the_persisted_style() {
        let dir = std::env::temp_dir().join(format!(
            "loof-effects-preview-ws-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let settings_state = Arc::new(
            settings::SettingsState::new_at(
                dir.join("gloof.toml"),
                crate::config::Config::default(),
            )
            .unwrap(),
        );
        let runtime = settings_state.effect_runtime().unwrap();
        let dock = runtime
            .surface_ids()
            .into_iter()
            .find(|surface| runtime.slice(surface) == Some(crate::style::Slice::Dock))
            .unwrap();
        let ToUi::SettingsSnapshot { effects, .. } = settings_state.snapshot().unwrap() else {
            panic!("expected Settings snapshot")
        };
        // The bundled Effects are the Theme's: an assignment switched off takes each one
        // over, the way a choice made over the Theme does.
        let disabled = json!(
            effects["effects"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|effect| effect["targets"]
                    .as_array()
                    .is_some_and(|targets| targets.contains(&json!("dock"))))
                .map(|effect| json!({
                    "effect": effect["id"],
                    "enabled": false,
                    "scope": { "kind": "all_docks" }
                }))
                .collect::<Vec<_>>()
        );

        let settings_id = SurfaceId::internal_settings();
        let config = ServerConfig {
            surfaces: test_layouts([
                (settings_id.clone(), json!({ "type": "settings" })),
                (dock.clone(), json!({ "type": "dock" })),
            ]),
            roles: HashMap::from([
                (settings_id.clone(), SurfaceRole::Settings),
                (dock.clone(), SurfaceRole::Dock),
            ])
            .into(),
            effect_runtime: Some(runtime),
            settings_state: Some(settings_state),
        };
        let publisher = Arc::new(Publisher::new());
        let settings_outbox = test_connection(&publisher, 21);
        let dock_outbox = test_connection(&publisher, 22);
        let health = Arc::new(SessionHealth::new([dock.clone()]));
        let hello = |surface: SurfaceId| {
            serde_json::to_string(&ToCore::Hello {
                protocol: PROTOCOL_VERSION,
                surface,
            })
            .unwrap()
        };
        let mut settings_phase = ConnectionPhase::AwaitHello;
        assert!(handle_incoming(
            &hello(settings_id),
            21,
            0,
            &mut settings_phase,
            &publisher,
            &config,
            &health,
        ));
        let dock_generation = health.begin_session();
        let mut dock_phase = ConnectionPhase::AwaitHello;
        assert!(handle_incoming(
            &hello(dock),
            22,
            dock_generation,
            &mut dock_phase,
            &publisher,
            &config,
            &health,
        ));
        let _ = drain(&settings_outbox);
        let handshake: Vec<ToUi> = drain(&dock_outbox)
            .into_iter()
            .map(|message| serde_json::from_str::<ToUi>(&message).unwrap())
            .collect();
        // What a surface receives at the handshake applies at once.
        assert!(
            handshake.iter().any(|message| matches!(
                message,
                ToUi::Config {
                    immediate: true,
                    ..
                }
            )),
            "the handshake Config is immediate"
        );
        let handshake_style = handshake
            .into_iter()
            .find_map(|message| match message {
                ToUi::Style {
                    style,
                    immediate: true,
                } => Some(style),
                ToUi::Style {
                    immediate: false, ..
                } => {
                    panic!("the handshake Style must be immediate")
                }
                _ => None,
            })
            .expect("the Dock handshake carries its style");
        let has_effect = |style: &loof_style::Style| {
            style
                .values
                .values()
                .any(|resolved| resolved.origin == loof_style::Origin::Effect)
        };
        assert!(
            has_effect(&handshake_style),
            "bundled Dock Effects are active"
        );

        let last_dock_push = |outbox: &Outbox| {
            drain(outbox)
                .into_iter()
                .map(|message| serde_json::from_str::<ToUi>(&message).unwrap())
                .filter_map(|message| match message {
                    ToUi::Style { style, immediate } => Some((style, immediate)),
                    _ => None,
                })
                .next_back()
        };
        let last_dock_style = |outbox: &Outbox| last_dock_push(outbox).map(|(style, _)| style);
        let mut send = |id: u64, method: &str, params: serde_json::Value| -> ToUi {
            let command = serde_json::to_string(&ToCore::Command {
                id,
                method: method.to_owned(),
                params,
                target_surface: None,
            })
            .unwrap();
            assert!(handle_incoming(
                &command,
                21,
                0,
                &mut settings_phase,
                &publisher,
                &config,
                &health,
            ));
            serde_json::from_str(&settings_outbox.try_take().expect("a Response")).unwrap()
        };

        let ToUi::Response { result, error, .. } = send(
            1,
            loof_ipc::settings::method::EFFECTS_PREVIEW,
            json!({ "assignments": disabled }),
        ) else {
            panic!("expected a Response")
        };
        assert_eq!(error, None);
        assert_eq!(result.unwrap()["status"], "previewing");
        let previewed = last_dock_style(&dock_outbox).expect("the preview restyles the Dock");
        assert!(!has_effect(&previewed), "the Dock now shows the candidate");

        // The hint rides the message. Without it the host may animate; a live edit says so;
        // the draft still rejects any other unknown key.
        let ToUi::Response { result, .. } = send(
            10,
            loof_ipc::settings::method::EFFECTS_PREVIEW,
            json!({ "assignments": disabled, "immediate": true }),
        ) else {
            panic!("expected a Response")
        };
        assert_eq!(result.unwrap()["status"], "previewing");
        let (_, hint) = last_dock_push(&dock_outbox).expect("the live edit restyles the Dock");
        assert!(hint, "a live edit is immediate");
        let ToUi::Response { result, error, .. } = send(
            11,
            loof_ipc::settings::method::EFFECTS_PREVIEW,
            json!({ "assignments": disabled, "immediate": true, "bogus": 1 }),
        ) else {
            panic!("expected a Response")
        };
        assert!(result.is_none());
        assert_eq!(error.unwrap().code, -32602);
        assert!(last_dock_push(&dock_outbox).is_none());
        let ToUi::Response { result, .. } = send(
            12,
            loof_ipc::settings::method::EFFECTS_PREVIEW_END,
            json!({ "immediate": true }),
        ) else {
            panic!("expected a Response")
        };
        assert_eq!(result.unwrap()["restored"], true);
        let (_, hint) = last_dock_push(&dock_outbox).expect("the end restyles the Dock");
        assert!(hint, "the end of a live edit is immediate");
        let ToUi::Response { result, .. } = send(
            13,
            loof_ipc::settings::method::EFFECTS_PREVIEW,
            json!({ "assignments": disabled }),
        ) else {
            panic!("expected a Response")
        };
        assert_eq!(result.unwrap()["status"], "previewing");
        let (_, hint) = last_dock_push(&dock_outbox).expect("the preview restyles the Dock");
        assert!(!hint, "without the key the host may animate");

        // An invalid draft answers with issues and pushes nothing new.
        let ToUi::Response { result, .. } = send(
            2,
            loof_ipc::settings::method::EFFECTS_PREVIEW,
            json!({ "assignments": [{ "effect": "ghost", "scope": { "kind": "all_docks" } }] }),
        ) else {
            panic!("expected a Response")
        };
        assert_eq!(result.unwrap()["status"], "invalid");
        assert!(last_dock_style(&dock_outbox).is_none());

        let ToUi::Response { result, .. } = send(
            3,
            loof_ipc::settings::method::EFFECTS_PREVIEW_END,
            json!({}),
        ) else {
            panic!("expected a Response")
        };
        assert_eq!(result.unwrap()["restored"], true);
        let restored = last_dock_style(&dock_outbox).expect("the end restyles the Dock");
        assert_eq!(restored, handshake_style, "back to the persisted style");

        // The Dock role cannot drive the preview.
        assert!(!SurfaceRole::Dock.allows_method(loof_ipc::settings::method::EFFECTS_PREVIEW));
        assert!(!SurfaceRole::Dock.allows_method(loof_ipc::settings::method::EFFECTS_PREVIEW_END));
        assert!(SurfaceRole::Settings.allows_method(loof_ipc::settings::method::EFFECTS_PREVIEW));
        assert!(
            SurfaceRole::Settings.allows_method(loof_ipc::settings::method::EFFECTS_PREVIEW_END)
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A `settings.save` payload shaped exactly like settings.js's own wire format —
    /// canonical registry ids end to end, e.g. `dock.items.icon-size`, never a CSS custom-property
    /// name — must (1) persist an **id-keyed** Theme profile on disk (`ThemeLibrary`'s whole API is
    /// id-native since 3c, and `settings.rs` no longer runs any CSS-name↔id translation at its
    /// boundary) and (2) republish a `ToUi::Style` (the core has no file watcher any more to notice
    /// the write on its own; `ws.rs`'s `settings.*` dispatch branch republishes directly after every
    /// successful mutating command) whose value for that same token is visible with the new one,
    /// sourced from `style::Sources.theme` — a `BTreeMap` in memory, never a file (`style.rs` 3b).
    /// The Settings snapshot is one message: it must fit the write bound with room to grow, or every
    /// Settings connection closes on it (525 KiB against a 512 KiB bound). A default
    /// configuration gives the floor; a real one with several surfaces and Themes weighs more.
    #[test]
    fn the_settings_snapshot_fits_the_write_bound_with_room_to_grow() {
        let dir =
            std::env::temp_dir().join(format!("loof-snapshot-size-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let state = settings::SettingsState::new_at(
            dir.join("gloof.toml"),
            crate::config::Config::default(),
        )
        .unwrap();
        let snapshot = serde_json::to_string(&state.snapshot().unwrap()).unwrap();
        assert!(
            snapshot.len() * 8 <= MAX_WRITE_BUFFER_BYTES,
            "a {} byte snapshot leaves too little room under {MAX_WRITE_BUFFER_BYTES}",
            snapshot.len()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn an_id_keyed_save_payload_persists_the_profile_and_republishes_typed_style() {
        let dir =
            std::env::temp_dir().join(format!("loof-save-broadcast-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let state_path = dir.join("gloof.toml");
        let settings_state = Arc::new(
            settings::SettingsState::new_at(state_path, crate::config::Config::default()).unwrap(),
        );

        let ToUi::SettingsSnapshot { appearance, .. } = settings_state.snapshot().unwrap() else {
            panic!("expected Settings snapshot")
        };
        assert_eq!(appearance["library"]["active_theme"], "gloof");

        // Two connections: `settings.*` is forbidden for a Dock role (only the private Settings
        // credential may call it), while the republished `Style` broadcasts to every connection
        // bound to the Dock surface — exactly the split a real Settings window + a real Dock
        // renderer have.
        let settings_id = SurfaceId::internal_settings();
        let dock = SurfaceId::new_public("dock-main").unwrap();
        let config = ServerConfig {
            surfaces: test_layouts([
                (settings_id.clone(), json!({ "type": "settings" })),
                (dock.clone(), json!({ "type": "dock" })),
            ]),
            roles: HashMap::from([
                (settings_id.clone(), SurfaceRole::Settings),
                (dock.clone(), SurfaceRole::Dock),
            ])
            .into(),
            effect_runtime: None,
            settings_state: Some(settings_state),
        };
        let publisher = Arc::new(Publisher::new());
        let settings_outbox = test_connection(&publisher, 11);
        let dock_outbox = test_connection(&publisher, 12);
        let health = Arc::new(SessionHealth::new([dock.clone()]));

        // Generation 0 is the private Settings credential's native, non-session-bound identity
        // (`settings_credential = generation == 0` in `handle_incoming`).
        let settings_generation = 0;
        let settings_hello = serde_json::to_string(&ToCore::Hello {
            protocol: PROTOCOL_VERSION,
            surface: settings_id,
        })
        .unwrap();
        let mut settings_phase = ConnectionPhase::AwaitHello;
        assert!(handle_incoming(
            &settings_hello,
            11,
            settings_generation,
            &mut settings_phase,
            &publisher,
            &config,
            &health,
        ));
        let _settings_handshake = drain(&settings_outbox);

        let dock_generation = health.begin_session();
        let dock_hello = serde_json::to_string(&ToCore::Hello {
            protocol: PROTOCOL_VERSION,
            surface: dock,
        })
        .unwrap();
        let mut dock_phase = ConnectionPhase::AwaitHello;
        assert!(handle_incoming(
            &dock_hello,
            12,
            dock_generation,
            &mut dock_phase,
            &publisher,
            &config,
            &health,
        ));
        let _dock_handshake = drain(&dock_outbox);

        let icon_size_id = crate::theme_keys::id_for_css_name("--icon-size").unwrap();

        let mut send = |id: u64, method: &str, params: serde_json::Value| -> ToUi {
            let command = serde_json::to_string(&ToCore::Command {
                id,
                method: method.to_owned(),
                params,
                target_surface: None,
            })
            .unwrap();
            assert!(handle_incoming(
                &command,
                11,
                settings_generation,
                &mut settings_phase,
                &publisher,
                &config,
                &health,
            ));
            serde_json::from_str(
                &settings_outbox
                    .try_take()
                    .unwrap_or_else(|| panic!("a Response for command {id}")),
            )
            .unwrap()
        };

        // Duplicate `gloof` and activate the copy, so that its composed values feed `style::Sources`
        // without touching the factory Theme.
        let ToUi::Response {
            result: Some(duplicate_result),
            error: None,
            ..
        } = send(
            75,
            loof_ipc::settings::method::THEME_DUPLICATE,
            json!({ "theme_id": "gloof", "name": "My Gloof copy" }),
        )
        else {
            panic!("Theme duplication must succeed")
        };
        let theme_id = duplicate_result["theme_id"].as_str().unwrap().to_owned();
        let theme_revision = duplicate_result["appearance"]["library"]["themes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|theme| theme["id"] == theme_id)
            .unwrap()["revision"]
            .as_str()
            .unwrap()
            .to_owned();
        let ToUi::Response {
            result: Some(_),
            error: None,
            ..
        } = send(
            76,
            loof_ipc::settings::method::THEME_ACTIVATE,
            json!({ "theme_id": theme_id }),
        )
        else {
            panic!("Theme activation must succeed")
        };
        // Both the duplication and the activation above also broadcast a `Style` (any successful
        // `settings.*` command does) — drain them so only the save's own broadcast remains below.
        let _ = drain(&dock_outbox);

        let response = send(
            77,
            "settings.save",
            json!({
                "appearance": {
                    "theme_id": theme_id,
                    "expected_revision": theme_revision,
                    "values": { (icon_size_id): "48px" }
                }
            }),
        );
        let ToUi::Response { id, result, error } = response else {
            panic!("expected a Response, got {response:?}")
        };
        assert_eq!(id, 77);
        assert_eq!(error, None, "save must succeed");
        assert_eq!(result.as_ref().unwrap()["status"], "saved");

        // (1) The on-disk profile is id-keyed, never CSS-named.
        let profile_body =
            std::fs::read_to_string(dir.join("themes").join(format!("{theme_id}.toml"))).unwrap();
        let profile: toml::Value = toml::from_str(&profile_body).unwrap();
        assert_eq!(
            profile["values"][icon_size_id].as_str(),
            Some("48px"),
            "the stored profile must hold the id key `{icon_size_id}`, not `--icon-size`"
        );
        assert!(
            !profile_body.contains("--icon-size"),
            "the stored profile must never contain the legacy CSS name"
        );

        // (2) A `ToUi::Style` was republished to the Dock, without any file watcher, and carries
        // the new value.
        let dock_messages: Vec<ToUi> = drain(&dock_outbox)
            .into_iter()
            .map(|message| serde_json::from_str(&message).unwrap())
            .collect();
        let style_message = dock_messages
            .iter()
            .find(|message| matches!(message, ToUi::Style { .. }))
            .expect("a republished Style after a successful settings.save");
        let ToUi::Style { style, .. } = style_message else {
            unreachable!()
        };
        let resolved = style
            .values
            .get(icon_size_id)
            .unwrap_or_else(|| panic!("Style is missing `{icon_size_id}`"));
        assert_eq!(resolved.value, loof_style::Value::Length(48.));
        assert_eq!(resolved.origin, loof_style::Origin::Theme);
        // A save republishes without the hint (the host may animate it).
        assert!(matches!(
            style_message,
            ToUi::Style {
                immediate: false,
                ..
            }
        ));

        // A Theme preview and its end carry the hint only when the command did.
        let last_hint = |outbox: &Outbox| -> Option<bool> {
            drain(outbox)
                .into_iter()
                .filter_map(
                    |message| match serde_json::from_str::<ToUi>(&message).unwrap() {
                        ToUi::Style { immediate, .. } => Some(immediate),
                        _ => None,
                    },
                )
                .next_back()
        };
        for (id, method, immediate, params) in [
            (
                90,
                loof_ipc::settings::method::THEME_PREVIEW,
                false,
                json!({ "theme_id": theme_id, "values": { (icon_size_id): "52px" } }),
            ),
            (
                91,
                loof_ipc::settings::method::THEME_PREVIEW,
                true,
                json!({ "theme_id": theme_id, "values": { (icon_size_id): "56px" }, "immediate": true }),
            ),
            (
                92,
                loof_ipc::settings::method::THEME_PREVIEW_END,
                true,
                json!({ "immediate": true }),
            ),
            (
                93,
                loof_ipc::settings::method::THEME_PREVIEW,
                false,
                json!({ "theme_id": theme_id, "values": { (icon_size_id): "52px" } }),
            ),
            (
                94,
                loof_ipc::settings::method::THEME_PREVIEW_END,
                false,
                json!({}),
            ),
        ] {
            let ToUi::Response { error, .. } = send(id, method, params) else {
                panic!("expected a Response")
            };
            assert_eq!(error, None, "{method}");
            assert_eq!(
                last_hint(&dock_outbox),
                Some(immediate),
                "{method} (command {id})"
            );
        }

        // (3) "Dock › Icon treatment" acts on the Dock's app icons: a value of the object
        // (`dock.app-icons.*`, as the editor writes it) arrives in the style published to the Dock
        // under the `dock.modules.applications.icons.*` tokens that the host reads.
        let revision = result.as_ref().unwrap()["appearance_revision"]
            .as_str()
            .unwrap()
            .to_owned();
        let response = send(
            78,
            "settings.save",
            json!({
                "appearance": {
                    "theme_id": theme_id,
                    "expected_revision": revision,
                    "values": {
                        (icon_size_id): "48px",
                        "dock.app-icons.enabled": "1",
                        "dock.app-icons.tint": "73",
                        "dock.app-icons.saturation": "41"
                    }
                }
            }),
        );
        let ToUi::Response { error, .. } = response else {
            panic!("expected a Response, got {response:?}")
        };
        assert_eq!(error, None, "the second save must succeed");
        let dock_messages: Vec<ToUi> = drain(&dock_outbox)
            .into_iter()
            .map(|message| serde_json::from_str(&message).unwrap())
            .collect();
        let ToUi::Style { style, .. } = dock_messages
            .iter()
            .find(|message| matches!(message, ToUi::Style { .. }))
            .expect("a republished Style after the second save")
        else {
            unreachable!()
        };
        for (field, expected) in [("enabled", 1.), ("tint", 73.), ("saturation", 41.)] {
            let id = format!("dock.modules.applications.icons.{field}");
            assert_eq!(
                style.get(&id),
                Some(loof_style::Value::Number(expected)),
                "{id} must follow dock.app-icons.{field}"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `settings.theme.restore` is reserved to the Settings role and, applied to the
    /// active Theme, rebroadcasts the persisted style to the real surfaces (exact return to the
    /// shipped preset).
    #[test]
    fn restoring_the_active_bundled_theme_republishes_its_original_style() {
        let dir = std::env::temp_dir().join(format!(
            "loof-restore-broadcast-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let settings_state = Arc::new(
            settings::SettingsState::new_at(
                dir.join("gloof.toml"),
                crate::config::Config::default(),
            )
            .unwrap(),
        );
        let settings_id = SurfaceId::internal_settings();
        let dock = SurfaceId::new_public("dock-main").unwrap();
        let config = ServerConfig {
            surfaces: test_layouts([
                (settings_id.clone(), json!({ "type": "settings" })),
                (dock.clone(), json!({ "type": "dock" })),
            ]),
            roles: HashMap::from([
                (settings_id.clone(), SurfaceRole::Settings),
                (dock.clone(), SurfaceRole::Dock),
            ])
            .into(),
            effect_runtime: None,
            settings_state: Some(settings_state),
        };
        let publisher = Arc::new(Publisher::new());
        let settings_outbox = test_connection(&publisher, 31);
        let dock_outbox = test_connection(&publisher, 32);
        let health = Arc::new(SessionHealth::new([dock.clone()]));
        let hello = |surface: SurfaceId| {
            serde_json::to_string(&ToCore::Hello {
                protocol: PROTOCOL_VERSION,
                surface,
            })
            .unwrap()
        };
        let mut settings_phase = ConnectionPhase::AwaitHello;
        assert!(handle_incoming(
            &hello(settings_id),
            31,
            0,
            &mut settings_phase,
            &publisher,
            &config,
            &health,
        ));
        let dock_generation = health.begin_session();
        let mut dock_phase = ConnectionPhase::AwaitHello;
        assert!(handle_incoming(
            &hello(dock),
            32,
            dock_generation,
            &mut dock_phase,
            &publisher,
            &config,
            &health,
        ));
        let _ = drain(&settings_outbox);
        let _ = drain(&dock_outbox);

        let last_dock_style = |outbox: &Outbox| {
            drain(outbox)
                .into_iter()
                .map(|message| serde_json::from_str::<ToUi>(&message).unwrap())
                .filter_map(|message| match message {
                    ToUi::Style { style, .. } => Some(style),
                    _ => None,
                })
                .next_back()
        };
        let mut send = |id: u64, method: &str, params: serde_json::Value| -> ToUi {
            let command = serde_json::to_string(&ToCore::Command {
                id,
                method: method.to_owned(),
                params,
                target_surface: None,
            })
            .unwrap();
            assert!(handle_incoming(
                &command,
                31,
                0,
                &mut settings_phase,
                &publisher,
                &config,
                &health,
            ));
            serde_json::from_str(&settings_outbox.try_take().expect("a Response")).unwrap()
        };

        // Activate the bundled `nord`, remember its style, edit it (a different primary), restore.
        let ToUi::Response {
            result: Some(activated),
            error: None,
            ..
        } = send(
            1,
            loof_ipc::settings::method::THEME_ACTIVATE,
            json!({ "theme_id": "nord" }),
        )
        else {
            panic!("activation must succeed")
        };
        let nord_revision = activated["appearance"]["library"]["themes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|theme| theme["id"] == "nord")
            .unwrap()["revision"]
            .as_str()
            .unwrap()
            .to_owned();
        let original_style = last_dock_style(&dock_outbox).expect("activation restyles the Dock");
        let ToUi::Response { error: None, .. } = send(
            2,
            loof_ipc::settings::method::SAVE,
            json!({ "appearance": {
                "theme_id": "nord",
                "expected_revision": nord_revision,
                "values": { "palette.primary.500": "#123456" }
            } }),
        ) else {
            panic!("the save must succeed")
        };
        let edited_style = last_dock_style(&dock_outbox).expect("the save restyles the Dock");
        assert_ne!(edited_style, original_style);

        let ToUi::Response { result, error, .. } = send(
            3,
            loof_ipc::settings::method::THEME_RESTORE,
            json!({ "theme_id": "nord" }),
        ) else {
            panic!("expected a Response")
        };
        assert_eq!(error, None);
        let result = result.unwrap();
        assert_eq!(result["status"], "restored");
        assert_eq!(result["theme_id"], "nord");
        assert_eq!(result["appearance"]["library"]["active_theme"], "nord");
        let restored_style = last_dock_style(&dock_outbox).expect("the restore restyles the Dock");
        assert_eq!(restored_style, original_style, "back to the shipped preset");

        // A second restore is refused and pushes nothing.
        let ToUi::Response { error, .. } = send(
            4,
            loof_ipc::settings::method::THEME_RESTORE,
            json!({ "theme_id": "nord" }),
        ) else {
            panic!("expected a Response")
        };
        assert_eq!(error.unwrap().code, -32602);
        assert!(last_dock_style(&dock_outbox).is_none());

        // Settings only.
        assert!(SurfaceRole::Settings.allows_method(loof_ipc::settings::method::THEME_RESTORE));
        assert!(!SurfaceRole::Dock.allows_method(loof_ipc::settings::method::THEME_RESTORE));
        assert!(!SurfaceRole::Bar.allows_method(loof_ipc::settings::method::THEME_RESTORE));
        assert!(!SurfaceRole::Popup.allows_method(loof_ipc::settings::method::THEME_RESTORE));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_credential_is_role_bound_and_receives_only_its_snapshot() {
        let settings_id = SurfaceId::internal_settings();
        let bar_id = SurfaceId::new_public("bar").unwrap();
        let state_path = std::env::temp_dir().join(format!(
            "loof-settings-ws-test-{}-{}.toml",
            std::process::id(),
            8
        ));
        let settings_state = Arc::new(
            settings::SettingsState::new_at(state_path.clone(), crate::config::Config::default())
                .unwrap(),
        );
        let snapshot = settings_state.snapshot().unwrap();
        let config = ServerConfig {
            surfaces: test_layouts([
                (settings_id.clone(), json!({ "type": "settings" })),
                (bar_id.clone(), json!({ "type": "bar" })),
            ]),
            roles: HashMap::from([
                (settings_id.clone(), SurfaceRole::Settings),
                (bar_id.clone(), SurfaceRole::Bar),
            ])
            .into(),
            effect_runtime: None,
            settings_state: Some(settings_state),
        };
        let publisher = Arc::new(Publisher::new());
        let outbox = test_connection(&publisher, 8);
        let health = Arc::new(SessionHealth::new([bar_id.clone()]));

        let hello = serde_json::to_string(&ToCore::Hello {
            protocol: PROTOCOL_VERSION,
            surface: settings_id.clone(),
        })
        .unwrap();
        let mut phase = ConnectionPhase::AwaitHello;
        assert!(handle_incoming(
            &hello, 8, 0, &mut phase, &publisher, &config, &health,
        ));
        assert_eq!(phase, ConnectionPhase::Ready(SurfaceRole::Settings));
        let messages: Vec<ToUi> = drain(&outbox)
            .into_iter()
            .map(|message| serde_json::from_str(&message).unwrap())
            .collect();
        assert!(messages.contains(&snapshot));
        assert!(
            !messages
                .iter()
                .any(|message| matches!(message, ToUi::Config { .. } | ToUi::Style { .. }))
        );

        let ui_generation = health.begin_session();
        let mut ui_phase = ConnectionPhase::AwaitHello;
        assert!(!handle_incoming(
            &hello,
            9,
            ui_generation,
            &mut ui_phase,
            &publisher,
            &config,
            &health,
        ));
        let _ = std::fs::remove_file(state_path);

        let bar_hello = serde_json::to_string(&ToCore::Hello {
            protocol: PROTOCOL_VERSION,
            surface: bar_id,
        })
        .unwrap();
        let mut settings_phase = ConnectionPhase::AwaitHello;
        assert!(!handle_incoming(
            &bar_hello,
            10,
            0,
            &mut settings_phase,
            &publisher,
            &config,
            &health,
        ));
    }

    #[test]
    fn only_the_private_popup_can_target_a_configured_owner_surface() {
        let config = ServerConfig {
            surfaces: test_layouts([
                (SurfaceId::new_public("dock-left").unwrap(), json!({})),
                (SurfaceId::new_public("bar-top").unwrap(), json!({})),
                (SurfaceId::internal_popup(), json!({ "type": "popup" })),
            ]),
            roles: HashMap::from([
                (
                    SurfaceId::new_public("dock-left").unwrap(),
                    SurfaceRole::Dock,
                ),
                (SurfaceId::new_public("bar-top").unwrap(), SurfaceRole::Bar),
                (SurfaceId::internal_popup(), SurfaceRole::Popup),
            ])
            .into(),
            effect_runtime: None,
            settings_state: None,
        };
        let popup = SurfaceId::internal_popup();
        let left = SurfaceId::new_public("dock-left").unwrap();
        let bar = SurfaceId::new_public("bar-top").unwrap();
        let right = SurfaceId::new_public("dock-right").unwrap();
        let missing = SurfaceId::new_public("missing").unwrap();
        assert_eq!(
            dock_command_surface(Some(&popup), Some(&left), &config).unwrap(),
            left
        );
        // The menu of a Bar's application pins on that Bar.
        assert_eq!(
            dock_command_surface(Some(&popup), Some(&bar), &config).unwrap(),
            bar
        );
        assert!(dock_command_surface(Some(&popup), None, &config).is_err());
        assert!(dock_command_surface(Some(&popup), Some(&missing), &config).is_err());
        assert!(dock_command_surface(Some(&popup), Some(&popup), &config).is_err());
        assert_eq!(
            dock_command_surface(Some(&right), Some(&left), &config).unwrap(),
            right
        );
    }

    /// The router (`typed_style`) and the Effects watcher (`typed_styles`) compose a
    /// surface's style through one function, so the second never overwrites the first with a style
    /// that forgot the layer of the instance.
    #[test]
    fn the_router_and_the_effects_watcher_push_the_same_style_for_an_instance() {
        let dir = std::env::temp_dir().join(format!("loof-two-producers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut cfg = crate::config::Config::default();
        let mut side = cfg.surfaces[0].clone();
        side.name = "side".to_owned();
        cfg.surfaces.push(side);
        let path = dir.join("gloof.toml");
        crate::config::write_atomic(&path, &crate::config::serialize_document(&cfg).unwrap())
            .unwrap();
        let state = Arc::new(settings::SettingsState::new_at(path, cfg).unwrap());
        // Two Status bars that differ by a layer.
        let saved = state
            .handle_command(
                loof_ipc::settings::method::SAVE,
                &json!({ "layers": { "side-layer": {
                    "name": "side",
                    "targets": ["side"],
                    "values": { "bar.background.grain.opacity": "0.4" }
                } } }),
            )
            .unwrap();
        assert_eq!(saved["status"], "saved", "{saved}");

        let (bar, side, dock) = (
            SurfaceId::new_public("bar").unwrap(),
            SurfaceId::new_public("side").unwrap(),
            SurfaceId::new_public("dock").unwrap(),
        );
        let config = ServerConfig {
            surfaces: test_layouts([]),
            roles: HashMap::from([
                (bar.clone(), SurfaceRole::Bar),
                (side.clone(), SurfaceRole::Bar),
                (dock.clone(), SurfaceRole::Dock),
            ])
            .into(),
            effect_runtime: state.effect_runtime(),
            settings_state: Some(state.clone()),
        };
        let routed = |surface: &SurfaceId| typed_style(&config, surface).expect("a style");
        let snapshot = state.style_snapshot();
        let watched = crate::effects::typed_styles(
            config
                .effect_runtime
                .as_deref()
                .expect("the Effect runtime"),
            snapshot.as_ref(),
        );
        for surface in [&bar, &side, &dock] {
            assert_eq!(
                watched.get(surface),
                Some(&routed(surface)),
                "{surface}: the two producers agree"
            );
        }
        // And the layer is in it: the styled Bar differs from the other one by that setting.
        let opacity = |style: &loof_style::Style| style.get("bar.background.grain.opacity");
        assert_ne!(opacity(&routed(&side)), opacity(&routed(&bar)));
        assert_eq!(
            opacity(&routed(&side)),
            Some(loof_style::Value::Number(0.4))
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
