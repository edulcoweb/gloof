//! Core → UI emission, **per WebSocket connection**.
//!
//! Each surface (bar, dock…) opens **its own** connection and **subscribes to its topics**: the
//! multi-surface routing structurally disappears (no more global `subs` of the relay topology). A
//! provider `publish`es a value on a topic; it goes **to every subscribed connection**, with a
//! `seq` specific to the connection. The last value of each topic is memorized (`latest`) to
//! serve as an **immediate snapshot** on subscription — "reconnection" and "first launch" stay
//! identical.
//!
//! The [`Publisher`] does not own the transport. It pushes typed messages into a bounded,
//! coalescing [`Outbox`] per connection; the WS thread ([`crate::ws`]) drains it.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use loof_ipc::{SurfaceId, ToUi};
use serde_json::Value;

/// Locks `mutex` even when a thread panicked while holding it. Every value behind these locks is a
/// map, a queue or a counter that each operation leaves whole, and a provider whose thread panicked
/// is restarted by its supervisor. Taken with `unwrap`, a poisoned lock turned that one caught panic
/// into a panic in every later publication, including the ones made from window procedures and COM
/// callbacks, where a panic ends the core.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

const MAX_PENDING_RESPONSES: usize = 32;
const MAX_PENDING_CONTROLS: usize = 16;
/// A Bar declaring every Bar Module subscribes to 18 topics, all replayed at once when
/// it wakes up: the bound stays above that with room to spare.
const MAX_PENDING_EVENT_TOPICS: usize = 32;

#[derive(Default)]
struct OutboxState {
    responses: VecDeque<String>,
    controls: VecDeque<String>,
    style: Option<String>,
    events: HashMap<String, String>,
    event_order: VecDeque<String>,
    /// The last Pick event still waiting (its key in `events`, its action), for the one that follows
    /// it to replace when it says the same thing.
    last_pick: Option<(String, String)>,
    /// Numbers the keys of the Pick events waiting.
    pick_count: u64,
    overflowed: bool,
    /// Wake-up requested by the read that ends.
    woken: bool,
}

impl OutboxState {
    fn has_work(&self) -> bool {
        self.overflowed
            || self.woken
            || !self.responses.is_empty()
            || !self.controls.is_empty()
            || self.style.is_some()
            || !self.event_order.is_empty()
    }
}

/// Bounded, coalescing mailbox owned jointly by one Publisher connection and its WS writer.
pub(crate) struct Outbox {
    state: Mutex<OutboxState>,
    /// The connection's writer sleeps until a message or a wake-up.
    ready: Condvar,
}

impl Outbox {
    pub(crate) fn new() -> Self {
        Self {
            state: Mutex::new(OutboxState::default()),
            ready: Condvar::new(),
        }
    }

    /// Waits for a message to write, an overflow or a wake-up, for at most `timeout`.
    #[cfg(test)]
    pub(crate) fn wait(&self, timeout: Duration) {
        self.wait_at_most(Some(timeout));
    }

    /// Waits for a message to write, an overflow or a wake-up, with a deadline only when `timeout`
    /// gives one: without it, nothing but those wakes the writer.
    pub(crate) fn wait_at_most(&self, timeout: Option<Duration>) {
        let mut state = lock(&self.state);
        if state.has_work() {
            // A wake-up that came before the wait is used up here: left set, it would end every
            // later wait at once.
            state.woken = false;
            return;
        }
        let mut state = match timeout {
            Some(timeout) => {
                self.ready
                    .wait_timeout_while(state, timeout, |state| !state.has_work())
                    .unwrap_or_else(PoisonError::into_inner)
                    .0
            }
            None => self
                .ready
                .wait_while(state, |state| !state.has_work())
                .unwrap_or_else(PoisonError::into_inner),
        };
        state.woken = false;
    }

    /// Wakes the writer without a message (end of the read).
    pub(crate) fn wake(&self) {
        lock(&self.state).woken = true;
        self.ready.notify_all();
    }

    fn enqueue(&self, message: &ToUi) -> bool {
        let queued = self.enqueue_locked(message);
        self.ready.notify_all();
        queued
    }

