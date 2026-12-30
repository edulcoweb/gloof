//! The GPU Bar Module: the load, the video memory and the temperature of each graphics card,
//! and the apps using it most.
//!
//! - Sources, all without a driver of any vendor: the PDH counters `GPU Engine` (load, per process)
//!   and `GPU Adapter Memory` ([`counters`]); the graphics kernel interface (D3DKMT) for the kind,
//!   name and memory size of each card and for its temperature, `KMTQAITYPE_ADAPTERPERFDATA`,
//!   WDDM 2.4 ([`adapters`]).
//! - Which cards count: the real ones. A DisplayLink dock or another USB display is an indirect
//!   display device, the Microsoft Basic Render Driver a software device, an NPU a compute-only
//!   one: none of them has a graphics engine to load, and listing them would show cards that
//!   draw nothing ([`adapters::is_real_gpu`]).
//! - Topic `gpu`: [`loof_ipc::gpu::GpuStatus`] every 1.5 s, the cpu cadence, and only while a Bar
//!   subscribes (it does so only while it declares the Module). Nothing is opened, queried or
//!   kept without a subscriber: the PDH query and the card handles exist for the time of a
//!   subscription. A payload equal to the last one is not published again.
//! - Detail: the apps that use a card most. The engine counters already hold every process, so the
//!   provider keeps the largest ones with each sample and the Flyout's request only names them: no
//!   second query, and no PDH call on the detail lane.
//! - No command: the Flyout's action opens Task Manager (`system.task_manager`).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use loof_ipc::gpu::{GpuDetail, GpuStatus, TOPIC};
use serde_json::Value;

use crate::publisher::Publisher;
use crate::service_supervisor::{ServiceContext, ServiceSupervisor};

mod adapters;
mod counters;

use adapters::{Cards, Figures};
use counters::{Counters, Luid, Reading};

/// The rhythm of the provider.
#[derive(Clone, Copy)]
struct Pace {
    /// How often a card is sampled while a Bar declares the Module: the cpu cadence.
    sample: Duration,
    /// How long the first sample after a subscription waits for the counters to have a rate.
    /// Short on purpose: the chip should not wait a full cadence to say something.
    prime: Duration,
    /// How often the provider looks for a subscriber when there is none. The publisher has no
    /// wake-up on a subscription, and cpu looks every 1.5 s; this thread costs a lock at this
    /// rhythm, and a Module declared in Settings shows its first value within it.
    idle: Duration,
    /// How long a machine without GPU counters waits before looking again (a driver installed, a
    /// session resumed): it publishes an empty list once and stays quiet.
    retry: Duration,
}

const PACE: Pace = Pace {
    sample: Duration::from_millis(1500),
    prime: Duration::from_millis(600),
    idle: Duration::from_secs(5),
    retry: Duration::from_secs(60),
};

/// A list of apps older than this was measured before the Flyout was last closed.
const STALE: Duration = Duration::from_secs(10);

/// The largest processes of the last sample, for the Flyout.
#[derive(Clone)]
struct Apps {
    at: Instant,
    /// (pid, load), largest first.
    top: Vec<(u32, f32)>,
}

static APPS: Mutex<Option<Apps>> = Mutex::new(None);

fn apps_slot() -> std::sync::MutexGuard<'static, Option<Apps>> {
    APPS.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// Starts what publishes the `gpu` topic.
pub(super) fn register(supervisor: &mut ServiceSupervisor, publisher: &Arc<Publisher>) {
    let publisher = publisher.clone();
    supervisor.spawn("provider-gpu", move |context| {
        run(context, &publisher, PACE)
    });
}

/// What exists while a Bar declares the Module.
struct Session {
    counters: Counters,
    cards: Cards,
    real: HashSet<Luid>,
    fahrenheit: bool,
}

impl Session {
    /// `None` without GPU counters or without any real card.
    fn open() -> Option<Self> {
        let counters = Counters::open()?;
        let cards = Cards::open();
        if cards.cards().is_empty() {
            return None;
        }
        let real = cards.cards().iter().map(|card| card.luid).collect();
        Some(Self {
            counters,
            cards,
            real,
            fahrenheit: uses_fahrenheit(),
        })
    }

