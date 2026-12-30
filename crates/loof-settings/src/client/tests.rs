//! The client against a fake core: a local WebSocket server that plays the role of `ws.rs`.

use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use futures::executor::block_on;
use serde_json::json;
use tungstenite::handshake::server::{Request, Response};

use super::*;

const TOKEN: &str = "0123456789abcdef0123456789abcdef";

/// Held while a test takes a port: a fake core binds one, and the test of a refused connection frees
/// one and dials it. Without it, a fake core of another test could take the port that was just freed
/// and answer where nobody should.
static PORTS: Mutex<()> = Mutex::new(());

/// The lock of the ports, even after a test that panicked while holding it.
fn ports() -> std::sync::MutexGuard<'static, ()> {
    PORTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn ticket(port: u16, core_pid: u32) -> ConnectionTicket {
    ConnectionTicket::new(port, TOKEN, core_pid, "0.1.0-test".into())
}

/// Fake core: accepts a connection, hands it to the script, and keeps the handshake URI.
struct FakeCore {
    port: u16,
    uri: Arc<Mutex<Option<String>>>,
    thread: JoinHandle<()>,
}

impl FakeCore {
    // The handshake close of tungstenite returns a `Response` in `Err`: large by contract.
    #[allow(clippy::result_large_err)]
    fn start(script: impl FnOnce(WebSocket<TcpStream>) + Send + 'static) -> Self {
        let listener = {
            let _ports = ports();
            TcpListener::bind(("127.0.0.1", 0)).unwrap()
        };
        let port = listener.local_addr().unwrap().port();
        let uri = Arc::new(Mutex::new(None));
        let seen = uri.clone();
        let thread = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let socket =
                tungstenite::accept_hdr(stream, |request: &Request, response: Response| {
                    *seen.lock().unwrap() = Some(request.uri().to_string());
                    Ok(response)
                })
                .unwrap();
            script(socket);
        });
        Self { port, uri, thread }
    }

    fn finish(self) -> Option<String> {
        self.thread.join().unwrap();
        self.uri.lock().unwrap().clone()
    }
}

fn read_message(socket: &mut WebSocket<TcpStream>) -> ToCore {
    loop {
        match socket.read().unwrap() {
            Message::Text(text) => return serde_json::from_str(text.as_str()).unwrap(),
            _ => continue,
        }
    }
}

fn push(socket: &mut WebSocket<TcpStream>, message: &ToUi) {
    socket
        .send(Message::text(serde_json::to_string(message).unwrap()))
        .unwrap();
}

fn snapshot_message() -> ToUi {
    ToUi::SettingsSnapshot {
        revision: "rev-1".into(),
        config: json!({"bar": {"height": 32}}),
        registry: json!({"params": [{"id": "a", "document": "config"}]}),
        appearance: json!({"themes": []}),
        monitors: json!([]),
        effects: json!({}),
        modules: json!({}),
        config_load: Default::default(),
    }
}

/// Plays the start of a session of a real core: reads `hello`, answers `welcome` then the snapshot.
fn welcome(socket: &mut WebSocket<TcpStream>) -> ToCore {
    let hello = read_message(socket);
    push(
        socket,
        &ToUi::Welcome {
            protocol: PROTOCOL_VERSION,
        },
    );
    push(socket, &snapshot_message());
    hello
}