    fn enqueue_locked(&self, message: &ToUi) -> bool {
        let Ok(serialized) = serde_json::to_string(message) else {
            return true;
        };
        let mut state = lock(&self.state);
        if state.overflowed {
            return false;
        }
        match message {
            ToUi::Response { .. } => {
                if state.responses.len() >= MAX_PENDING_RESPONSES {
                    state.overflowed = true;
                    return false;
                }
                state.responses.push_back(serialized);
            }
            // Pick: its events are not one value that the next replaces but a conversation, in
            // which `show` after `layer` after `end` each count. Only a repeat, with nothing sent
            // between, takes the place of the one before it.
            ToUi::Event { topic, payload, .. } if topic == loof_ipc::pick::TOPIC_PICK => {
                let action = payload["action"].as_str().unwrap_or_default().to_owned();
                if let Some((key, last)) = state.last_pick.clone()
                    && last == action
                    && state.events.contains_key(&key)
                {
                    state.events.insert(key, serialized);
                } else if state.events.len() < MAX_PENDING_EVENT_TOPICS {
                    state.pick_count += 1;
                    let key = format!("{topic}#{}", state.pick_count);
                    state.event_order.push_back(key.clone());
                    state.events.insert(key.clone(), serialized);
                    state.last_pick = Some((key, action));
                } else {
                    state.overflowed = true;
                    return false;
                }
            }
            ToUi::Event { topic, .. } => {
                if state.events.contains_key(topic) {
                    state.events.insert(topic.clone(), serialized);
                } else if state.events.len() < MAX_PENDING_EVENT_TOPICS {
                    state.event_order.push_back(topic.clone());
                    state.events.insert(topic.clone(), serialized);
                } else {
                    state.overflowed = true;
                    return false;
                }
            }
            ToUi::Style { .. } => state.style = Some(serialized),
            ToUi::Welcome { .. } | ToUi::Config { .. } | ToUi::SettingsSnapshot { .. } => {
                if state.controls.len() >= MAX_PENDING_CONTROLS {
                    state.overflowed = true;
                    return false;
                }
                state.controls.push_back(serialized);
            }
        }
        true
    }

    pub(crate) fn try_take(&self) -> Option<String> {
        let mut state = lock(&self.state);
        if let Some(message) = state.responses.pop_front() {
            return Some(message);
        }
        if let Some(message) = state.controls.pop_front() {
            return Some(message);
        }
        if let Some(message) = state.style.take() {
            return Some(message);
        }
        while let Some(topic) = state.event_order.pop_front() {
            if let Some(message) = state.events.remove(&topic) {
                return Some(message);
            }
        }
        None
    }

    pub(crate) fn is_healthy(&self) -> bool {
        !lock(&self.state).overflowed
    }
}

/// A connection: write queue to its WS thread + subscriptions + `seq` per topic + surface name.
/// The surface is `None` until the `Hello` (it declares itself there); it serves to route the
/// user CSS **per surface** (`bar.css` → bar connection, `dock.css` → dock connection).
struct Connection {
    outbox: Arc<Outbox>,
    subs: HashSet<String>,
    seq: HashMap<String, u64>,
    surface: Option<SurfaceId>,
}

impl Connection {
    /// Next sequence number for a topic on this connection.
    fn next_seq(&mut self, topic: &str) -> u64 {
        let e = self.seq.entry(topic.to_string()).or_insert(0);
        *e += 1;
        *e
    }

    /// Pushes into the bounded connection mailbox. `false` means the client must be disconnected.
    fn enqueue(&self, msg: &ToUi) -> bool {
        self.outbox.enqueue(msg)
    }
}

/// Builds the payload of a topic **for a given surface**. Some topics have no global value:
/// each dock carries its own order and its own pinned apps, on the same `windows`
/// topic. The producer then replaces the memorized `latest`: it is **always up to date**,
/// so the subscription replays it without having to memorize N payloads.
type SurfaceProducer = Arc<dyn Fn(&SurfaceId) -> Value + Send + Sync>;

/// Core → UI emitter, shared (`Arc`) between the provider threads, the window tracking and the
/// WS connection threads.
pub struct Publisher {
    conns: Mutex<HashMap<u64, Connection>>,
    latest: Mutex<HashMap<String, Value>>,
    producers: Mutex<HashMap<String, SurfaceProducer>>,
    /// Monotonic logical version per topic. It linearizes publish against snapshot replay.
    versions: Mutex<HashMap<String, u64>>,
    /// Serializes publications so two provider threads cannot invert state while keeping new seqs.
    publishing: Mutex<()>,
}

impl Default for Publisher {
    fn default() -> Self {
        Self::new()
    }
}

