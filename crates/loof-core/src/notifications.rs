//! Notifications adapter: plugs the native [`loof_winsys::notifications`]
//! into the [`loof_ipc::notifications`] protocol.
//!
//! A dedicated thread initializes COM, requests access, publishes a complete `Snapshot` on the
//! [`ipc::TOPIC_NOTIFICATIONS`] topic on every change (`NotificationChanged`), and routes the
//! `dismiss` command. Independent of UI restarts (like the systray/dock). A denied access is a
//! **state** (the widget degrades), never a failure.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, mpsc};
use std::time::{Duration, Instant};

use loof_ipc::RpcError;
use loof_ipc::notifications::{self as ipc, AccessStatus, NotificationItem, NotificationsEvent};
use loof_winsys::notifications as sys;
use serde_json::{Value, json};
use windows::Win32::System::Com::COINIT_MULTITHREADED;

use crate::publisher::Publisher;
use crate::service_supervisor::{ComApartment, ServiceContext, ServiceSupervisor};

/// Tells the notifications thread that a native command has just modified the list. The signal is
/// deliberately coalesced by the publisher: re-reading all notifications after each cross
/// would serialize a burst of dismisses in the WebSocket thread and make the action very slow.
static REFRESH: LazyLock<Mutex<Option<mpsc::SyncSender<()>>>> = LazyLock::new(|| Mutex::new(None));

pub(crate) fn request_refresh() {
    COMMANDED.store(true, Ordering::Relaxed);
    wake_refresh();
}

/// A command or a subscription asks for a republication, even without an id change.
static COMMANDED: AtomicBool = AtomicBool::new(false);

fn wake_refresh() {
    if let Some(tx) = REFRESH.lock().ok().and_then(|value| value.clone()) {
        let _ = tx.try_send(());
    }
}

/// End of the window in which the writes to the notifications database come from our own
/// reads: the WPN service writes its database on every read of the listener.
static STORE_ECHO_UNTIL: Mutex<Option<Instant>> = Mutex::new(None);

fn store_echo(until: Instant) {
    if let Ok(mut echo) = STORE_ECHO_UNTIL.lock() {
        *echo = Some(until);
    }
}

fn is_store_echo() -> bool {
    STORE_ECHO_UNTIL
        .lock()
        .ok()
        .and_then(|echo| *echo)
        .is_some_and(|until| Instant::now() < until)
}

/// Reads the listener, marking the database writes that the read causes as an echo.
fn quietly<T>(read: impl FnOnce() -> T) -> T {
    store_echo(Instant::now() + Duration::from_secs(3600));
    let value = read();
    store_echo(Instant::now() + STORE_ECHO);
    value
}

fn read_notifications() -> Vec<sys::NotifInfo> {
    quietly(sys::list)
}

/// Watches the database of the Windows notification service: any write that is not the echo
/// of a read signals an addition or a removal. `None` if the database cannot be found. The watcher
/// sleeps while nothing is written (`notify` woke up ten times a second).
fn watch_store() -> Option<loof_winsys::dir_watch::DirWatcher> {
    let dir = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
        .join("Microsoft")
        .join("Windows")
        .join("Notifications");
    loof_winsys::dir_watch::DirWatcher::watch("loof-notifications-store", &dir, false, |paths| {
        if touches_store(&paths) && !is_store_echo() {
            wake_refresh();
        }
    })
    .ok()
}

/// Whether a batch of changes concerns the notifications database. A batch the system could not
/// name (an empty one) may concern it too.
fn touches_store(paths: &[std::path::PathBuf]) -> bool {
    paths.is_empty()
        || paths.iter().any(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("wpndatabase"))
        })
}

/// A read of the listener costs ~8 s of RPC to the WPN service for 27 notifications (18 Dec.), and
/// this service writes its database on every read. We therefore only re-read on a signal: command,
/// subscription, or database write outside an echo. Polling remains only as a fallback:
/// every 5 min when the database is watched, every 5 s otherwise.
const SAFETY_POLL: Duration = Duration::from_secs(300);
const POLL: Duration = Duration::from_secs(5);
/// Maximum wait step between two heartbeats of the service.
const HEARTBEAT: Duration = Duration::from_secs(2);
/// Database writes still attributed to our read after its end.
const STORE_ECHO: Duration = Duration::from_millis(1500);

