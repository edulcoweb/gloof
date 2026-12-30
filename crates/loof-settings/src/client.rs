//! Core client for GPUI Settings: a local WebSocket connection on a dedicated thread, without
//! GPUI (testable against a fake server).
//!
//! The contract is that of the old Settings (`settings.js`, `connect()`): `hello` with the surface
//! `__loof_internal_settings__` (`SurfaceId::internal_settings`), `welcome`, then
//! `settings_snapshot`, `event`s and `response`s to the commands (`id`, `result` or
//! `error {code, message}`). The types come from `loof-ipc`.
//!
//! The connection is held by a supervisor: it rereads the ticket before each attempt, so a
//! restarted core (new port, new token, new PID) is rejoined with no further gesture. Calls in
//! flight when the connection is lost fail at once ([`CallError::Disconnected`]); a call issued
//! while disconnected fails the same way. Nothing is replayed.

use std::collections::HashMap;
use std::future::Future;
use std::net::{SocketAddr, TcpStream};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures::channel::oneshot;
use loof_ipc::settings::ConnectionTicket;
use loof_ipc::{PROTOCOL_VERSION, RpcError, SurfaceId, ToCore, ToUi};
use serde_json::Value;
use tungstenite::{Message, WebSocket};

/// Timeout of a call without a response, to the precision of the supervisor tick.
pub const DEFAULT_CALL_TIMEOUT: Duration = Duration::from_secs(5);

const RECONNECT_DELAY: Duration = Duration::from_millis(500);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
/// The write thread wakes up at this tick at the latest to put deadlines on the calls.
const TICK: Duration = Duration::from_millis(250);

/// Ticket source, reread on each connection attempt.
pub type TicketSource = Box<dyn FnMut() -> Result<ConnectionTicket, String> + Send>;

/// Content of the core's `settings_snapshot`. The blocks stay in JSON: the Rust model of Settings
/// will interpret them.
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub revision: String,
    pub config: Value,
    pub registry: Value,
    pub appearance: Value,
    pub monitors: Value,
    pub effects: Value,
    pub modules: Value,
    /// How the core read `gloof.toml`.
    pub config_load: loof_ipc::settings::ConfigLoad,
}

/// What the client reports to the application.
#[derive(Debug, Clone, PartialEq)]
pub enum Notice {
    /// Ticket read, connection in progress.
    Connecting,
    /// `welcome` received from the core whose ticket this is.
    Connected(ConnectionTicket),
    Snapshot(Box<Snapshot>),
    Event {
        topic: String,
        seq: u64,
        payload: Value,
    },
    /// Connection impossible or lost; a new attempt follows.
    Disconnected(String),
}

/// Failure of an RPC call.
#[derive(Debug, Clone, PartialEq)]
pub enum CallError {
    /// No connection, or connection lost before the answer.
    Disconnected,
    /// The core did not answer in time.
    Timeout,
    /// The core refused the command.
    Rejected(RpcError),
}

impl std::fmt::Display for CallError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Disconnected => formatter.write_str("Core disconnected"),
            Self::Timeout => formatter.write_str("Core timeout"),
            Self::Rejected(error) => write!(formatter, "{} ({})", error.message, error.code),
        }
    }
}

impl std::error::Error for CallError {}

type Reply = Result<Value, CallError>;

struct Call {
    method: String,
    params: Value,
    timeout: Duration,
    reply: oneshot::Sender<Reply>,
}

enum Control {
    Call(Call),
    /// Wakes up the write thread (read finished).
    Wake,
}

/// Handle for calling the core; clones freely.
#[derive(Clone)]
pub struct Client {
    control: Sender<Control>,
}

impl Client {
    /// Asynchronous RPC call with the default timeout.
    pub fn call(
        &self,
        method: &str,
        params: Value,
    ) -> impl Future<Output = Result<Value, CallError>> + use<> {
        self.call_with_timeout(method, params, DEFAULT_CALL_TIMEOUT)
    }