impl Publisher {
    pub fn new() -> Self {
        Self {
            conns: Mutex::new(HashMap::new()),
            latest: Mutex::new(HashMap::new()),
            producers: Mutex::new(HashMap::new()),
            versions: Mutex::new(HashMap::new()),
            publishing: Mutex::new(()),
        }
    }

    fn bump_version(&self, topic: &str) -> u64 {
        let mut versions = lock(&self.versions);
        let version = versions.entry(topic.to_string()).or_insert(0);
        *version = version.wrapping_add(1).max(1);
        *version
    }

    fn version(&self, topic: &str) -> u64 {
        lock(&self.versions).get(topic).copied().unwrap_or(0)
    }

    /// Registers a connection (when it is established) with its write queue.
    pub(crate) fn add_connection(&self, id: u64, outbox: Arc<Outbox>) {
        lock(&self.conns).insert(
            id,
            Connection {
                outbox,
                subs: HashSet::new(),
                seq: HashMap::new(),
                surface: None,
            },
        );
    }

    /// Wakes the writer of every connection without a message: each looks again at whether its
    /// session generation is still the active one.
    pub(crate) fn wake_all_connections(&self) {
        for connection in lock(&self.conns).values() {
            connection.outbox.wake();
        }
    }

    /// Removes a connection (when it closes).
    pub fn remove_connection(&self, id: u64) {
        lock(&self.conns).remove(&id);
    }

    /// Associates a connection with its surface (declared at the `Hello`) → CSS routing per
    /// surface.
    pub fn set_surface(&self, id: u64, surface: &SurfaceId) {
        if let Some(c) = lock(&self.conns).get_mut(&id) {
            c.surface = Some(surface.clone());
        }
    }

    /// A connection of `surface` is open (it has done its `Hello`).
    pub fn has_surface(&self, surface: &SurfaceId) -> bool {
        lock(&self.conns)
            .values()
            .any(|c| c.surface.as_ref() == Some(surface))
    }

    /// Surface of a connection, if it has done its `Hello`. Serves to route a **command** to the
    /// surface that emits it (`dock.pin`/`dock.reorder` act on the state of the dock that sends
    /// them).
    pub fn surface_of(&self, id: u64) -> Option<SurfaceId> {
        lock(&self.conns).get(&id).and_then(|c| c.surface.clone())
    }

    /// Declares that a topic has a payload **per surface** ([`SurfaceProducer`]) rather than a
    /// global value. From then on, [`Publisher::publish_for_surfaces`] emits it and the
    /// subscription replays it by calling the producer — the global `latest` is no longer consulted
    /// for this topic.
    pub fn register_surface_topic(
        &self,
        topic: &str,
        producer: impl Fn(&SurfaceId) -> Value + Send + Sync + 'static,
    ) {
        lock(&self.producers).insert(topic.to_string(), Arc::new(producer));
        lock(&self.versions).entry(topic.to_string()).or_insert(0);
    }

    /// Emits a topic **per surface**: each subscribed connection receives the payload of ITS
    /// surface. The producer is called once per distinct surface, not once per connection.
    ///
    /// No `conns` lock is held during the call to the producer: it takes its own locks (window
    /// state, pinned apps) and a crossed acquisition order would be a deadlock.
    pub fn publish_for_surfaces(&self, topic: &str) {
        let _publishing = lock(&self.publishing);
        let Some(producer) = lock(&self.producers).get(topic).cloned() else {
            return;
        };
        self.bump_version(topic);
        // 1. Which surfaces are listening? (lock taken then released)
        let surfaces: HashSet<SurfaceId> = {
            let conns = lock(&self.conns);
            conns
                .values()
                .filter(|c| c.subs.contains(topic))
                .filter_map(|c| c.surface.clone())
                .collect()
        };
        if surfaces.is_empty() {
            return;
        }
        // 2. One payload per surface (outside the `conns` lock).
        let payloads: HashMap<SurfaceId, Value> = surfaces
            .into_iter()
            .map(|s| {
                let v = producer(&s);
                (s, v)
            })
            .collect();
        // 3. Distribution.
        let mut conns = lock(&self.conns);
        for c in conns.values_mut() {
            if !c.subs.contains(topic) {
                continue;
            }
            if let Some(payload) = c.surface.as_ref().and_then(|surface| payloads.get(surface)) {
                let seq = c.next_seq(topic);
                c.enqueue(&ToUi::event(topic, seq, payload.clone()));
            }
        }
    }