/// Request to re-check the access right away: the user has just opened the Windows setting.
static ACCESS_CHECK: AtomicBool = AtomicBool::new(false);

/// Polling of the access when not granted: slow at rest, fast after the setting is opened, while
/// the user flips the switch.
const ACCESS_IDLE: Duration = Duration::from_secs(30);
const ACCESS_WATCH: Duration = Duration::from_secs(2);
const ACCESS_WATCH_FOR: Duration = Duration::from_secs(120);

/// Wakes the access polling and makes it fast for [`ACCESS_WATCH_FOR`].
pub fn watch_access() {
    ACCESS_CHECK.store(true, Ordering::Relaxed);
}

/// Maps a native notification to the protocol item. Icon deferred in v1.
fn to_item(n: sys::NotifInfo) -> NotificationItem {
    NotificationItem {
        id: n.id,
        app: n.app_key,
        launchable: !n.launch_aumid.trim().is_empty(),
        app_name: n.app_name,
        title: n.title,
        body: n.body,
        icon: None,
    }
}

fn access_to_ipc(k: sys::AccessKind) -> AccessStatus {
    match k {
        sys::AccessKind::Granted => AccessStatus::Granted,
        sys::AccessKind::Denied => AccessStatus::Denied,
        sys::AccessKind::Unspecified => AccessStatus::Unspecified,
    }
}

/// Payload of a complete `Snapshot`, with the ids it carries. Real list if the access is granted,
/// otherwise empty (the widget then shows a prompt to enable the privacy setting). The loop starts
/// from these ids instead of reading the listener a second time (2 to 3 s of RPC each, right after
/// every start).
fn snapshot_and_ids(access: AccessStatus) -> (Value, Vec<u32>) {
    let items = if access == AccessStatus::Granted {
        read_notifications()
    } else {
        Vec::new()
    };
    let ids = items.iter().map(|n| n.id).collect();
    (snapshot_of(access, items), ids)
}

fn snapshot_of(access: AccessStatus, items: Vec<sys::NotifInfo>) -> Value {
    let items = items.into_iter().map(to_item).collect();
    NotificationsEvent::Snapshot { access, items }.to_payload()
}

/// Starts the notifications provider (dedicated thread, independent of UI restarts). Publishes on
/// `notifications`; the [`Publisher`] replays the last snapshot when a bar subscribes.
pub fn register_notifications_publisher(
    supervisor: &mut ServiceSupervisor,
    publisher: Arc<Publisher>,
) {
    supervisor.spawn("notifications", move |context| {
        run_notifications_publisher(context, publisher.clone())
    });
}

