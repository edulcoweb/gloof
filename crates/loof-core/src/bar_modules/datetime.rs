//! The timer of the Date & time Module: a timer, a Pomodoro, a stopwatch and simple alarms,
//! which the calendar Flyout starts and the clock chip counts.
//!
//! - State ([`engine`]): held here and not by a Bar, because a timer outlives a Bar and a restart
//!   of the host, and because two Bars show the same one. Every moment in it is an absolute
//!   instant; the file `timer-state.json`, next to the configuration, keeps it across a restart of
//!   the core, so that a timer that ended while gloof was closed ends, late, as soon as it opens.
//! - Waiting: one thread, parked on one waitable timer set to the **next absolute deadline** (the
//!   end of the session's stretch or the next alarm) and on an event the commands signal. It
//!   wakes only for a deadline or a command; with nothing armed it does not wake at all. A
//!   waitable timer on a wall-clock instant is signalled when the computer wakes up from a sleep
//!   that went past it, which a countdown would not be.
//! - Topic `datetime`: [`loof_ipc::datetime::TimerStatus`], published when the state changes and
//!   never once a second. The Bar subscribes only while it declares a Date & time Module, and its
//!   chip counts the remaining time itself, only while something counts.
//! - The end: a Windows toast ([`loof_winsys::toast`]) with the system reminder sound if the Module
//!   asked for it. The toast lands in the notification center, which the Bar's notifications
//!   Module lists; it is never a window of gloof's own, never a modal.
//! - Commands: `module.datetime.<name>` ([`loof_ipc::datetime::command`]). Detail: the status.

use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use loof_ipc::datetime::{MAX_MINUTES, Repeat, TimerStatus};
use loof_ipc::datetime::{TOPIC, command};
use serde_json::{Value, json};
use windows::Win32::System::Com::COINIT_MULTITHREADED;

use crate::publisher::Publisher;
use crate::service_supervisor::{ComApartment, ServiceContext, ServiceSupervisor};
use crate::state_store::StateStore;

mod engine;
mod wake;

use engine::{AlarmChange, Engine, Notice, Saved, Zone};
use wake::Wake;

/// What the provider needs of the outside, replaced by the tests.
struct Services {
    zone: Arc<dyn Zone>,
    /// Tells the person: a toast.
    notify: Box<dyn Fn(&Notice) + Send + Sync>,
    /// The clock, in milliseconds since 1970.
    clock: Box<dyn Fn() -> i64 + Send + Sync>,
}

/// The state, shared between the provider's thread and the commands' (the detail lane).
struct Hub {
    inner: Mutex<Inner>,
    wake: Wake,
    services: Services,
}

struct Inner {
    engine: Engine,
    store: Option<StateStore<Saved>>,
}

static HUB: LazyLock<Option<Arc<Hub>>> = LazyLock::new(|| {
    let wake = match Wake::new() {
        Ok(wake) => wake,
        Err(error) => {
            eprintln!("[loof-core] datetime: no timer ({error})");
            return None;
        }
    };
    let path = crate::config::config_path()
        .and_then(|path| path.parent().map(|dir| dir.join("timer-state.json")));
    let store = path.and_then(|path| match StateStore::open(path) {
        Ok(store) => Some(store),
        Err(error) => {
            // A damaged file is never overwritten: the timer works, and does not persist.
            eprintln!("[loof-core] datetime: the timer state is not kept ({error})");
            None
        }
    });
    let engine = store
        .as_ref()
        .and_then(|store| store.snapshot().ok())
        .map(Engine::from_saved)
        .unwrap_or_default();
    Some(Arc::new(Hub {
        inner: Mutex::new(Inner { engine, store }),
        wake,
        services: Services {
            zone: Arc::new(WindowsZone),
            notify: Box::new(toast),
            clock: Box::new(now_ms),
        },
    }))
});

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}

fn toast(notice: &Notice) {
    if let Err(error) = loof_winsys::toast::show(&notice.title, &notice.body, notice.sound) {
        eprintln!("[loof-core] datetime: the notification was not shown ({error})");
    }
}