    /// Asynchronous RPC call: the core's answer (`result`), or the failure. The request goes out on
    /// the first turn of the connection thread, not at the call of this function.
    pub fn call_with_timeout(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> impl Future<Output = Result<Value, CallError>> + use<> {
        let (reply, response) = oneshot::channel();
        let sent = self.control.send(Control::Call(Call {
            method: method.to_owned(),
            params,
            timeout,
            reply,
        }));
        async move {
            if sent.is_err() {
                return Err(CallError::Disconnected);
            }
            response.await.unwrap_or(Err(CallError::Disconnected))
        }
    }
}

/// Starts the connection supervisor. It stops when the notification receiver is dropped.
pub fn spawn(source: TicketSource) -> (Client, UnboundedReceiver<Notice>) {
    let (notices, receiver) = unbounded();
    let (control, requests) = mpsc::channel();
    let wake = control.clone();
    std::thread::Builder::new()
        .name("loof-settings-core-link".into())
        .spawn(move || supervise(source, &notices, &requests, &wake))
        .expect("core link thread");
    (Client { control }, receiver)
}

fn supervise(
    mut source: TicketSource,
    notices: &UnboundedSender<Notice>,
    requests: &Receiver<Control>,
    wake: &Sender<Control>,
) {
    let mut last_failure: Option<String> = None;
    loop {
        if notices.is_closed() {
            return;
        }
        let failure = match source() {
            Err(reason) => reason,
            Ok(ticket) => {
                last_failure = None;
                let _ = notices.unbounded_send(Notice::Connecting);
                match run_connection(&ticket, notices, requests, wake) {
                    Ok(()) => return, // nobody is listening any more
                    Err(reason) => reason,
                }
            }
        };
        // The same cause is announced only once: an absent core does not produce a flood.
        if last_failure.as_deref() != Some(failure.as_str()) {
            let _ = notices.unbounded_send(Notice::Disconnected(failure.clone()));
            last_failure = Some(failure);
        }
        // While disconnected, a call fails at once rather than waiting for the next one.
        let resume = Instant::now() + RECONNECT_DELAY;
        loop {
            let left = resume.saturating_duration_since(Instant::now());
            match requests.recv_timeout(left) {
                Ok(Control::Call(call)) => {
                    let _ = call.reply.send(Err(CallError::Disconnected));
                }
                Ok(Control::Wake) => {}
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

struct Pending {
    reply: oneshot::Sender<Reply>,
    deadline: Instant,
}

type PendingCalls = Mutex<HashMap<u64, Pending>>;

fn lock(pending: &PendingCalls) -> std::sync::MutexGuard<'_, HashMap<u64, Pending>> {
    pending.lock().unwrap_or_else(|poison| poison.into_inner())
}

fn send(socket: &mut WebSocket<TcpStream>, message: &ToCore) -> Result<(), String> {
    let text = serde_json::to_string(message).map_err(|error| error.to_string())?;
    socket
        .send(Message::text(text))
        .map_err(|error| error.to_string())
}

/// A connection until it is lost (`Err`) or the application is abandoned (`Ok`).
fn run_connection(
    ticket: &ConnectionTicket,
    notices: &UnboundedSender<Notice>,
    requests: &Receiver<Control>,
    wake: &Sender<Control>,
) -> Result<(), String> {
    let address = SocketAddr::from(([127, 0, 0, 1], ticket.port));
    let stream = TcpStream::connect_timeout(&address, CONNECT_TIMEOUT)
        .map_err(|error| format!("core unreachable on port {}: {error}", ticket.port))?;
    // A handshake that does not come does not block the thread forever.
    stream
        .set_read_timeout(Some(HANDSHAKE_TIMEOUT))
        .map_err(|error| error.to_string())?;
    let url = format!("ws://127.0.0.1:{}/?token={}", ticket.port, ticket.token);
    let (mut reader, _) = tungstenite::client(url.as_str(), stream)
        .map_err(|error| format!("core handshake failed: {error}"))?;
    reader
        .get_ref()
        .set_read_timeout(None)
        .map_err(|error| error.to_string())?;
    let socket = reader
        .get_ref()
        .try_clone()
        .map_err(|error| error.to_string())?;
    // The read never writes (the core sends neither ping nor fragment): the write has its own
    // handle on the same connection, owned by this one thread.
    let mut writer = WebSocket::from_raw_socket(
        socket.try_clone().map_err(|error| error.to_string())?,
        tungstenite::protocol::Role::Client,
        None,
    );
    send(
        &mut writer,
        &ToCore::Hello {
            protocol: PROTOCOL_VERSION,
            surface: SurfaceId::internal_settings(),
        },
    )?;

    let pending = PendingCalls::default();
    let closed = AtomicBool::new(false);
    let outcome = std::thread::scope(|scope| {
        let read = scope.spawn(|| {
            let outcome = read_loop(&mut reader, ticket, notices, &pending);
            closed.store(true, Ordering::SeqCst);
            let _ = wake.send(Control::Wake);
            outcome
        });
        let written = write_loop(&mut writer, requests, &pending, &closed);
        // A write that is impossible also closes the read.
        let _ = socket.shutdown(std::net::Shutdown::Both);
        let read = read
            .join()
            .unwrap_or_else(|_| Err("core link reader panicked".into()));
        match (read, written) {
            (Err(reason), _) | (Ok(()), Err(reason)) => Err(reason),
            (Ok(()), Ok(())) => Ok(()),
        }
    });
    // No call survives its connection.
    for (_, call) in lock(&pending).drain() {
        let _ = call.reply.send(Err(CallError::Disconnected));
    }
    outcome
}

/// Write: commands and deadlines. Sleeps until a command or the tick.
fn write_loop(
    writer: &mut WebSocket<TcpStream>,
    requests: &Receiver<Control>,
    pending: &PendingCalls,
    closed: &AtomicBool,
) -> Result<(), String> {
    let mut next_id = 0u64;
    while !closed.load(Ordering::SeqCst) {
        match requests.recv_timeout(TICK) {
            Ok(Control::Call(call)) => {
                next_id += 1;
                let command = ToCore::Command {
                    id: next_id,
                    method: call.method,
                    params: call.params,
                    target_surface: None,
                };
                lock(pending).insert(
                    next_id,
                    Pending {
                        reply: call.reply,
                        deadline: Instant::now() + call.timeout,
                    },
                );
                send(writer, &command)?;
            }
            Ok(Control::Wake) | Err(RecvTimeoutError::Timeout) => {}
            // The client is dropped: the connection keeps feeding the notifications.
            Err(RecvTimeoutError::Disconnected) => std::thread::sleep(TICK),
        }
        let now = Instant::now();
        let mut pending = lock(pending);
        let expired: Vec<u64> = pending
            .iter()
            .filter(|(_, call)| call.deadline <= now)
            .map(|(id, _)| *id)
            .collect();
        for id in expired {
            if let Some(call) = pending.remove(&id) {
                let _ = call.reply.send(Err(CallError::Timeout));
            }
        }
    }
    Ok(())
}

/// Blocking read: each message from the core becomes a notification or an answer.
fn read_loop(
    reader: &mut WebSocket<TcpStream>,
    ticket: &ConnectionTicket,
    notices: &UnboundedSender<Notice>,
    pending: &PendingCalls,
) -> Result<(), String> {
    loop {
        let text = match reader.read() {
            Ok(Message::Text(text)) => text,
            Ok(Message::Close(frame)) => return Err(format!("closed by the core ({frame:?})")),
            Ok(_) => continue,
            Err(error) => return Err(error.to_string()),
        };
        let notice = match serde_json::from_str::<ToUi>(text.as_str()) {
            Ok(ToUi::Welcome { .. }) => Notice::Connected(ticket.clone()),
            Ok(ToUi::SettingsSnapshot {
                revision,
                config,
                registry,
                appearance,
                monitors,
                effects,
                modules,
                config_load,
            }) => Notice::Snapshot(Box::new(Snapshot {
                revision,
                config,
                registry,
                appearance,
                monitors,
                effects,
                modules,
                config_load,
            })),
            Ok(ToUi::Event {
                topic,
                seq,
                payload,
            }) => Notice::Event {
                topic,
                seq,
                payload,
            },
            Ok(ToUi::Response { id, result, error }) => {
                let reply = lock(pending).remove(&id);
                if let Some(call) = reply {
                    let _ = call.reply.send(match error {
                        Some(error) => Err(CallError::Rejected(error)),
                        None => Ok(result.unwrap_or(Value::Null)),
                    });
                }
                continue;
            }
            // Config and Style do not concern the Settings role.
            Ok(ToUi::Config { .. } | ToUi::Style { .. }) => continue,
            Err(error) => {
                eprintln!("[loof-settings] unreadable core message ({error})");
                continue;
            }
        };
        if notices.unbounded_send(notice).is_err() {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests;
