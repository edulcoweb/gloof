//! Link of a surface to the core: one WS connection per surface, on a dedicated thread.
//!
//! The thread sends `hello`, subscribes, beats every second and passes to the GPUI loop what the
//! core pushes; in return, it passes on the commands of the surface. A lost connection is
//! reopened; the core judges the health of the session by its heartbeats and restarts the host if
//! needed. A command emitted during an outage is dropped, not replayed.
//!
//! The GPUI loop does not poll the link: the thread raises a `Signal` at each message, and the
//! task that drains it sleeps until then. A sleeping surface (covered by a full-screen
//! application) unsubscribes from its topics; once resubscribed, it receives from the core the
//! last state of each one.

use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::task::{Poll, Waker};
use std::time::{Duration, Instant};

use loof_ipc::{PROTOCOL_VERSION, SurfaceId, ToCore, ToUi};
use tungstenite::{Message, WebSocket};

use crate::args::Endpoint;

/// Answer of the core to a command: its result, or the message of its refusal.
pub type Reply = Result<serde_json::Value, String>;

/// Command from a surface to the core. A reply is only reported if requested; a connection lost
/// before the reply closes the reply channel.
pub struct Command {
    pub method: &'static str,
    pub params: serde_json::Value,
    pub reply: Option<Sender<Reply>>,
    /// Surface on whose behalf the popup acts (Popup connection only).
    pub target: Option<SurfaceId>,
}

impl Command {
    pub fn notify(method: &'static str, params: serde_json::Value) -> Self {
        Self {
            method,
            params,
            reply: None,
            target: None,
        }
    }

    /// Not sent to the core: it wakes the link's writer, which subscribes at once to the topics
    /// that came with a declaration instead of at its next beat (up to a second later). A Bar's
    /// built-in Modules take their topics this way: their first values must not lag.
    pub fn resubscribe() -> Self {
        Self::notify(RESUBSCRIBE, serde_json::Value::Null)
    }

    pub fn request(method: &'static str, params: serde_json::Value) -> (Self, Receiver<Reply>) {
        let (reply, receiver) = mpsc::channel();
        (
            Self {
                method,
                params,
                reply: Some(reply),
                target: None,
            },
            receiver,
        )
    }
}

const HEARTBEAT: Duration = Duration::from_secs(1);
/// Method of [`Command::resubscribe`], which no core method has.
const RESUBSCRIBE: &str = "";
const RECONNECT: Duration = Duration::from_millis(500);

/// Wake-up of a GPUI task by another thread, without polling.
#[derive(Clone, Default)]
pub struct Signal(Arc<(AtomicBool, Mutex<Option<Waker>>)>);