impl Hub {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Runs a change of the state, keeps it, and wakes the provider to publish it and re-arm.
    fn change<R>(&self, apply: impl FnOnce(&mut Engine, i64, &dyn Zone) -> R) -> R {
        let now = (self.services.clock)();
        let mut inner = self.lock();
        let result = apply(&mut inner.engine, now, self.services.zone.as_ref());
        inner.persist();
        drop(inner);
        self.wake.kick();
        result
    }

    fn status(&self) -> TimerStatus {
        self.lock().engine.status()
    }
}

impl Inner {
    fn persist(&self) {
        if let Some(store) = &self.store
            && let Err(error) = store.replace(self.engine.saved().clone())
        {
            eprintln!("[loof-core] datetime: the timer state was not saved ({error})");
        }
    }
}

/// Starts what publishes the `datetime` topic and waits for the deadlines.
pub(super) fn register(supervisor: &mut ServiceSupervisor, publisher: &Arc<Publisher>) {
    let publisher = publisher.clone();
    supervisor.spawn("provider-datetime", move |context| {
        let Some(hub) = HUB.as_ref() else {
            // No waitable timer (never seen): the commands refuse, and this thread has nothing to
            // do. It parks, so that the supervisor does not restart it in a loop.
            context.parked();
            while context.wait(std::time::Duration::from_secs(3600)) {}
            return Ok(());
        };
        run(context, &publisher, hub)
    });
}

fn run(context: ServiceContext, publisher: &Publisher, hub: &Arc<Hub>) -> Result<(), String> {
    // The toast is a WinRT call: this thread needs an apartment.
    let _apartment = ComApartment::initialize(COINIT_MULTITHREADED)?;
    let waker = hub.clone();
    context.on_stop(move || waker.wake.kick());
    {
        let now = (hub.services.clock)();
        let mut inner = hub.lock();
        inner.engine.revive(now, hub.services.zone.as_ref());
    }
    let mut published: Option<TimerStatus> = None;
    while !context.is_stopping() {
        let (notices, status, deadline) = {
            let now = (hub.services.clock)();
            let mut inner = hub.lock();
            let notices = inner.engine.step(now, hub.services.zone.as_ref());
            if !notices.is_empty() {
                inner.persist();
            }
            (notices, inner.engine.status(), inner.engine.next_deadline())
        };
        for notice in &notices {
            (hub.services.notify)(notice);
        }
        if published.as_ref() != Some(&status) {
            if let Ok(payload) = serde_json::to_value(&status) {
                publisher.publish(TOPIC, payload);
            }
            published = Some(status);
        }
        hub.wake.arm(deadline);
        // Nothing to report while it waits: a deadline, a command or the stop wakes it.
        context.parked();
        hub.wake.wait();
    }
    Ok(())
}

/// What the Flyout reads on demand: the state, as the topic carries it.
pub(super) fn detail() -> Result<Value, String> {
    let hub = HUB.as_ref().ok_or("datetime: the timer is not available")?;
    serde_json::to_value(hub.status()).map_err(|error| error.to_string())
}

/// The command `module.datetime.<name>`, on the detail lane of [`crate::system_worker`].
pub(super) fn command(name: &str, params: &Value) -> Result<Value, String> {
    let hub = HUB.as_ref().ok_or("datetime: the timer is not available")?;
    command_on(hub, name, params)
}

fn sound(params: &Value) -> bool {
    params.get("sound").and_then(Value::as_bool) != Some(false)
}

fn number(params: &Value, key: &str) -> Option<u64> {
    params.get(key).and_then(Value::as_u64)
}

fn bounded(params: &Value, key: &str, low: u64, high: u64) -> Result<u32, String> {
    number(params, key)
        .filter(|value| (low..=high).contains(value))
        .map(|value| value as u32)
        .ok_or_else(|| format!("datetime: {key} is a number from {low} to {high}"))
}