    /// One sample: the status to publish and the processes of the Flyout. `None` while PDH has
    /// nothing to say yet.
    fn sample(&self) -> Option<(GpuStatus, Reading)> {
        if !self.counters.collect() {
            return None;
        }
        let reading = counters::aggregate(&self.counters.engines(), &self.real);
        let temperatures = self.temperatures(&reading.loads);
        let status = GpuStatus {
            adapters: adapters::build(
                self.cards.cards(),
                &Figures {
                    loads: &reading.loads,
                    dedicated: &self.counters.dedicated(),
                    shared: &self.counters.shared(),
                    temperatures: &temperatures,
                },
            ),
            fahrenheit: self.fahrenheit,
        };
        Some((status, reading))
    }

    /// The temperature of each card that reports one. A card that may sleep is not asked unless
    /// it is working: the question would be what keeps it awake.
    fn temperatures(&self, loads: &HashMap<Luid, f32>) -> HashMap<Luid, f32> {
        self.cards
            .cards()
            .iter()
            .filter(|card| !card.may_sleep || loads.get(&card.luid).is_some_and(|load| *load > 0.))
            .filter_map(|card| Some((card.luid, card.temperature()?)))
            .collect()
    }
}

/// Whether the Windows measurement system is the American one, which says temperatures in
/// Fahrenheit.
fn uses_fahrenheit() -> bool {
    use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_IMEASURE, LOCALE_RETURN_NUMBER};
    use windows::core::PCWSTR;

    let mut measure = [0u16; 2];
    // SAFETY: a null name is the locale of the user; with LOCALE_RETURN_NUMBER the buffer
    // receives a 32-bit number: two units.
    let written = unsafe {
        GetLocaleInfoEx(
            PCWSTR::null(),
            LOCALE_IMEASURE | LOCALE_RETURN_NUMBER,
            Some(&mut measure),
        )
    };
    // 0 is metric, 1 is the American system.
    written > 0 && measure[0] == 1 && measure[1] == 0
}

fn run(context: ServiceContext, publisher: &Publisher, pace: Pace) -> Result<(), String> {
    let mut session: Option<Session> = None;
    let mut published: Option<GpuStatus> = None;
    let mut wait = pace.idle;
    while context.wait(wait) {
        context.heartbeat();
        if !publisher.has_subscribers(TOPIC) {
            // Nobody listens: what was open is closed, and what was measured is forgotten.
            session = None;
            published = None;
            *apps_slot() = None;
            wait = pace.idle;
            continue;
        }
        wait = pace.sample;
        if session.is_none() {
            let Some(opened) = Session::open() else {
                // No GPU counters or no real card: an empty list tells the Bar to draw nothing.
                if published.as_ref() != Some(&GpuStatus::default()) {
                    publish(publisher, &GpuStatus::default());
                    published = Some(GpuStatus::default());
                }
                wait = pace.retry;
                continue;
            };
            // A rate needs two samples: the first one only primes the counters.
            opened.counters.collect();
            session = Some(opened);
            wait = pace.prime;
            continue;
        }
        let Some((status, reading)) = session.as_ref().and_then(Session::sample) else {
            continue;
        };
        *apps_slot() = Some(Apps {
            at: Instant::now(),
            top: reading.apps,
        });
        if published.as_ref() != Some(&status) {
            publish(publisher, &status);
            published = Some(status);
        }
    }
    Ok(())
}

fn publish(publisher: &Publisher, status: &GpuStatus) {
    if let Ok(payload) = serde_json::to_value(status) {
        publisher.publish(TOPIC, payload);
    }
}