fn run_notifications_publisher(
    context: ServiceContext,
    publisher: Arc<Publisher>,
) -> Result<(), String> {
    // SAFETY: WinRT requires a COM apartment on this thread. MTA is enough (no consent
    // dialog for a desktop app — the grant goes through the privacy setting).
    let _com = ComApartment::initialize(COINIT_MULTITHREADED)?;
    let mut access = access_to_ipc(sys::request_access());
    // Initial snapshot → a bar that subscribes immediately receives the state (or the prompt if
    // denied).
    let (snapshot, mut last) = snapshot_and_ids(access);
    publisher.publish(ipc::TOPIC_NOTIFICATIONS, snapshot);

    let mut watch_until: Option<Instant> = None;
    if access != AccessStatus::Granted {
        eprintln!("[loof-core] notifications: access not granted ({access:?}), polling on hold");
    }
    while access != AccessStatus::Granted {
        let watching = watch_until.is_some_and(|until| Instant::now() < until);
        let period = if watching { ACCESS_WATCH } else { ACCESS_IDLE };
        // Wait in one-second steps: opening the setting interrupts it.
        let started = Instant::now();
        while started.elapsed() < period {
            if !context.wait(Duration::from_secs(1)) {
                return Ok(());
            }
            context.heartbeat();
            if ACCESS_CHECK.swap(false, Ordering::Relaxed) {
                watch_until = Some(Instant::now() + ACCESS_WATCH_FOR);
                break;
            }
        }
        let now = access_to_ipc(sys::request_access());
        if now != access || !watching {
            access = now;
            let (snapshot, ids) = snapshot_and_ids(access);
            last = ids;
            publisher.publish(ipc::TOPIC_NOTIFICATIONS, snapshot);
        }
    }

    // Commands are executed by the WS threads, but only this loop re-reads and publishes the
    // complete collection. It can thus group a burst and keep `last` up to date.
    let (refresh_tx, refresh_rx) = mpsc::sync_channel(1);
    if let Ok(mut refresh) = REFRESH.lock() {
        *refresh = Some(refresh_tx);
    }

    // `NotificationChanged` is refused outside a package (0x80070490): the service's database
    // serves as the signal. A command or a subscription wakes the loop and a short debounce groups
    // close deletions. Without a subscriber (bar asleep or without a module), nothing is read.
    let store = watch_store();
    if store.is_none() {
        eprintln!("[loof-core] notifications: database not found, polling every {POLL:?}");
    }
    let period = if store.is_some() { SAFETY_POLL } else { POLL };
    let mut read_at = Instant::now();
    while !context.is_stopping() {
        context.heartbeat();
        // Wait in HEARTBEAT steps: the supervisor considers the service frozen beyond that.
        let due = period.saturating_sub(read_at.elapsed());
        match refresh_rx.recv_timeout(due.min(HEARTBEAT)) {
            Err(mpsc::RecvTimeoutError::Timeout) if read_at.elapsed() < period => continue,
            Ok(()) => {
                // Wait for a brief silence, then drain the signals that already arrived. A long
                // burst stays bounded: the delay is not pushed back at each message.
                if !context.wait(Duration::from_millis(75)) {
                    break;
                }
                while refresh_rx.try_recv().is_ok() {}
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err("notification refresh mailbox disconnected".into());
            }
        }
        read_at = Instant::now();
        let commanded = COMMANDED.swap(false, Ordering::Relaxed);
        if !commanded && !publisher.has_subscribers(ipc::TOPIC_NOTIFICATIONS) {
            continue;
        }
        // Without a command, only a change of ids is published: the ids are read first, half as
        // costly as the complete list. A database write is often the late echo of our own read,
        // and then it costs no complete read either.
        if !commanded && quietly(sys::active_ids) == last {
            continue;
        }
        let items = read_notifications();
        let ids: Vec<u32> = items.iter().map(|n| n.id).collect();
        if commanded || ids != last {
            last = ids;
            publisher.publish(
                ipc::TOPIC_NOTIFICATIONS,
                snapshot_of(AccessStatus::Granted, items),
            );
        }
    }
    if let Ok(mut refresh) = REFRESH.lock() {
        *refresh = None;
    }
    Ok(())
}