fn alarm_time(params: &Value) -> Result<(u8, u8), String> {
    Ok((
        bounded(params, "hour", 0, 23)? as u8,
        bounded(params, "minute", 0, 59)? as u8,
    ))
}

fn optional<T>(
    params: &Value,
    key: &str,
    read: impl Fn(&Value) -> Option<T>,
) -> Result<Option<T>, String> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => read(value)
            .map(Some)
            .ok_or_else(|| format!("datetime: {key} is not valid")),
    }
}

fn repeat_of(value: &Value) -> Option<Repeat> {
    value.as_str().and_then(Repeat::parse)
}

fn command_on(hub: &Hub, name: &str, params: &Value) -> Result<Value, String> {
    use command as c;
    let done = Ok(json!({}));
    match name {
        c::START_TIMER => {
            let milliseconds = number(params, "minutes").unwrap_or(0) * 60_000
                + number(params, "seconds").unwrap_or(0) * 1000;
            if milliseconds == 0 || milliseconds > u64::from(MAX_MINUTES) * 60_000 {
                return Err(format!(
                    "datetime: a timer is from 1 second to {MAX_MINUTES} minutes"
                ));
            }
            let sound = sound(params);
            hub.change(|engine, now, _| engine.start_timer(now, milliseconds, sound));
            done
        }
        c::START_POMODORO => {
            let focus = bounded(params, "focus", 1, 180)?;
            let rest = bounded(params, "rest", 1, 180)?;
            let rounds = bounded(params, "rounds", 1, 24)?;
            let sound = sound(params);
            hub.change(|engine, now, _| engine.start_pomodoro(now, focus, rest, rounds, sound));
            done
        }
        c::START_STOPWATCH => {
            hub.change(|engine, now, _| engine.start_stopwatch(now));
            done
        }
        c::PAUSE => {
            hub.change(|engine, now, _| engine.pause(now));
            done
        }
        c::RESUME => {
            hub.change(|engine, now, _| engine.resume(now));
            done
        }
        c::STOP => {
            hub.change(|engine, _, _| engine.stop());
            done
        }
        c::SKIP => {
            hub.change(|engine, now, _| engine.skip(now));
            done
        }
        c::EXTEND => {
            let seconds = bounded(params, "seconds", 1, MAX_MINUTES as u64 * 60)?;
            hub.change(|engine, now, _| engine.extend(now, seconds));
            done
        }
        c::RESTART => {
            hub.change(|engine, now, _| engine.restart(now));
            done
        }
        c::DISMISS => {
            hub.change(|engine, _, _| engine.dismiss());
            done
        }
        c::LAP => {
            hub.change(|engine, now, _| engine.lap(now));
            done
        }
        c::ADD_ALARM => {
            let time = alarm_time(params)?;
            let repeat = optional(params, "repeat", repeat_of)?.unwrap_or_default();
            let sound = sound(params);
            let id =
                hub.change(|engine, now, zone| engine.add_alarm(now, zone, time, repeat, sound))?;
            Ok(json!({ "id": id }))
        }
        c::UPDATE_ALARM => {
            let id = bounded(params, "id", 1, u32::MAX as u64)?;
            let change = AlarmChange {
                hour: optional(params, "hour", |v| {
                    v.as_u64().filter(|h| *h < 24).map(|h| h as u8)
                })?,
                minute: optional(params, "minute", |v| {
                    v.as_u64().filter(|m| *m < 60).map(|m| m as u8)
                })?,
                repeat: optional(params, "repeat", repeat_of)?,
                enabled: optional(params, "enabled", Value::as_bool)?,
                sound: optional(params, "sound", Value::as_bool)?,
            };
            hub.change(|engine, now, zone| engine.update_alarm(now, zone, id, change))?;
            done
        }
        c::REMOVE_ALARM => {
            let id = bounded(params, "id", 1, u32::MAX as u64)?;
            hub.change(|engine, _, _| engine.remove_alarm(id))?;
            done
        }
        c::DISMISS_ALARM => {
            hub.change(|engine, _, _| engine.dismiss_alarm());
            done
        }
        c::OPEN_CLOCK => {
            loof_winsys::shell::open_clock()?;
            done
        }
        _ => Err(super::unknown_command("datetime", name)),
    }
}