/// What the Flyout reads on demand (`system.module_detail` with `{ "module": "gpu" }`), on the
/// detail lane of [`crate::system_worker`]: the apps of the last sample, named. Not ready before
/// the first one, or when the provider has stopped measuring.
pub(super) fn detail() -> Result<Value, String> {
    let apps = apps_slot().clone().filter(|apps| apps.at.elapsed() < STALE);
    let detail = match apps {
        Some(apps) => GpuDetail {
            ready: true,
            top: crate::module_detail::top_apps(
                apps.top
                    .into_iter()
                    .map(|(pid, load)| (pid, f64::from(load))),
                "System",
            ),
        },
        None => GpuDetail::default(),
    };
    serde_json::to_value(detail).map_err(|error| error.to_string())
}

/// The command `module.gpu.<name>`, on the detail lane of [`crate::system_worker`].
pub(super) fn command(name: &str, _params: &Value) -> Result<Value, String> {
    Err(super::unknown_command("gpu", name))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// The tests that read the slot of the apps, or run the provider, one at a time.
    static LOCK: Mutex<()> = Mutex::new(());

    /// Reads the real machine once and prints it (`cargo test -p loof-core --lib gpu_spike --
    /// --ignored --nocapture`): the spike, not a test of behaviour.
    #[test]
    #[ignore = "reads this machine's GPU counters and kernel interface"]
    fn gpu_spike_prints_what_this_machine_returns() {
        // Every adapter the kernel interface lists, real or not, with its type bits.
        let all = adapters::describe_all();
        println!("--- D3DKMT adapters ({}) ---", all.len());
        for line in &all {
            println!("{line}");
        }
        let cards = Cards::open();
        println!("--- real cards ({}) ---", cards.cards().len());
        for card in cards.cards() {
            println!(
                "{} luid={} discrete={} may_sleep={} dedicated={} MiB shared={} MiB temperature={:?}",
                card.name,
                card.luid.id(),
                card.discrete,
                card.may_sleep,
                card.dedicated >> 20,
                card.shared >> 20,
                card.temperature(),
            );
        }
        let counters = Counters::open();
        println!("--- PDH counters open: {} ---", counters.is_some());
        let Some(counters) = counters else { return };
        let real: HashSet<Luid> = cards.cards().iter().map(|card| card.luid).collect();
        counters.collect();
        std::thread::sleep(Duration::from_millis(1000));
        let started = Instant::now();
        counters.collect();
        let engines = counters.engines();
        let dedicated = counters.dedicated();
        let shared = counters.shared();
        println!(
            "collect + 3 formatted arrays: {:?} for {} engine instances",
            started.elapsed(),
            engines.len()
        );
        let reading = counters::aggregate(&engines, &real);
        println!("loads: {:?}", reading.loads);
        println!("apps: {:?}", reading.apps);
        println!("dedicated: {dedicated:?}");
        println!("shared: {shared:?}");
        let luids: HashSet<Luid> = engines.iter().map(|sample| sample.luid).collect();
        println!("luids in the engine counters: {luids:?}");
        for luid in &luids {
            let mut engine_ids: Vec<_> = engines
                .iter()
                .filter(|sample| sample.luid == *luid)
                .map(|sample| sample.engine)
                .collect();
            engine_ids.sort_unstable();
            engine_ids.dedup();
            println!("engines of {}: {engine_ids:?}", luid.id());
        }
        let session = Session::open().expect("a session");
        session.counters.collect();
        std::thread::sleep(Duration::from_millis(1500));
        let (status, _) = session.sample().expect("a sample");
        println!("status: {}", serde_json::to_string_pretty(&status).unwrap());
        println!("fahrenheit: {}", uses_fahrenheit());
        println!(
            "top apps: {:?}",
            crate::module_detail::top_apps(
                reading
                    .apps
                    .iter()
                    .map(|(pid, load)| (*pid, f64::from(*load))),
                "System"
            )
        );
    }

    #[test]
    fn the_detail_is_ready_with_a_fresh_sample_and_empty_otherwise() {
        let _only = LOCK.lock().unwrap_or_else(|poison| poison.into_inner());
        let read = || serde_json::from_value::<GpuDetail>(detail().unwrap()).unwrap();
        *apps_slot() = None;
        assert!(!read().ready);
        *apps_slot() = Some(Apps {
            at: Instant::now() - STALE - Duration::from_secs(1),
            top: Vec::new(),
        });
        assert!(!read().ready, "a stale sample says nothing");
        *apps_slot() = Some(Apps {
            at: Instant::now(),
            top: Vec::new(),
        });
        let detail = read();
        assert!(
            detail.ready,
            "a sample with no busy process is ready, and empty"
        );
        assert!(detail.top.is_empty());
        *apps_slot() = None;
    }

    #[test]
    fn the_busiest_apps_are_named_even_when_their_process_cannot_be_opened() {
        // This test process opens, the System process (pid 4) never does: the process list names it.
        let top = crate::module_detail::top_apps([(std::process::id(), 5.), (4, 9.)], "Unknown");
        assert_eq!(top.len(), 2);
        assert_eq!(top[0].name, "System");
        assert_eq!(top[0].value, 9.);
        assert_ne!(top[1].name, "Unknown");
        // A process that left meanwhile has no name left but the fallback.
        let top = crate::module_detail::top_apps([(u32::MAX - 3, 1.)], "Unknown");
        assert_eq!(top[0].name, "Unknown");
    }

    /// The provider end to end on a machine of any kind: nothing is read or published without a
    /// subscriber, a subscription brings a payload that reads as a [`GpuStatus`] (an empty list on
    /// a machine without a graphics card), and an unsubscription forgets what was measured. The
    /// real machine is read, never changed.
    #[test]
    fn the_provider_works_only_while_the_topic_has_a_subscriber() {
        use crate::publisher::Outbox;

        let _only = LOCK.lock().unwrap_or_else(|poison| poison.into_inner());
        *apps_slot() = None;
        let publisher = Arc::new(Publisher::new());
        let outbox = Arc::new(Outbox::new());
        publisher.add_connection(1, outbox.clone());
        let mut supervisor = ServiceSupervisor::new();
        let pace = Pace {
            sample: Duration::from_millis(40),
            prime: Duration::from_millis(20),
            idle: Duration::from_millis(20),
            retry: Duration::from_millis(40),
        };
        let provider = publisher.clone();
        supervisor.spawn("provider-gpu-test", move |context| {
            run(context, &provider, pace)
        });

        // Without a subscriber: nothing is published, nothing is kept.
        std::thread::sleep(Duration::from_millis(300));
        assert!(outbox.try_take().is_none());
        assert!(apps_slot().is_none());

        // With one: a payload that reads.
        publisher.subscribe(1, &[TOPIC.to_owned()]);
        let deadline = Instant::now() + Duration::from_secs(10);
        let payload = loop {
            if let Some(message) = outbox.try_take() {
                let message: Value = serde_json::from_str(&message).unwrap();
                assert_eq!(message["topic"], TOPIC);
                break message["payload"].clone();
            }
            assert!(Instant::now() < deadline, "no payload was published");
            std::thread::sleep(Duration::from_millis(20));
        };
        let status = GpuStatus::from_payload(&payload).expect("a payload that reads");
        for adapter in &status.adapters {
            assert!(!adapter.name.is_empty());
            assert!((0. ..=100.).contains(&adapter.load));
        }
        // A machine with a card also keeps the apps of its samples for the Flyout.
        if !status.adapters.is_empty() {
            let deadline = Instant::now() + Duration::from_secs(10);
            while apps_slot().is_none() {
                assert!(Instant::now() < deadline, "no sample was kept");
                std::thread::sleep(Duration::from_millis(20));
            }
        }

        // Nobody listens any more: what was measured is forgotten.
        publisher.unsubscribe(1, &[TOPIC.to_owned()]);
        let deadline = Instant::now() + Duration::from_secs(10);
        while apps_slot().is_some() {
            assert!(Instant::now() < deadline, "the sample was not forgotten");
            std::thread::sleep(Duration::from_millis(20));
        }
        supervisor.shutdown();
    }

    #[test]
    fn the_module_has_no_command_yet() {
        let error = command("open", &json!({})).unwrap_err();
        assert!(error.contains("gpu"));
    }
}