fn next_notice(receiver: &mut UnboundedReceiver<Notice>) -> Notice {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if let Ok(notice) = receiver.try_recv() {
            return notice;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("no notice within 10 seconds");
}

fn source_of(tickets: Vec<Result<ConnectionTicket, String>>) -> TicketSource {
    let tickets = Mutex::new(tickets.into_iter());
    // The last ticket stays in place when the list is exhausted.
    let last: Mutex<Option<Result<ConnectionTicket, String>>> = Mutex::new(None);
    Box::new(move || {
        let mut last = last.lock().unwrap();
        if let Some(next) = tickets.lock().unwrap().next() {
            *last = Some(next);
        }
        last.clone().unwrap()
    })
}

#[test]
fn the_client_greets_the_core_as_settings_and_adopts_the_snapshot() {
    let hello = Arc::new(Mutex::new(None));
    let seen = hello.clone();
    let core = FakeCore::start(move |mut socket| {
        *seen.lock().unwrap() = Some(welcome(&mut socket));
        // Keeps the connection open while the client reads its messages.
        std::thread::sleep(Duration::from_millis(300));
    });
    let (_client, mut notices) = spawn(source_of(vec![Ok(ticket(core.port, 77))]));

    assert_eq!(next_notice(&mut notices), Notice::Connecting);
    assert_eq!(
        next_notice(&mut notices),
        Notice::Connected(ticket(core.port, 77))
    );
    let Notice::Snapshot(snapshot) = next_notice(&mut notices) else {
        panic!("expected the snapshot");
    };
    assert_eq!(snapshot.revision, "rev-1");
    assert_eq!(snapshot.config, json!({"bar": {"height": 32}}));
    assert_eq!(snapshot.registry["params"].as_array().unwrap().len(), 1);

    let uri = core.finish().expect("handshake uri");
    assert_eq!(uri, format!("/?token={TOKEN}"));
    assert_eq!(
        hello.lock().unwrap().take(),
        Some(ToCore::Hello {
            protocol: PROTOCOL_VERSION,
            surface: SurfaceId::internal_settings(),
        })
    );
}

#[test]
fn events_reach_the_application_in_order() {
    let core = FakeCore::start(|mut socket| {
        welcome(&mut socket);
        push(&mut socket, &ToUi::event("cpu", 1, json!({"load": 0.25})));
        push(&mut socket, &ToUi::event("cpu", 2, json!({"load": 0.5})));
        std::thread::sleep(Duration::from_millis(300));
    });
    let (_client, mut notices) = spawn(source_of(vec![Ok(ticket(core.port, 1))]));
    for _ in 0..3 {
        next_notice(&mut notices); // Connecting, Connected, Snapshot
    }
    assert_eq!(
        next_notice(&mut notices),
        Notice::Event {
            topic: "cpu".into(),
            seq: 1,
            payload: json!({"load": 0.25})
        }
    );
    assert!(matches!(
        next_notice(&mut notices),
        Notice::Event { seq: 2, .. }
    ));
    core.finish();
}

#[test]
fn a_call_resolves_with_the_result_of_its_own_response() {
    let core = FakeCore::start(|mut socket| {
        welcome(&mut socket);
        // Two commands in flight: the answers arrive in reverse order.
        let ToCore::Command {
            id: first,
            method,
            params,
            target_surface,
        } = read_message(&mut socket)
        else {
            panic!("expected a command");
        };
        assert_eq!(method, "settings.validate");
        assert_eq!(params, json!({"config": {}}));
        assert_eq!(target_surface, None);
        let ToCore::Command {
            id: second, method, ..
        } = read_message(&mut socket)
        else {
            panic!("expected a second command");
        };
        assert_eq!(method, "settings.reload");
        assert_ne!(first, second);
        push(&mut socket, &ToUi::ok(second, json!({"reloaded": true})));
        push(
            &mut socket,
            &ToUi::ok(first, json!({"valid": true, "issues": []})),
        );
        std::thread::sleep(Duration::from_millis(300));
    });
    let (client, mut notices) = spawn(source_of(vec![Ok(ticket(core.port, 1))]));
    for _ in 0..3 {
        next_notice(&mut notices);
    }
    let validate = client.call("settings.validate", json!({"config": {}}));
    let reload = client.call("settings.reload", json!({}));
    let (validated, reloaded) = block_on(futures::future::join(validate, reload));
    assert_eq!(validated.unwrap(), json!({"valid": true, "issues": []}));
    assert_eq!(reloaded.unwrap(), json!({"reloaded": true}));
    core.finish();
}

#[test]
fn the_update_status_comes_as_a_call_answer_and_on_its_topic() {
    use loof_ipc::update::{ApplyRequest, Phase, UPDATE_TOPIC, method};

    let status = |percent: u8| {
        json!({
            "current_version": "0.1.0-alpha.8",
            "phase": { "kind": "downloading", "percent": percent },
            "available": {
                "version": "0.1.0-alpha.9",
                "notes_markdown": "- Faster Dock",
                "size_bytes": 44_400_000,
                "rollbacks": 2,
                "needs_explicit_choice": true
            }
        })
    };
    let answer = status(0);
    let pushed = status(55);
    let core = FakeCore::start(move |mut socket| {
        welcome(&mut socket);
        let ToCore::Command {
            id, method, params, ..
        } = read_message(&mut socket)
        else {
            panic!("expected a command");
        };
        assert_eq!(method, method::APPLY);
        assert_eq!(
            params,
            json!({ "version": "0.1.0-alpha.9", "accept_unproven": true })
        );
        push(&mut socket, &ToUi::ok(id, answer));
        push(&mut socket, &ToUi::event(UPDATE_TOPIC, 1, pushed));
        std::thread::sleep(Duration::from_millis(300));
    });
    let (client, mut notices) = spawn(source_of(vec![Ok(ticket(core.port, 1))]));
    for _ in 0..3 {
        next_notice(&mut notices);
    }
    let request = ApplyRequest {
        version: "0.1.0-alpha.9".into(),
        accept_unproven: true,
    };
    let result = block_on(client.call(method::APPLY, serde_json::to_value(request).unwrap()));
    let mut model = crate::model::Model::default();
    model.adopt_update(&result.unwrap()).unwrap();
    let applied = model.update.clone().unwrap();
    assert_eq!(applied.phase, Phase::Downloading { percent: 0 });
    assert!(applied.available.unwrap().needs_explicit_choice);

    model.apply(&next_notice(&mut notices));
    assert_eq!(
        model.update.unwrap().phase,
        Phase::Downloading { percent: 55 }
    );
    core.finish();
}

#[test]
fn a_refused_command_carries_the_error_code_and_message() {
    let core = FakeCore::start(|mut socket| {
        welcome(&mut socket);
        let ToCore::Command { id, .. } = read_message(&mut socket) else {
            panic!("expected a command");
        };
        push(&mut socket, &ToUi::err(id, -32001, "revision conflict"));
        std::thread::sleep(Duration::from_millis(300));
    });
    let (client, mut notices) = spawn(source_of(vec![Ok(ticket(core.port, 1))]));
    for _ in 0..3 {
        next_notice(&mut notices);
    }
    let error = block_on(client.call("settings.save", json!({}))).unwrap_err();
    assert_eq!(
        error,
        CallError::Rejected(RpcError {
            code: -32001,
            message: "revision conflict".into()
        })
    );
    assert_eq!(error.to_string(), "revision conflict (-32001)");
    core.finish();
}

#[test]
fn a_silent_core_ends_the_call_with_a_timeout() {
    // The core stays connected until the test is done with it: a fixed delay, on a busy machine,
    // could close the socket before the timeout and end the call as `Disconnected`.
    let (release, held) = std::sync::mpsc::channel::<()>();
    let core = FakeCore::start(move |mut socket| {
        welcome(&mut socket);
        let _ = read_message(&mut socket); // the command stays unanswered
        let _ = held.recv_timeout(Duration::from_secs(30));
    });
    let (client, mut notices) = spawn(source_of(vec![Ok(ticket(core.port, 1))]));
    for _ in 0..3 {
        next_notice(&mut notices);
    }
    let started = Instant::now();
    let error = block_on(client.call_with_timeout(
        "settings.validate",
        json!({}),
        Duration::from_millis(100),
    ))
    .unwrap_err();
    assert_eq!(error, CallError::Timeout);
    assert!(started.elapsed() < Duration::from_secs(5));
    drop(release);
    core.finish();
}

#[test]
fn losing_the_core_fails_calls_in_flight_and_reconnects_to_the_new_ticket() {
    // First core: accepts a command then disappears without answering.
    let first = FakeCore::start(|mut socket| {
        welcome(&mut socket);
        let _ = read_message(&mut socket);
        // Abrupt close: the socket is dropped without a closing handshake.
    });
    // Second core, other port and other PID: the one of the restart.
    let second = FakeCore::start(|mut socket| {
        welcome(&mut socket);
        let ToCore::Command { id, .. } = read_message(&mut socket) else {
            panic!("expected a command");
        };
        push(&mut socket, &ToUi::ok(id, json!("pong")));
        std::thread::sleep(Duration::from_millis(300));
    });
    let (client, mut notices) = spawn(source_of(vec![
        Ok(ticket(first.port, 10)),
        // Between the two cores, the old one's ticket has disappeared.
        Err("core connection ticket is unavailable: gone".into()),
        Ok(ticket(second.port, 11)),
    ]));
    assert_eq!(next_notice(&mut notices), Notice::Connecting);
    assert_eq!(
        next_notice(&mut notices),
        Notice::Connected(ticket(first.port, 10))
    );
    assert!(matches!(next_notice(&mut notices), Notice::Snapshot(_)));

    let lost = block_on(client.call("settings.validate", json!({})));
    assert_eq!(lost.unwrap_err(), CallError::Disconnected);
    first.finish();

    assert!(matches!(next_notice(&mut notices), Notice::Disconnected(_)));
    // The "ticket absent" cause is announced only once, then the new core is rejoined.
    let mut absent = 0;
    let connected = loop {
        match next_notice(&mut notices) {
            Notice::Disconnected(reason) if reason.contains("unavailable") => absent += 1,
            Notice::Connected(ticket) => break ticket,
            Notice::Connecting | Notice::Snapshot(_) => {}
            other => panic!("unexpected {other:?}"),
        }
    };
    assert!(absent <= 1);
    assert_eq!(connected, ticket(second.port, 11));
    assert!(matches!(next_notice(&mut notices), Notice::Snapshot(_)));
    assert_eq!(
        block_on(client.call("ping", json!({}))).unwrap(),
        json!("pong")
    );
    second.finish();
}

#[test]
fn without_a_ticket_the_client_reports_it_once_and_calls_fail_fast() {
    let (client, mut notices) = spawn(source_of(vec![Err(
        "core connection ticket is unavailable: not found".into(),
    )]));
    assert!(matches!(
        next_notice(&mut notices),
        Notice::Disconnected(reason) if reason.contains("not found")
    ));
    let started = Instant::now();
    let error = block_on(client.call("settings.validate", json!({}))).unwrap_err();
    assert_eq!(error, CallError::Disconnected);
    assert!(started.elapsed() < Duration::from_secs(2));
    // No second message for the same cause.
    std::thread::sleep(RECONNECT_DELAY * 3);
    assert!(notices.try_recv().is_err(), "the cause is repeated");
}

#[test]
fn a_core_that_refuses_the_connection_is_reported_with_its_port() {
    // A port on which nobody is listening, and that no fake core takes until the client has dialed
    // it and been refused.
    let _ports = ports();
    let port = TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let (_client, mut notices) = spawn(source_of(vec![Ok(ticket(port, 5))]));
    assert_eq!(next_notice(&mut notices), Notice::Connecting);
    match next_notice(&mut notices) {
        Notice::Disconnected(reason) => assert!(reason.contains(&port.to_string()), "{reason}"),
        other => panic!("unexpected {other:?}"),
    }
}
