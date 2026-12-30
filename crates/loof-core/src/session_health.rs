use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use loof_ipc::SurfaceId;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SessionStatus {
    Awaiting {
        disconnected: Vec<SurfaceId>,
        cold: Vec<SurfaceId>,
    },
    Recovering {
        disconnected: Vec<SurfaceId>,
        cold: Vec<SurfaceId>,
    },
    Healthy,
    Degraded {
        disconnected: Vec<SurfaceId>,
        cold: Vec<SurfaceId>,
        stale: Vec<SurfaceId>,
    },
}

#[derive(Debug, Default)]
struct SurfaceHealth {
    connections: BTreeMap<u64, Option<Instant>>,
    recovery_started: Option<Instant>,
}

#[derive(Debug)]
struct State {
    generation: u64,
    started: Instant,
    ever_ready: bool,
    surfaces: BTreeMap<SurfaceId, SurfaceHealth>,
}

/// Readiness and liveness of every required product surface for the active UI-host generation.
pub struct SessionHealth {
    state: Mutex<State>,
    /// Told when a new generation begins: the connections of the previous one close at once,
    /// without each writer looking every half second.
    on_new_generation: Mutex<Option<GenerationHook>>,
}

/// What a new generation tells (the WebSocket server wakes its writers).
type GenerationHook = Box<dyn Fn() + Send + Sync>;

impl SessionHealth {
    pub fn new(required: impl IntoIterator<Item = SurfaceId>) -> Self {
        let surfaces = required
            .into_iter()
            .map(|surface| (surface, SurfaceHealth::default()))
            .collect();
        Self {
            state: Mutex::new(State {
                generation: 0,
                started: Instant::now(),
                ever_ready: false,
                surfaces,
            }),
            on_new_generation: Mutex::new(None),
        }
    }

    /// Runs `notify` each time a new generation begins.
    pub fn on_new_generation(&self, notify: impl Fn() + Send + Sync + 'static) {
        *self.on_new_generation.lock().unwrap() = Some(Box::new(notify));
    }

    pub fn begin_session(&self) -> u64 {
        self.begin_session_at(Instant::now())
    }

    /// Begins a session whose host shows `required`: the set of surfaces a Save may have changed
    /// since the last one. A surface that left is no longer waited for, one that came is.
    pub fn begin_session_for(&self, required: impl IntoIterator<Item = SurfaceId>) -> u64 {
        {
            let mut state = self.state.lock().unwrap();
            state.surfaces = required
                .into_iter()
                .map(|surface| (surface, SurfaceHealth::default()))
                .collect();
        }
        self.begin_session()
    }

    fn begin_session_at(&self, now: Instant) -> u64 {
        let generation = {
            let mut state = self.state.lock().unwrap();
            state.generation = state.generation.wrapping_add(1).max(1);
            state.started = now;
            state.ever_ready = false;
            for surface in state.surfaces.values_mut() {
                surface.connections.clear();
                surface.recovery_started = None;
            }
            state.generation
        };
        // Outside the state's lock: the writers it wakes ask `is_active` at once.
        if let Some(notify) = self.on_new_generation.lock().unwrap().as_ref() {
            notify();
        }
        generation
    }

    pub fn is_active(&self, generation: u64) -> bool {
        self.state.lock().unwrap().generation == generation
    }