impl Signal {
    pub fn raise(&self) {
        self.0.0.store(true, Ordering::SeqCst);
        let waker = self
            .0
            .1
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take();
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// Waits for the next raise (immediate if a raise has not been seen yet).
    pub fn wait(&self) -> impl std::future::Future<Output = ()> + use<> {
        let signal = self.clone();
        std::future::poll_fn(move |cx| {
            if signal.0.0.swap(false, Ordering::SeqCst) {
                return Poll::Ready(());
            }
            *signal
                .0
                .1
                .lock()
                .unwrap_or_else(|poison| poison.into_inner()) = Some(cx.waker().clone());
            // A raise that happened between the two reads is not lost.
            if signal.0.0.swap(false, Ordering::SeqCst) {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
    }
}

/// Driving of a link by the surface: wake-up at each message, topic sleep.
#[derive(Clone, Default)]
pub struct Link {
    pub signal: Signal,
    /// True as long as the surface sleeps: its topics are unsubscribed.
    pub dormant: Arc<AtomicBool>,
    /// Topics of what the surface declares, beyond the ones it always needs.
    pub content: ContentTopics,
}

/// The topics a surface needs only while it declares their Module (the Bar Modules,
/// performance rule "nothing without a consumer"): set after each declaration, followed by the
/// writer of the link, which subscribes to the ones that came and unsubscribes from the ones that
/// left within a beat (one second at most), while the surface is awake.
#[derive(Clone, Default)]
pub struct ContentTopics(Arc<Mutex<Vec<String>>>);

impl ContentTopics {
    /// Records the topics of what the surface declares; `true` when they changed, for the caller
    /// to send [`Command::resubscribe`] so that the writer follows at once.
    pub fn set(&self, topics: Vec<String>) -> bool {
        let mut current = self.0.lock().unwrap_or_else(|poison| poison.into_inner());
        let changed = *current != topics;
        *current = topics;
        changed
    }

    fn get(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
    }
}

/// What the link subscribes to: nothing while the surface sleeps, otherwise the topics it always
/// needs then those of its content, each once.
fn wanted_topics(base: &[String], content: &[String], awake: bool) -> Vec<String> {
    let mut wanted: Vec<String> = Vec::new();
    if awake {
        for topic in base.iter().chain(content) {
            if !wanted.contains(topic) {
                wanted.push(topic.clone());
            }
        }
    }
    wanted
}

/// The topics to subscribe to and those to unsubscribe from to go from `subscribed` to `wanted`.
fn topic_changes(subscribed: &[String], wanted: &[String]) -> (Vec<String>, Vec<String>) {
    let came = wanted
        .iter()
        .filter(|topic| !subscribed.contains(topic))
        .cloned()
        .collect();
    let left = subscribed
        .iter()
        .filter(|topic| !wanted.contains(topic))
        .cloned()
        .collect();
    (came, left)
}

/// Raises the signal when the link thread stops: the surface sees the channel closed.
struct RaiseOnExit(Signal);

impl Drop for RaiseOnExit {
    fn drop(&mut self) {
        self.0.raise();
    }
}

/// What the surface receives from the core.
#[derive(Debug)]
pub enum Incoming {
    Connected,
    /// Declaration of the surface (zones and modules of the Bar, geometry).
    Config {
        surface: serde_json::Value,
        /// The core asks to apply it at once (a live edit, or the first one at handshake).
        #[allow(dead_code, reason = "read by the next change of the live edits")]
        immediate: bool,
    },
    /// Typed style resolved by the core (L3 registry).
    Style {
        style: loof_style::Style,
        /// The core asks to apply it at once (a live edit, or the first one at handshake).
        immediate: bool,
    },
    Event {
        topic: String,
        payload: serde_json::Value,
    },
    Disconnected(String),
}

/// Connection of a surface; `heartbeat` false for the internal popup, which is not a required
/// surface of the session (like the PopupHost of the former web host).
pub fn connect(
    endpoint: &Endpoint,
    surface: SurfaceId,
    topics: Vec<String>,
    heartbeat: bool,
) -> (Receiver<Incoming>, Sender<Command>, Link) {
    let (sender, receiver) = mpsc::channel();
    let (commands, outgoing) = mpsc::channel::<Command>();
    let endpoint = endpoint.clone();
    let link = Link::default();
    let thread_link = link.clone();
    std::thread::Builder::new()
        .name(format!("loof-core-link-{surface}"))
        .spawn(move || {
            let _raise = RaiseOnExit(thread_link.signal.clone());
            loop {
                let reason = match run(
                    &endpoint,
                    &surface,
                    &topics,
                    heartbeat,
                    &sender,
                    &outgoing,
                    &thread_link,
                ) {
                    Ok(()) => return, // the surface no longer listens
                    Err(reason) => reason,
                };
                if sender.send(Incoming::Disconnected(reason)).is_err() {
                    return;
                }
                thread_link.signal.raise();
                std::thread::sleep(RECONNECT);
            }
        })
        .expect("core link thread");
    (receiver, commands, link)
}

fn send(ws: &mut WebSocket<TcpStream>, message: &ToCore) -> Result<(), String> {
    let text = serde_json::to_string(message).map_err(|error| error.to_string())?;
    ws.send(Message::text(text))
        .map_err(|error| error.to_string())
}

/// A connection until it is lost (`Err`) or the surface is abandoned (`Ok`).
///
/// Reading blocks on this thread without a timeout; a second thread, of the same scope, writes the
/// commands, the beat and the subscription changes. Neither wakes up without reason: the writer
/// sleeps until a command or the next beat (one second at most).
fn run(
    endpoint: &Endpoint,
    surface: &SurfaceId,
    topics: &[String],
    heartbeat: bool,
    sender: &Sender<Incoming>,
    outgoing: &Receiver<Command>,
    link: &Link,
) -> Result<(), String> {
    // Commands of a previous connection: their window or their order may have changed.
    while outgoing.try_recv().is_ok() {}
    let stream =
        TcpStream::connect(("127.0.0.1", endpoint.ws_port)).map_err(|error| error.to_string())?;
    let url = format!(
        "ws://127.0.0.1:{}/?token={}&session={}",
        endpoint.ws_port, endpoint.ws_token, endpoint.session
    );
    let (mut reader, _) =
        tungstenite::client(url.as_str(), stream).map_err(|error| error.to_string())?;
    let socket = reader
        .get_ref()
        .try_clone()
        .map_err(|error| error.to_string())?;
    // The core sends neither ping nor fragment: reading never writes, the writer alone owns
    // sending on this connection.
    let mut writer = WebSocket::from_raw_socket(
        socket.try_clone().map_err(|error| error.to_string())?,
        tungstenite::protocol::Role::Client,
        None,
    );
    send(
        &mut writer,
        &ToCore::Hello {
            protocol: PROTOCOL_VERSION,
            surface: surface.clone(),
        },
    )?;
    let pending: Mutex<std::collections::HashMap<u64, Sender<Reply>>> = Default::default();
    let closed = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let read = scope.spawn(|| {
            let outcome = read_loop(&mut reader, surface, sender, link, &pending);
            // A closed read stops the writer at its next wake-up (one second at most).
            closed.store(true, Ordering::SeqCst);
            outcome
        });
        let written = write_loop(
            &mut writer,
            topics,
            heartbeat,
            outgoing,
            link,
            &pending,
            &closed,
        );
        // An impossible write also cuts the read.
        let _ = socket.shutdown(std::net::Shutdown::Both);
        let read = read
            .join()
            .unwrap_or_else(|_| Err("read interrupted".into()));
        match (read, written) {
            (Err(error), _) => Err(error),
            (Ok(()), _) => Ok(()),
        }
    })
}

/// Write side of a connection: subscription according to sleep and content, commands, beat. A new
/// connection starts with nothing subscribed, so a reconnection subscribes to everything again.
fn write_loop(
    writer: &mut WebSocket<TcpStream>,
    topics: &[String],
    heartbeat: bool,
    outgoing: &Receiver<Command>,
    link: &Link,
    pending: &Mutex<std::collections::HashMap<u64, Sender<Reply>>>,
    closed: &AtomicBool,
) -> Result<(), String> {
    // Subscribed only when awake; each turn follows the sleep and content changes.
    let mut subscribed: Vec<String> = Vec::new();
    let (mut sequence, mut last_beat, mut command_id) = (0u64, None::<Instant>, 0u64);
    while !closed.load(Ordering::SeqCst) {
        let awake = !link.dormant.load(Ordering::SeqCst);
        let wanted = wanted_topics(topics, &link.content.get(), awake);
        let (came, left) = topic_changes(&subscribed, &wanted);
        if !left.is_empty() {
            send(writer, &ToCore::Unsubscribe { topics: left })?;
        }
        if !came.is_empty() {
            send(writer, &ToCore::Subscribe { topics: came })?;
        }
        subscribed = wanted;
        if heartbeat && last_beat.is_none_or(|at| at.elapsed() >= HEARTBEAT) {
            sequence += 1;
            send(writer, &ToCore::Heartbeat { seq: sequence })?;
            last_beat = Some(Instant::now());
        }
        // Sleeps until a command or the next beat; a surface without commands drops its sender
        // without closing the connection.
        let wait = last_beat.map_or(HEARTBEAT, |at| HEARTBEAT.saturating_sub(at.elapsed()));
        let command = match outgoing.recv_timeout(wait.max(Duration::from_millis(1))) {
            // The subscription is followed at the top of the loop, at once.
            Ok(command) if command.method == RESUBSCRIBE => continue,
            Ok(command) => command,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                std::thread::sleep(HEARTBEAT);
                continue;
            }
        };
        command_id += 1;
        if let Some(reply) = command.reply {
            pending
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .insert(command_id, reply);
        }
        send(
            writer,
            &ToCore::Command {
                id: command_id,
                method: command.method.to_owned(),
                params: command.params,
                target_surface: command.target,
            },
        )?;
    }
    Ok(())
}

/// Read side of a connection, blocking: each message wakes the surface.
fn read_loop(
    reader: &mut WebSocket<TcpStream>,
    surface: &SurfaceId,
    sender: &Sender<Incoming>,
    link: &Link,
    pending: &Mutex<std::collections::HashMap<u64, Sender<Reply>>>,
) -> Result<(), String> {
    loop {
        let text = match reader.read() {
            Ok(Message::Text(text)) => text,
            Ok(Message::Close(frame)) => return Err(format!("closed by the core ({frame:?})")),
            Ok(_) => continue,
            Err(error) => return Err(error.to_string()),
        };
        let incoming = match serde_json::from_str::<ToUi>(text.as_str()) {
            Ok(ToUi::Welcome { .. }) => Incoming::Connected,
            Ok(ToUi::Config { surface, immediate }) => Incoming::Config { surface, immediate },
            Ok(ToUi::Style { style, immediate }) => Incoming::Style { style, immediate },
            Ok(ToUi::Event { topic, payload, .. }) => Incoming::Event { topic, payload },
            Ok(ToUi::Response { id, result, error }) => {
                let outcome = match error {
                    Some(error) => Err(error.message),
                    None => Ok(result.unwrap_or(serde_json::Value::Null)),
                };
                let reply = pending
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .remove(&id);
                match (reply, outcome) {
                    (Some(reply), outcome) => {
                        let _ = reply.send(outcome);
                    }
                    (None, Err(message)) => {
                        eprintln!("[loof-gpui-host] {surface}: command #{id} rejected ({message})")
                    }
                    (None, Ok(_)) => {}
                }
                continue;
            }
            Ok(_) => continue,
            Err(error) => {
                eprintln!("[loof-gpui-host] {surface}: unreadable message from the core ({error})");
                continue;
            }
        };
        if sender.send(incoming).is_err() {
            return Ok(());
        }
        link.signal.raise();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::Future;
    use std::sync::atomic::AtomicUsize;
    use std::task::{Context, Wake};

    struct Count(AtomicUsize);
    impl Wake for Count {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn the_signal_wakes_the_waiting_task_once_per_raise_even_from_another_thread() {
        let count = Arc::new(Count(AtomicUsize::new(0)));
        let waker = Waker::from(count.clone());
        let mut context = Context::from_waker(&waker);
        let signal = Signal::default();
        // Raise before the wait: it is not lost.
        signal.raise();
        assert!(
            Box::pin(signal.wait())
                .as_mut()
                .poll(&mut context)
                .is_ready()
        );
        let mut waiting = Box::pin(signal.wait());
        assert!(waiting.as_mut().poll(&mut context).is_pending());
        let remote = signal.clone();
        std::thread::spawn(move || remote.raise()).join().unwrap();
        assert_eq!(count.0.load(Ordering::SeqCst), 1);
        assert!(waiting.as_mut().poll(&mut context).is_ready());
        // Nothing new: the task goes back to sleep.
        assert!(
            Box::pin(signal.wait())
                .as_mut()
                .poll(&mut context)
                .is_pending()
        );
    }

    fn topics(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn the_content_topics_follow_the_declaration_only_while_awake() {
        let base = topics(&["cpu", "vol"]);
        // Awake: the base, then the content, each once.
        assert_eq!(
            wanted_topics(&base, &topics(&["weather", "vol", "weather"]), true),
            topics(&["cpu", "vol", "weather"])
        );
        // Asleep: nothing, content included.
        assert!(wanted_topics(&base, &topics(&["weather"]), false).is_empty());
        // A surface without topics subscribes to nothing.
        assert!(wanted_topics(&[], &[], true).is_empty());
    }

    /// Only a declaration that changes the topics asks the writer to resubscribe at once, and
    /// that wake-up is never sent to the core as a command.
    #[test]
    fn a_change_of_content_asks_for_a_resubscription_once() {
        let content = ContentTopics::default();
        assert!(content.set(topics(&["cpu", "vol"])));
        assert!(!content.set(topics(&["cpu", "vol"])));
        assert!(content.set(topics(&["cpu"])));
        assert_eq!(content.get(), topics(&["cpu"]));
        let nudge = Command::resubscribe();
        assert_eq!(nudge.method, RESUBSCRIBE);
        assert!(nudge.reply.is_none());
    }

    #[test]
    fn only_the_difference_is_subscribed_or_unsubscribed() {
        let (came, left) = topic_changes(&[], &topics(&["cpu", "weather"]));
        assert_eq!((came, left), (topics(&["cpu", "weather"]), Vec::new()));
        // A Module declared, another removed: the base does not move.
        let (came, left) = topic_changes(&topics(&["cpu", "weather"]), &topics(&["cpu", "media"]));
        assert_eq!((came, left), (topics(&["media"]), topics(&["weather"])));
        // Falling asleep unsubscribes from everything, waking up subscribes again.
        let (came, left) = topic_changes(&topics(&["cpu", "media"]), &[]);
        assert_eq!((came, left), (Vec::new(), topics(&["cpu", "media"])));
        let same = topics(&["cpu"]);
        assert_eq!(topic_changes(&same, &same), (Vec::new(), Vec::new()));
    }

    #[test]
    fn the_link_thread_raises_the_signal_when_it_stops() {
        let signal = Signal::default();
        drop(RaiseOnExit(signal.clone()));
        let count = Arc::new(Count(AtomicUsize::new(0)));
        let waker = Waker::from(count);
        assert!(
            Box::pin(signal.wait())
                .as_mut()
                .poll(&mut Context::from_waker(&waker))
                .is_ready()
        );
    }
}