/// What a click on a notification of the system center does.
#[derive(Debug, PartialEq, Eq)]
enum Activation {
    /// One of gloof's own: Settings opens on this page, like the button of the toast.
    OpenSettings(&'static str),
    /// Any other: its source opens as a click on it in Windows would (its URI, its app's
    /// activator, a system page, or its application by AUMID).
    Source(String),
}

/// The activation of a notification shown under `aumid` with `title`, or `None` when nothing can be
/// opened. gloof's own identity has no shortcut, so launching it would lead nowhere.
fn activation_of(aumid: &str, title: &str) -> Option<Activation> {
    if crate::theme_update_notice::is_notice(aumid, title) {
        return Some(Activation::OpenSettings(crate::theme_update_notice::ROUTE));
    }
    let aumid = aumid.trim();
    (!aumid.is_empty()).then(|| Activation::Source(aumid.to_owned()))
}

/// Executes a notifications command (UI → core): single removal, complete clearing, or opening.
/// `open_settings` runs `system.open_settings` with its params, for gloof's own notifications.
pub fn handle_command(
    method: &str,
    params: &Value,
    open_settings: impl FnOnce(&Value) -> Result<Value, RpcError>,
) -> Result<Value, RpcError> {
    match method {
        ipc::method::DISMISS => {
            let r: ipc::DismissRef =
                serde_json::from_value(params.clone()).map_err(|e| RpcError {
                    code: -32602,
                    message: format!("invalid params: {e}"),
                })?;
            sys::dismiss(r.id).map_err(|e| RpcError {
                code: -32000,
                message: format!("dismiss failed: {e}"),
            })?;
            request_refresh();
            Ok(json!("ok"))
        }
        ipc::method::CLEAR => {
            sys::clear().map_err(|e| RpcError {
                code: -32000,
                message: format!("clear failed: {e}"),
            })?;
            request_refresh();
            Ok(json!("ok"))
        }
        ipc::method::ACTIVATE => {
            let r: ipc::ActivateRef =
                serde_json::from_value(params.clone()).map_err(|e| RpcError {
                    code: -32602,
                    message: format!("invalid params: {e}"),
                })?;
            // Resolve the opaque notification id against the system's live notifications to get
            // its source: the renderer never supplies an AUMID, a URI or an argument, so a
            // compromised popup cannot turn this into a general "launch anything" primitive. An id
            // no longer live (already dismissed, or fabricated) or without a
            // source is rejected. This id alone is read: listing the whole center first delayed
            // every click by ~8 s with 27 notifications.
            let started = Instant::now();
            let activation = quietly(|| sys::get(r.id))
                .and_then(|n| activation_of(&n.launch_aumid, &n.title))
                .ok_or_else(|| RpcError {
                    code: -32602,
                    message: format!("notification {} not found or cannot be launched", r.id),
                })?;
            match activation {
                Activation::OpenSettings(route) => open_settings(&json!({ "route": route })),
                Activation::Source(aumid) => {
                    let resolved = started.elapsed();
                    let opened = loof_winsys::toast_source::open(r.id, &aumid);
                    log_slow_activation(&aumid, resolved, started.elapsed());
                    opened.map_err(|message| RpcError {
                        code: -32001,
                        message: format!("could not open the notification's source: {message}"),
                    })?;
                    Ok(json!("ok"))
                }
            }
        }
        other => Err(RpcError {
            code: -32601,
            message: format!("unknown notifications method: {other}"),
        }),
    }
}

/// A click that takes longer than this to hand over to the app is logged with its steps.
const SLOW_ACTIVATION: Duration = Duration::from_millis(500);

/// Logs a slow click on a notification: time to resolve it, then to open its source.
fn log_slow_activation(aumid: &str, resolved: Duration, total: Duration) {
    if total >= SLOW_ACTIVATION {
        eprintln!(
            "[loof-core] notification click took {total:?} ({resolved:?} to resolve, {:?} to \
             open {aumid})",
            total.saturating_sub(resolved)
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only the database's own files, or changes the system could not name, wake the read.
    #[test]
    fn only_the_database_or_an_unnamed_change_concerns_the_store() {
        let dir = std::path::Path::new(r"C:\Users\u\AppData\Local\Microsoft\Windows\Notifications");
        assert!(touches_store(&[dir.join("wpndatabase.db-wal")]));
        assert!(touches_store(&[
            dir.join("other.tmp"),
            dir.join("wpndatabase.db")
        ]));
        assert!(!touches_store(&[dir.join("wpnidm"), dir.join("other.tmp")]));
        assert!(touches_store(&[]));
    }

    #[test]
    fn the_theme_updates_notice_opens_settings_on_updates() {
        assert_eq!(
            activation_of(loof_winsys::toast::AUMID, "Theme updates"),
            Some(Activation::OpenSettings("updates"))
        );
    }

    #[test]
    fn another_notification_opens_its_source() {
        assert_eq!(
            activation_of(
                "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App",
                "Theme updates"
            ),
            Some(Activation::Source(
                "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App".to_owned()
            ))
        );
    }

    #[test]
    fn a_notification_without_a_source_cannot_be_opened() {
        assert_eq!(activation_of("  ", "Anything"), None);
    }
}