    /// Register a successful `Hello`. Optional surfaces do not participate in product readiness.
    pub fn connect(&self, connection: u64, generation: u64, surface: &SurfaceId) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.generation != generation {
            return false;
        }
        if let Some(health) = state.surfaces.get_mut(surface) {
            health.connections.insert(connection, None);
        }
        true
    }

    pub fn heartbeat(&self, connection: u64) {
        self.heartbeat_at(connection, Instant::now());
    }

    fn heartbeat_at(&self, connection: u64, now: Instant) {
        let mut state = self.state.lock().unwrap();
        for surface in state.surfaces.values_mut() {
            if let Some(last) = surface.connections.get_mut(&connection) {
                *last = Some(now);
                surface.recovery_started = None;
                return;
            }
        }
    }

    pub fn disconnect(&self, connection: u64) {
        self.disconnect_at(connection, Instant::now());
    }

    fn disconnect_at(&self, connection: u64, now: Instant) {
        let mut state = self.state.lock().unwrap();
        for surface in state.surfaces.values_mut() {
            let removed = surface.connections.remove(&connection);
            if removed.flatten().is_some()
                && !surface.connections.values().any(Option::is_some)
                && surface.recovery_started.is_none()
            {
                surface.recovery_started = Some(now);
            }
        }
    }

    pub fn status(
        &self,
        readiness_timeout: Duration,
        heartbeat_timeout: Duration,
        disconnect_grace: Duration,
    ) -> SessionStatus {
        self.status_at(
            Instant::now(),
            readiness_timeout,
            heartbeat_timeout,
            disconnect_grace,
        )
    }

    fn status_at(
        &self,
        now: Instant,
        readiness_timeout: Duration,
        heartbeat_timeout: Duration,
        disconnect_grace: Duration,
    ) -> SessionStatus {
        let mut state = self.state.lock().unwrap();
        let mut disconnected = BTreeSet::new();
        let mut cold = BTreeSet::new();
        let mut stale = BTreeSet::new();
        let mut recovering_disconnected = BTreeSet::new();
        let mut recovering_cold = BTreeSet::new();

        for (id, health) in &state.surfaces {
            if health.connections.is_empty() {
                if state.ever_ready
                    && health.recovery_started.is_some_and(|started| {
                        now.saturating_duration_since(started) < disconnect_grace
                    })
                {
                    recovering_disconnected.insert(id.clone());
                } else {
                    disconnected.insert(id.clone());
                }
                continue;
            }
            let newest = health.connections.values().filter_map(|last| *last).max();
            match newest {
                None => {
                    if state.ever_ready
                        && health.recovery_started.is_some_and(|started| {
                            now.saturating_duration_since(started) < disconnect_grace
                        })
                    {
                        recovering_cold.insert(id.clone());
                    } else {
                        cold.insert(id.clone());
                    }
                }
                Some(last) if now.saturating_duration_since(last) > heartbeat_timeout => {
                    stale.insert(id.clone());
                }
                Some(_) => {}
            }
        }

        if disconnected.is_empty()
            && cold.is_empty()
            && stale.is_empty()
            && recovering_disconnected.is_empty()
            && recovering_cold.is_empty()
        {
            state.ever_ready = true;
            return SessionStatus::Healthy;
        }

        if state.ever_ready && disconnected.is_empty() && cold.is_empty() && stale.is_empty() {
            return SessionStatus::Recovering {
                disconnected: recovering_disconnected.into_iter().collect(),
                cold: recovering_cold.into_iter().collect(),
            };
        }

        let disconnected = disconnected.into_iter().collect();
        let cold = cold.into_iter().collect();
        if state.ever_ready || now.saturating_duration_since(state.started) > readiness_timeout {
            SessionStatus::Degraded {
                disconnected,
                cold,
                stale: stale.into_iter().collect(),
            }
        } else {
            SessionStatus::Awaiting { disconnected, cold }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(value: &str) -> SurfaceId {
        SurfaceId::new_public(value).unwrap()
    }

    /// Each new generation is told, after the state already says the old one is gone.
    #[test]
    fn a_new_generation_is_told_once_it_is_active() {
        let health = std::sync::Arc::new(SessionHealth::new([id("bar")]));
        let first = health.begin_session();
        let seen = std::sync::Arc::new(Mutex::new(Vec::new()));
        let (told, reader) = (seen.clone(), health.clone());
        health.on_new_generation(move || {
            told.lock().unwrap().push(reader.is_active(first));
        });
        let second = health.begin_session_for([id("bar"), id("dock")]);
        assert_ne!(first, second);
        assert_eq!(*seen.lock().unwrap(), [false]);
    }

    #[test]
    fn every_required_surface_needs_hello_and_a_first_heartbeat() {
        let now = Instant::now();
        let health = SessionHealth::new([id("bar"), id("dock")]);
        let generation = health.begin_session_at(now);
        assert!(health.connect(1, generation, &id("bar")));
        health.heartbeat_at(1, now);
        assert_eq!(
            health.status_at(
                now,
                Duration::from_secs(30),
                Duration::from_secs(3),
                Duration::from_secs(2),
            ),
            SessionStatus::Awaiting {
                disconnected: vec![id("dock")],
                cold: vec![]
            }
        );
        assert!(health.connect(2, generation, &id("dock")));
        assert!(matches!(
            health.status_at(
                now,
                Duration::from_secs(30),
                Duration::from_secs(3),
                Duration::from_secs(2),
            ),
            SessionStatus::Awaiting { cold, .. } if cold == vec![id("dock")]
        ));
        health.heartbeat_at(2, now);
        assert_eq!(
            health.status_at(
                now,
                Duration::from_secs(30),
                Duration::from_secs(3),
                Duration::from_secs(2),
            ),
            SessionStatus::Healthy
        );
    }

    #[test]
    fn one_stale_surface_degrades_an_established_session() {
        let now = Instant::now();
        let health = SessionHealth::new([id("bar"), id("dock")]);
        let generation = health.begin_session_at(now);
        assert!(health.connect(1, generation, &id("bar")));
        assert!(health.connect(2, generation, &id("dock")));
        health.heartbeat_at(1, now);
        health.heartbeat_at(2, now);
        assert_eq!(
            health.status_at(
                now,
                Duration::from_secs(30),
                Duration::from_secs(3),
                Duration::from_secs(2),
            ),
            SessionStatus::Healthy
        );
        health.heartbeat_at(1, now + Duration::from_secs(4));
        assert_eq!(
            health.status_at(
                now + Duration::from_secs(4),
                Duration::from_secs(30),
                Duration::from_secs(3),
                Duration::from_secs(2),
            ),
            SessionStatus::Degraded {
                disconnected: vec![],
                cold: vec![],
                stale: vec![id("dock")]
            }
        );
    }

    /// A host relaunched with a new set of surfaces is healthy once every surface of that set
    /// is, whatever the previous set waited for.
    #[test]
    fn a_new_set_of_surfaces_is_what_the_next_session_waits_for() {
        let health = SessionHealth::new([id("bar"), id("dock")]);
        let first = health.begin_session();
        let generation = health.begin_session_for([id("bar"), id("side")]);
        assert_ne!(first, generation);
        assert!(!health.is_active(first));
        assert!(health.connect(1, generation, &id("bar")));
        assert!(health.connect(2, generation, &id("side")));
        health.heartbeat(1);
        let status = |health: &SessionHealth| {
            health.status(
                Duration::from_secs(30),
                Duration::from_secs(3),
                Duration::from_secs(2),
            )
        };
        assert!(
            matches!(status(&health), SessionStatus::Awaiting { cold, .. } if cold == vec![id("side")]),
            "the new surface is waited for"
        );
        health.heartbeat(2);
        assert_eq!(
            status(&health),
            SessionStatus::Healthy,
            "the Dock that left is not"
        );
    }

    #[test]
    fn stale_generation_cannot_revive_the_current_session() {
        let health = SessionHealth::new([id("bar")]);
        let old = health.begin_session();
        let current = health.begin_session();
        assert!(!health.connect(1, old, &id("bar")));
        assert!(health.connect(2, current, &id("bar")));
    }

    #[test]
    fn a_ready_surface_can_reconnect_and_heartbeat_within_the_grace() {
        let now = Instant::now();
        let health = SessionHealth::new([id("bar")]);
        let generation = health.begin_session_at(now);
        health.connect(1, generation, &id("bar"));
        health.heartbeat_at(1, now);
        assert_eq!(
            health.status_at(
                now,
                Duration::from_secs(30),
                Duration::from_secs(3),
                Duration::from_secs(2),
            ),
            SessionStatus::Healthy
        );
        health.disconnect_at(1, now);
        assert_eq!(
            health.status_at(
                now + Duration::from_millis(500),
                Duration::from_secs(30),
                Duration::from_secs(3),
                Duration::from_secs(2),
            ),
            SessionStatus::Recovering {
                disconnected: vec![id("bar")],
                cold: vec![],
            }
        );
        assert!(health.connect(2, generation, &id("bar")));
        assert_eq!(
            health.status_at(
                now + Duration::from_secs(1),
                Duration::from_secs(30),
                Duration::from_secs(3),
                Duration::from_secs(2),
            ),
            SessionStatus::Recovering {
                disconnected: vec![],
                cold: vec![id("bar")],
            }
        );
        health.heartbeat_at(2, now + Duration::from_millis(1_100));
        assert_eq!(
            health.status_at(
                now + Duration::from_millis(1_100),
                Duration::from_secs(30),
                Duration::from_secs(3),
                Duration::from_secs(2),
            ),
            SessionStatus::Healthy
        );
    }

    #[test]
    fn an_unrecovered_disconnect_degrades_when_the_grace_expires() {
        let now = Instant::now();
        let health = SessionHealth::new([id("bar")]);
        let generation = health.begin_session_at(now);
        health.connect(1, generation, &id("bar"));
        health.heartbeat_at(1, now);
        assert_eq!(
            health.status_at(
                now,
                Duration::from_secs(30),
                Duration::from_secs(3),
                Duration::from_secs(2),
            ),
            SessionStatus::Healthy
        );
        health.disconnect_at(1, now);
        assert_eq!(
            health.status_at(
                now + Duration::from_secs(2),
                Duration::from_secs(30),
                Duration::from_secs(3),
                Duration::from_secs(2),
            ),
            SessionStatus::Degraded {
                disconnected: vec![id("bar")],
                cold: vec![],
                stale: vec![],
            }
        );
    }

    #[test]
    fn a_cold_replacement_connected_before_the_old_socket_closes_keeps_the_grace() {
        let now = Instant::now();
        let health = SessionHealth::new([id("bar")]);
        let generation = health.begin_session_at(now);
        health.connect(1, generation, &id("bar"));
        health.heartbeat_at(1, now);
        assert_eq!(
            health.status_at(
                now,
                Duration::from_secs(30),
                Duration::from_secs(3),
                Duration::from_secs(2),
            ),
            SessionStatus::Healthy
        );

        assert!(health.connect(2, generation, &id("bar")));
        health.disconnect_at(1, now + Duration::from_millis(100));
        assert_eq!(
            health.status_at(
                now + Duration::from_millis(500),
                Duration::from_secs(30),
                Duration::from_secs(3),
                Duration::from_secs(2),
            ),
            SessionStatus::Recovering {
                disconnected: vec![],
                cold: vec![id("bar")],
            }
        );
    }

    #[test]
    fn slow_multisurface_startup_uses_a_distinct_readiness_deadline() {
        let now = Instant::now();
        let health = SessionHealth::new([id("bar"), id("dock")]);
        let generation = health.begin_session_at(now);
        assert!(health.connect(1, generation, &id("bar")));
        health.heartbeat_at(1, now + Duration::from_secs(6));

        assert_eq!(
            health.status_at(
                now + Duration::from_secs(6),
                Duration::from_secs(30),
                Duration::from_secs(5),
                Duration::from_secs(2),
            ),
            SessionStatus::Awaiting {
                disconnected: vec![id("dock")],
                cold: vec![],
            }
        );
        assert_eq!(
            health.status_at(
                now + Duration::from_secs(31),
                Duration::from_secs(30),
                Duration::from_secs(5),
                Duration::from_secs(2),
            ),
            SessionStatus::Degraded {
                disconnected: vec![id("dock")],
                cold: vec![],
                stale: vec![id("bar")],
            }
        );
    }
}