// ── The time zone of this computer ────────────────────────────────────────────────────────────

/// The zone of Windows, daylight saving included.
struct WindowsZone;

impl Zone for WindowsZone {
    fn local(&self, epoch_ms: i64) -> super::weather::zone::Local {
        use super::weather::zone::Zone as _;
        super::weather::zone::Windows.local(epoch_ms.div_euclid(1000))
    }

    fn instant(&self, (year, month, day): (i32, u32, u32), hour: u32, minute: u32) -> Option<i64> {
        use windows::Win32::Foundation::SYSTEMTIME;
        use windows::Win32::System::Time::TzSpecificLocalTimeToSystemTime;
        let local = SYSTEMTIME {
            wYear: u16::try_from(year).ok()?,
            wMonth: month as u16,
            wDay: day as u16,
            wHour: hour as u16,
            wMinute: minute as u16,
            ..SYSTEMTIME::default()
        };
        let mut universal = SYSTEMTIME::default();
        // SAFETY: two structures of this function; a null zone is the one in force.
        unsafe { TzSpecificLocalTimeToSystemTime(None, &local, &mut universal) }.ok()?;
        Some(
            super::weather::zone::epoch_of(
                i32::from(universal.wYear),
                u32::from(universal.wMonth),
                u32::from(universal.wDay),
                u32::from(universal.wHour),
                u32::from(universal.wMinute),
            ) * 1000,
        )
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    use super::super::weather::zone::{Local, utc};

    struct Utc;

    impl Zone for Utc {
        fn local(&self, epoch_ms: i64) -> Local {
            utc(epoch_ms.div_euclid(1000))
        }

        fn instant(&self, (y, m, d): (i32, u32, u32), hour: u32, minute: u32) -> Option<i64> {
            Some(super::super::weather::zone::epoch_of(y, m, d, hour, minute) * 1000)
        }
    }

    /// A hub whose clock is stopped at `now`.
    fn hub_at(now: i64) -> Arc<Hub> {
        Arc::new(Hub {
            inner: Mutex::new(Inner {
                engine: Engine::default(),
                store: None,
            }),
            wake: Wake::new().expect("a waitable timer"),
            services: Services {
                zone: Arc::new(Utc),
                notify: Box::new(|_| {}),
                clock: Box::new(move || now),
            },
        })
    }

    #[test]
    fn a_command_changes_the_state_and_a_bad_one_is_refused() {
        let hub = hub_at(1_000);
        command_on(&hub, "start_timer", &json!({ "minutes": 25 })).unwrap();
        let status = hub.status();
        let session = status.session.unwrap();
        assert_eq!(session.deadline, Some(1_000 + 1_500_000));
        command_on(&hub, "pause", &json!({})).unwrap();
        assert_eq!(hub.status().session.unwrap().rest_ms, 1_500_000);
        command_on(&hub, "stop", &json!({})).unwrap();
        assert_eq!(hub.status().session, None);
        for (name, params) in [
            ("start_timer", json!({})),
            ("start_timer", json!({ "minutes": 721 })),
            ("start_timer", json!({ "minutes": "5" })),
            ("start_pomodoro", json!({ "focus": 25, "rest": 5 })),
            ("extend", json!({ "seconds": 0 })),
            ("add_alarm", json!({ "hour": 24, "minute": 0 })),
            (
                "add_alarm",
                json!({ "hour": 7, "minute": 0, "repeat": "weekly" }),
            ),
            ("update_alarm", json!({ "id": 9 })),
            ("remove_alarm", json!({})),
            ("nothing_yet", json!({})),
        ] {
            assert!(command_on(&hub, name, &params).is_err(), "{name} {params}");
        }
    }

    /// The zone of this computer places a local time and reads it back, whatever the zone is.
    /// Only reads.
    #[test]
    fn the_windows_zone_places_a_local_time_and_reads_it_back() {
        let zone = WindowsZone;
        for (year, month, day) in [(2026, 1, 15), (2026, 7, 14)] {
            let epoch = super::super::weather::zone::epoch_of(year, month, day, 12, 0) * 1000;
            let local = zone.local(epoch);
            let back = zone.instant(
                (local.year, local.month, local.day),
                local.hour,
                local.minute,
            );
            assert_eq!(back, Some(epoch), "{local:?}");
        }
    }

    #[test]
    fn alarms_are_added_changed_and_removed_through_commands() {
        let hub = hub_at(super::super::weather::zone::epoch_of(2026, 10, 28, 6, 0) * 1000);
        let added = command_on(
            &hub,
            "add_alarm",
            &json!({ "hour": 7, "minute": 30, "repeat": "weekdays" }),
        )
        .unwrap();
        let id = added["id"].as_u64().unwrap();
        let alarm = hub.status().alarms[0].clone();
        assert_eq!(
            (alarm.hour, alarm.minute, alarm.repeat, alarm.enabled),
            (7, 30, Repeat::Weekdays, true)
        );
        command_on(&hub, "update_alarm", &json!({ "id": id, "enabled": false })).unwrap();
        assert!(!hub.status().alarms[0].enabled);
        command_on(&hub, "remove_alarm", &json!({ "id": id })).unwrap();
        assert!(hub.status().alarms.is_empty());
    }

    /// The provider thread, end to end: a timer of a second is armed on the waitable timer, the
    /// provider wakes by itself at the deadline, publishes the state and tells the person, once.
    #[test]
    fn the_provider_wakes_at_the_deadline_publishes_and_notifies_once() {
        use crate::publisher::Outbox;
        let notices: Arc<Mutex<Vec<Notice>>> = Arc::default();
        let hub = Arc::new(Hub {
            inner: Mutex::new(Inner {
                engine: Engine::default(),
                store: None,
            }),
            wake: Wake::new().expect("a waitable timer"),
            services: Services {
                zone: Arc::new(Utc),
                notify: {
                    let notices = notices.clone();
                    Box::new(move |notice| notices.lock().unwrap().push(notice.clone()))
                },
                clock: Box::new(now_ms),
            },
        });
        let publisher = Arc::new(Publisher::new());
        let outbox = Arc::new(Outbox::new());
        publisher.add_connection(1, outbox);
        publisher.subscribe(1, &[TOPIC.to_owned()]);
        let mut supervisor = ServiceSupervisor::new();
        let (shared, provider) = (hub.clone(), publisher.clone());
        supervisor.spawn("provider-datetime-test", move |context| {
            run(context, &provider, &shared)
        });
        // Nothing armed: the provider parks, and nothing is told.
        std::thread::sleep(Duration::from_millis(300));
        assert!(notices.lock().unwrap().is_empty());
        let started = Instant::now();
        // The shortest timer the command accepts is a second.
        command_on(
            &hub,
            "start_timer",
            &json!({ "seconds": 1, "sound": false }),
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while notices.lock().unwrap().is_empty() {
            assert!(Instant::now() < deadline, "the provider never woke");
            std::thread::sleep(Duration::from_millis(20));
        }
        let waited = started.elapsed();
        assert!(waited >= Duration::from_millis(900), "{waited:?}");
        assert!(waited < Duration::from_millis(2500), "{waited:?}");
        std::thread::sleep(Duration::from_millis(300));
        let told = notices.lock().unwrap().clone();
        assert_eq!(told.len(), 1, "it ends once: {told:?}");
        assert_eq!(told[0].title, "Timer ended");
        assert!(!told[0].sound);
        assert!(hub.status().session.unwrap().calls());
        supervisor.shutdown();
    }
}