    /// Sends a message to **one** connection (welcome, config, style, command response).
    pub fn send_to(&self, id: u64, msg: &ToUi) {
        if let Some(c) = lock(&self.conns).get(&id) {
            c.enqueue(msg);
        }
    }

    /// Sends a message to the connections of a given **surface** (live-reload typed style per
    /// surface: `bar.css` → bar, `dock.css` → dock). A surface may have several connections
    /// (multi-screen eventually) → we iterate.
    pub fn broadcast_to_surface(&self, surface: &SurfaceId, msg: &ToUi) {
        for c in lock(&self.conns).values() {
            if c.surface.as_ref() == Some(surface) {
                c.enqueue(msg);
            }
        }
    }

    /// A provider publishes a value: memorizes the last one + sends an event to **every connection
    /// subscribed** to the topic (with a `seq` specific to the connection).
    ///
    /// A topic **per surface** has no global value to memorize: calling it here would send the
    /// same payload to surfaces that must receive a different one, and would leave a stale `latest`
    /// that the subscription no longer even uses. It is ignored, loudly.
    pub fn publish(&self, topic: &str, payload: Value) {
        if lock(&self.producers).contains_key(topic) {
            eprintln!(
                "[loof-core] publish('{topic}') ignored: per-surface topic → publish_for_surfaces"
            );
            return;
        }
        let _publishing = lock(&self.publishing);
        // Version first: a subscriber either enqueues its older snapshot before this bump, or sees
        // the new version and discards it. Both paths preserve increasing state with increasing seq.
        self.bump_version(topic);
        lock(&self.latest).insert(topic.to_string(), payload.clone());
        let mut conns = lock(&self.conns);
        for c in conns.values_mut() {
            if c.subs.contains(topic) {
                let seq = c.next_seq(topic);
                c.enqueue(&ToUi::event(topic, seq, payload.clone()));
            }
        }
    }

    /// Subscription of a connection: adds the topics and immediately sends it the snapshot — the
    /// last known value of the topic, or, for a **per-surface** topic, the payload that its
    /// producer builds for this connection's surface.
    pub fn subscribe(&self, id: u64, topics: &[String]) {
        // Registers the subscriptions and reads the surface, without holding the lock for the rest.
        let surface = {
            let mut conns = lock(&self.conns);
            let Some(c) = conns.get_mut(&id) else { return };
            for t in topics {
                c.subs.insert(t.clone());
            }
            c.surface.clone()
        };

        // Composes the snapshots **outside any lock** of this Publisher: a producer takes its
        // own (window state, pinned apps), and holding them here would cross the acquisition
        // orders.
        let producers = lock(&self.producers).clone();
        let snapshots: Vec<(String, u64, Value)> = topics
            .iter()
            .filter_map(|t| match producers.get(t) {
                Some(p) => {
                    let version = self.version(t);
                    surface
                        .as_ref()
                        .map(|surface| (t.clone(), version, p(surface)))
                }
                None => {
                    // Capture version and latest under the same lock order used by `publish`.
                    let versions = lock(&self.versions);
                    let version = versions.get(t).copied().unwrap_or(0);
                    lock(&self.latest)
                        .get(t)
                        .map(|value| (t.clone(), version, value.clone()))
                }
            })
            .collect();

        for (topic, snapshot_version, payload) in snapshots {
            // Hold the version lock through enqueue. Publishers take this lock before `conns`, so a
            // newer publication cannot obtain a lower seq and then be followed by this snapshot.
            let versions = lock(&self.versions);
            if versions.get(&topic).copied().unwrap_or(0) != snapshot_version {
                continue;
            }
            let mut conns = lock(&self.conns);
            if let Some(c) = conns.get_mut(&id).filter(|c| c.subs.contains(&topic)) {
                let seq = c.next_seq(&topic);
                c.enqueue(&ToUi::event(&topic, seq, payload));
            }
        }
    }

    /// Is at least one connection subscribed to `topic`? A costly provider uses it to avoid
    /// polling when nobody is listening (surfaces asleep under a full screen).
    pub fn has_subscribers(&self, topic: &str) -> bool {
        lock(&self.conns).values().any(|c| c.subs.contains(topic))
    }

    /// Unsubscription of a connection.
    pub fn unsubscribe(&self, id: u64, topics: &[String]) {
        if let Some(c) = lock(&self.conns).get_mut(&id) {
            for t in topics {
                c.subs.remove(t);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Barrier;

    #[test]
    fn the_outbox_writer_sleeps_until_a_message_or_a_wake() {
        let outbox = Arc::new(Outbox::new());
        // Nothing to write: the wait runs to its end.
        let started = std::time::Instant::now();
        outbox.wait(Duration::from_millis(40));
        assert!(started.elapsed() >= Duration::from_millis(35));
        // A message already queued: no wait.
        outbox.enqueue(&ToUi::Event {
            topic: "cpu".into(),
            seq: 1,
            payload: json!({}),
        });
        let started = std::time::Instant::now();
        outbox.wait(Duration::from_secs(5));
        assert!(started.elapsed() < Duration::from_secs(1));
        assert!(outbox.try_take().is_some());
        // A message or a wake-up coming from another thread interrupts the wait.
        let remote = outbox.clone();
        let waker = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            remote.wake();
        });
        let started = std::time::Instant::now();
        outbox.wait(Duration::from_secs(5));
        assert!(started.elapsed() < Duration::from_secs(1));
        waker.join().unwrap();
        // Without a deadline, only a wake-up ends the wait.
        let remote = outbox.clone();
        let waker = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(60));
            remote.wake();
        });
        let started = std::time::Instant::now();
        outbox.wait_at_most(None);
        assert!(started.elapsed() >= Duration::from_millis(50));
        waker.join().unwrap();
    }

    /// A new session generation wakes every connection's writer, which then sees that its
    /// generation is gone without any periodic check.
    #[test]
    fn waking_all_connections_reaches_every_writer() {
        let publisher = Publisher::new();
        let first = connect(&publisher, 1, "bar");
        let second = connect(&publisher, 2, "dock");
        publisher.wake_all_connections();
        for outbox in [first, second] {
            let started = std::time::Instant::now();
            outbox.wait_at_most(None);
            assert!(started.elapsed() < Duration::from_secs(1));
            // The wake-up is used up: the next wait sleeps again.
            let started = std::time::Instant::now();
            outbox.wait(Duration::from_millis(40));
            assert!(started.elapsed() >= Duration::from_millis(35));
        }
    }
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    /// Plugs a connection declaring its surface (the equivalent of a `Hello`).
    fn connect(p: &Publisher, id: u64, surface: &str) -> Arc<Outbox> {
        let outbox = Arc::new(Outbox::new());
        p.add_connection(id, outbox.clone());
        p.set_surface(id, &SurfaceId::new_public(surface).unwrap());
        outbox
    }

    /// The payloads received by a connection, `payload` field of the events extracted.
    fn drain(outbox: &Outbox) -> Vec<String> {
        std::iter::from_fn(|| outbox.try_take()).collect()
    }

    fn payloads(outbox: &Outbox) -> Vec<Value> {
        drain(outbox)
            .into_iter()
            .filter_map(|s| serde_json::from_str::<Value>(&s).ok())
            .filter_map(|v| v.get("payload").cloned())
            .collect()
    }

    /// On a single topic, two docks receive two payloads. Without it,
    /// the order and the pinned apps of one dock would overwrite those of the other.
    #[test]
    fn a_per_surface_topic_gives_each_surface_its_own_payload() {
        let p = Publisher::new();
        p.register_surface_topic("windows", |surface| json!({ "who": surface }));
        let left = connect(&p, 1, "dock-left");
        let right = connect(&p, 2, "dock-right");

        // On subscription, each receives the snapshot built FOR ITS surface.
        p.subscribe(1, &["windows".to_string()]);
        p.subscribe(2, &["windows".to_string()]);
        assert_eq!(payloads(&left), vec![json!({ "who": "dock-left" })]);
        assert_eq!(payloads(&right), vec![json!({ "who": "dock-right" })]);

        // On republication too (a `dock.pin` on one must not give its pins to the other).
        p.publish_for_surfaces("windows");
        assert_eq!(payloads(&left), vec![json!({ "who": "dock-left" })]);
        assert_eq!(payloads(&right), vec![json!({ "who": "dock-right" })]);
    }

    /// The producer is called once per **surface**, not per connection: two connections of the same
    /// surface (UI restart, reconnection) must not double the cost of the snapshot.
    #[test]
    fn producer_runs_once_per_surface_not_once_per_connection() {
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        let p = Publisher::new();
        p.register_surface_topic("windows", |surface| {
            CALLS.fetch_add(1, Ordering::Relaxed);
            json!({ "who": surface })
        });
        let _a = connect(&p, 1, "dock");
        let _b = connect(&p, 2, "dock");
        // Subscriptions: one call each (each connection asks for its snapshot).
        p.subscribe(1, &["windows".to_string()]);
        p.subscribe(2, &["windows".to_string()]);
        CALLS.store(0, Ordering::Relaxed);

        p.publish_for_surfaces("windows");
        assert_eq!(
            CALLS.load(Ordering::Relaxed),
            1,
            "a single distinct surface"
        );
    }

    /// A producer that panics while a publication holds the locks (on a supervised provider thread,
    /// which catches it) leaves them poisoned. The next publications still go out: from a window
    /// procedure or a COM callback, a panic there would end the core.
    #[test]
    fn a_panic_during_a_publication_does_not_break_the_next_ones() {
        static PANICKED: AtomicBool = AtomicBool::new(false);
        let p = Publisher::new();
        p.register_surface_topic("windows", |surface| {
            if !PANICKED.swap(true, Ordering::SeqCst) {
                panic!("producer failure");
            }
            json!({ "who": surface })
        });
        let dock = connect(&p, 1, "dock");
        let bar = connect(&p, 2, "bar");
        p.subscribe(2, &["cpu".to_string()]);
        // `subscribe` runs the producer outside the locks: the publication below is the one that
        // holds them when it panics.
        lock(&p.conns)
            .get_mut(&1)
            .unwrap()
            .subs
            .insert("windows".into());
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            p.publish_for_surfaces("windows")
        }));
        assert!(caught.is_err());
        assert!(p.publishing.is_poisoned());

        p.publish("cpu", json!({ "load": 7 }));
        assert_eq!(payloads(&bar), vec![json!({ "load": 7 })]);
        p.publish_for_surfaces("windows");
        assert_eq!(payloads(&dock), vec![json!({ "who": "dock" })]);
    }

    /// An ordinary topic keeps the historical behavior: `latest` memorized, replayed on
    /// subscription.
    #[test]
    fn a_plain_topic_still_replays_its_latest_value_on_subscribe() {
        let p = Publisher::new();
        p.publish("cpu", json!({ "load": 12 })); // published BEFORE any connection
        let rx = connect(&p, 1, "bar");
        p.subscribe(1, &["cpu".to_string()]);
        assert_eq!(payloads(&rx), vec![json!({ "load": 12 })]);
    }

    /// The events of Pick are a conversation: one never replaces another that says something
    /// else, whatever came since; a repeat with nothing between takes the place of the one before it.
    #[test]
    fn pick_events_keep_their_order_and_only_a_repeat_replaces_the_one_before() {
        let outbox = Outbox::new();
        let pick = |action: &str, n: u32| {
            ToUi::event(
                loof_ipc::pick::TOPIC_PICK,
                0,
                json!({ "action": action, "n": n }),
            )
        };
        for event in [
            pick("start", 1),
            pick("show", 1),
            pick("show", 2),
            pick("layer", 1),
            pick("show", 3),
            pick("end", 1),
            pick("end", 2),
        ] {
            assert!(outbox.enqueue(&event));
        }
        assert!(outbox.enqueue(&ToUi::event("windows", 1, json!({ "value": 1 }))));
        assert!(outbox.enqueue(&ToUi::event("windows", 2, json!({ "value": 2 }))));
        let told: Vec<(String, u64)> = drain(&outbox)
            .into_iter()
            .filter_map(|message| match serde_json::from_str(&message).unwrap() {
                ToUi::Event { topic, payload, .. } if topic == loof_ipc::pick::TOPIC_PICK => {
                    Some((
                        payload["action"].as_str().unwrap().to_owned(),
                        payload["n"].as_u64().unwrap(),
                    ))
                }
                _ => None,
            })
            .collect();
        let expected = [
            ("start", 1),
            ("show", 2),
            ("layer", 1),
            ("show", 3),
            ("end", 2),
        ];
        assert_eq!(
            told,
            expected.map(|(action, n)| (action.to_owned(), n)).to_vec()
        );
        // Other topics keep coalescing to their last value.
        assert!(outbox.is_healthy());
    }

    #[test]
    fn outbox_coalesces_state_and_prioritizes_rpc_responses() {
        let outbox = Outbox::new();
        assert!(outbox.enqueue(&ToUi::Config {
            surface: json!({ "kind": "dock" }),
            immediate: false,
        }));
        let style = |token: &str| ToUi::Style {
            style: loof_style::Style {
                issues: vec![loof_style::Issue {
                    token: token.into(),
                    origin: loof_style::Origin::Theme,
                    message: String::new(),
                }],
                ..Default::default()
            },
            immediate: false,
        };
        assert!(outbox.enqueue(&style("old")));
        assert!(outbox.enqueue(&style("new")));
        for seq in 1..=100 {
            assert!(outbox.enqueue(&ToUi::event("windows", seq, json!({ "value": seq }),)));
        }
        assert!(outbox.enqueue(&ToUi::ok(7, json!("done"))));

        let messages: Vec<ToUi> = drain(&outbox)
            .into_iter()
            .map(|message| serde_json::from_str(&message).unwrap())
            .collect();
        assert!(matches!(messages[0], ToUi::Response { id: 7, .. }));
        assert!(matches!(messages[1], ToUi::Config { .. }));
        assert!(
            matches!(&messages[2], ToUi::Style { style, .. } if style.issues[0].token == "new")
        );
        assert!(matches!(
            &messages[3],
            ToUi::Event { topic, seq: 100, payload }
                if topic == "windows" && payload["value"] == 100
        ));
        assert_eq!(messages.len(), 4);
    }

    #[test]
    fn outbox_fails_closed_when_non_coalescable_messages_exceed_the_budget() {
        let outbox = Outbox::new();
        for protocol in 0..MAX_PENDING_CONTROLS {
            assert!(outbox.enqueue(&ToUi::Welcome {
                protocol: protocol as u32,
            }));
        }
        assert!(!outbox.enqueue(&ToUi::Welcome { protocol: 99 }));
        assert!(!outbox.is_healthy());
        assert!(!outbox.enqueue(&ToUi::ok(1, json!("late"))));
    }

    /// `publish()` on a per-surface topic is a caller bug: the global value is neither
    /// distributed nor memorized (otherwise it would overwrite each surface's own payload).
    #[test]
    fn publish_on_a_per_surface_topic_is_refused() {
        let p = Publisher::new();
        p.register_surface_topic("windows", |surface| json!({ "who": surface }));
        let rx = connect(&p, 1, "dock");
        p.subscribe(1, &["windows".to_string()]);
        let _ = payloads(&rx); // empties the subscription snapshot queue

        p.publish("windows", json!({ "who": "everyone" }));
        assert!(
            payloads(&rx).is_empty(),
            "no global value may reach a surface"
        );
    }

    #[test]
    fn a_stale_snapshot_cannot_follow_a_newer_publication_with_a_higher_seq() {
        let publisher = Arc::new(Publisher::new());
        let value = Arc::new(AtomicUsize::new(1));
        let first_call = Arc::new(AtomicBool::new(true));
        let snapshot_captured = Arc::new(Barrier::new(2));
        let release_snapshot = Arc::new(Barrier::new(2));
        publisher.register_surface_topic("windows", {
            let value = value.clone();
            let first_call = first_call.clone();
            let snapshot_captured = snapshot_captured.clone();
            let release_snapshot = release_snapshot.clone();
            move |_| {
                let captured = value.load(Ordering::SeqCst);
                if first_call.swap(false, Ordering::SeqCst) {
                    snapshot_captured.wait();
                    release_snapshot.wait();
                }
                json!({ "value": captured })
            }
        });
        let rx = connect(&publisher, 1, "dock");

        let subscriber = {
            let publisher = publisher.clone();
            std::thread::spawn(move || publisher.subscribe(1, &["windows".to_string()]))
        };
        snapshot_captured.wait();
        value.store(2, Ordering::SeqCst);
        publisher.publish_for_surfaces("windows");
        release_snapshot.wait();
        subscriber.join().unwrap();

        let events: Vec<Value> = drain(&rx)
            .into_iter()
            .map(|message| serde_json::from_str(&message).unwrap())
            .collect();
        assert_eq!(events.len(), 1, "the stale snapshot must be discarded");
        assert_eq!(events[0]["seq"], json!(1));
        assert_eq!(events[0]["payload"], json!({ "value": 2 }));
    }
}
