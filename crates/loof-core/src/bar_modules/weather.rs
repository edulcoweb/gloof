//! The Weather Bar Module: the forecast of MET Norway's Locationforecast 2.0 for the place
//! the person typed, as the chip and the Flyout of a Bar show it.
//!
//! - Source ([`http`]): one HTTPS request to `api.met.no`, compact format, with the identifying
//!   `User-Agent` their terms require. The answer's `Expires` is the real schedule: the next
//!   request is never before it, nor before `interval` minutes after the last one (the floor, the
//!   Module's option), and carries `If-Modified-Since` so that an unchanged forecast costs them a
//!   `304`. An error is followed by a back-off of 5 minutes doubling to an hour (half an hour at
//!   least after a `403` or a `429`): never a tight retry.
//! - The place: the Bar tells the core with `module.weather.watch` (its Module's coordinates and
//!   interval). There is no other source: no IP geolocation, no guess. No place, no request.
//! - Topic `weather`: [`loof_ipc::weather::WeatherStatus`], published when it changes. The provider
//!   asks nothing and publishes nothing without a subscriber (the Bar subscribes only while it
//!   declares the Module); it keeps what it has, so that a Module toggled in Settings does not
//!   ask again before the `Expires`. It sleeps until the next request is due, a command comes, or
//!   [`Pace::watch`] has passed (to see that anyone still listens and to age the "now" of the
//!   status after a sleep of the computer).
//! - Offline: no request while Windows says there is no internet access (a local call, looked at
//!   again every minute: [`OFFLINE_RETRY`]); the last forecast stays, marked offline.
//! - The request runs on a worker thread of its own, never on the provider's thread (which would
//!   hold the shutdown for the length of a request) and never on the UI or the WebSocket read
//!   thread.
//! - Sunrise and sunset are computed locally ([`sun`]); the hours, the weekday names and the
//!   clock are those of the computer ([`zone`]).
//! - Detail: none, the topic holds everything the Flyout shows. Commands: `module.weather.watch`,
//!   and for Settings `module.weather.search` and `module.weather.locate` ([`places`]).
//!
//! The real calls (the service, the connection, the clock) are behind traits, so that the
//! scheduling and the status are tested without a network.

use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use loof_ipc::weather::{State, TOPIC, Watch, WeatherStatus};
use serde_json::{Value, json};
use windows::Win32::System::Com::COINIT_MULTITHREADED;

use crate::publisher::Publisher;
use crate::service_supervisor::{ComApartment, ServiceContext, ServiceSupervisor};

mod http;
mod model;
mod places;
#[cfg(test)]
mod spike;
mod sun;
pub(super) mod zone;

use http::{Fetcher, Reply};
use model::Forecast;
use zone::Zone;

/// The rhythm of the provider.
#[derive(Clone, Copy)]
struct Pace {
    /// How often the provider looks for a subscriber when there is none (gpu, bluetooth and
    /// brightness do the same: the publisher has no wake-up on a subscription).
    idle: Duration,
    /// How long it sleeps at most while it is subscribed: the status is rebuilt each time (the
    /// "now" of the hours moves on, a sleep of the computer is over) and published if it differs.
    /// A command or the end of a request wakes it at once.
    watch: Duration,
}

const PACE: Pace = Pace {
    idle: Duration::from_secs(5),
    watch: Duration::from_secs(30),
};

/// How long the provider waits for the end of a request between two looks at whether it must stop.
const REQUEST_LOOK: Duration = Duration::from_millis(200);

/// How long after a change of place the request waits: a place typed digit by digit in Settings
/// must not make a request for each digit.
const SETTLE: i64 = 4;

/// How long to wait before looking at the connection again while offline. A local call and no
/// request: the fallback to an event, which the connection's `NetworkStatusChanged` would give,
/// at a rhythm that costs nothing.
const OFFLINE_RETRY: i64 = 60;

/// The first back-off after an error, and the longest.
const BACKOFF_FIRST: i64 = 5 * 60;
const BACKOFF_LONGEST: i64 = 60 * 60;
/// The shortest wait after a refusal (`403`, `429`): the service asked us to slow down.
const REFUSED_WAIT: i64 = 30 * 60;

/// Whether Windows says the computer has internet access.
trait Net: Send + Sync {
    fn online(&self) -> bool;
}

/// The connection profile of Windows. A computer that cannot say is taken as online: the request
/// itself will tell.
struct Windows;

impl Net for Windows {
    fn online(&self) -> bool {
        use windows::Networking::Connectivity::{NetworkConnectivityLevel, NetworkInformation};
        match NetworkInformation::GetInternetConnectionProfile() {
            Ok(profile) => profile
                .GetNetworkConnectivityLevel()
                .is_ok_and(|level| level == NetworkConnectivityLevel::InternetAccess),
            // No profile at all: nothing is connected.
            Err(_) => false,
        }
    }
}

/// Seconds since 1970, now.
fn clock() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() as i64)
}

/// The wait after `failures` errors in a row.
fn backoff(failures: u32) -> i64 {
    (BACKOFF_FIRST << failures.saturating_sub(1).min(8)).min(BACKOFF_LONGEST)
}

/// What the Module knows of the place it follows and of the forecast it has.
#[derive(Default)]
struct Engine {
    watch: Option<Watch>,
    forecast: Option<Forecast>,
    /// When the forecast was last checked (a `304` counts), seconds since 1970.
    checked: i64,
    last_modified: Option<String>,
    /// The earliest instant of the next request.
    next: i64,
    failures: u32,
    offline: bool,
}

/// What the provider sends to the service.
#[derive(Clone, Debug, PartialEq)]
struct Request {
    place: (f64, f64),
    if_modified_since: Option<String>,
}

impl Engine {
    /// The Bar's word on what to follow. A new place drops the forecast of the old one and waits
    /// [`SETTLE`] seconds; a longer interval pushes the next request back.
    fn follow(&mut self, watch: Option<Watch>, now: i64) {
        let old = self.watch;
        if old == watch {
            return;
        }
        let place_of = |watch: Option<Watch>| watch.and_then(|watch| watch.place);
        if place_of(old) != place_of(watch) {
            self.forecast = None;
            self.last_modified = None;
            self.failures = 0;
            self.offline = false;
            self.next = now + SETTLE;
        } else if let (Some(old), Some(new)) = (old, watch)
            && new.interval > old.interval
        {
            self.next = self.next.max(self.checked + i64::from(new.interval) * 60);
        }
        self.watch = watch;
    }

    fn place(&self) -> Option<(f64, f64)> {
        self.watch.and_then(|watch| watch.place)
    }

    /// Whether a request is due at `now`.
    fn due(&self, now: i64) -> bool {
        self.place().is_some() && now >= self.next
    }

    /// How long until a request is due: `None` without a place.
    fn until_next(&self, now: i64) -> Option<Duration> {
        self.place()?;
        Some(Duration::from_secs((self.next - now).max(0) as u64))
    }

    fn request(&self) -> Option<Request> {
        Some(Request {
            place: self.place()?,
            if_modified_since: self.forecast.as_ref().and(self.last_modified.clone()),
        })
    }

    /// Windows says there is no internet access: no request, and a new look in a minute.
    fn offline(&mut self, now: i64) {
        self.offline = true;
        self.next = now + OFFLINE_RETRY;
    }

    /// The end of the request for `place`. An answer for a place that is no longer the one
    /// followed is dropped.
    fn finished(&mut self, place: (f64, f64), now: i64, outcome: Result<Reply, String>) {
        if self.place() != Some(place) {
            return;
        }
        let interval = i64::from(self.watch.map_or(30, |watch| watch.interval)) * 60;
        let (error, status) = match outcome {
            Ok(reply) if reply.status == 200 => match model::parse(&reply.body) {
                Ok(forecast) => {
                    self.forecast = Some(forecast);
                    self.last_modified = reply.last_modified;
                    return self.succeeded(now, interval, reply.expires);
                }
                Err(error) => (error, None),
            },
            Ok(reply) if reply.status == 304 && self.forecast.is_some() => {
                if reply.last_modified.is_some() {
                    self.last_modified = reply.last_modified;
                }
                return self.succeeded(now, interval, reply.expires);
            }
            Ok(reply) => (
                format!("weather: the service answered {}", reply.status),
                Some(reply.status),
            ),
            Err(error) => (error, None),
        };
        eprintln!("[loof-core] {error}");
        self.failures = self.failures.saturating_add(1);
        let refused = matches!(status, Some(403 | 429));
        let wait = backoff(self.failures).max(if refused { REFUSED_WAIT } else { 0 });
        self.next = now + wait;
    }

    fn succeeded(&mut self, now: i64, interval: i64, expires: Option<i64>) {
        self.checked = now;
        self.failures = 0;
        self.offline = false;
        // The interval is the floor, `Expires` the schedule.
        self.next = (now + interval).max(expires.unwrap_or(0));
    }

    /// What the Module says now.
    fn status(&self, now: i64, zone: &dyn Zone) -> WeatherStatus {
        let Some(place) = self.place() else {
            return WeatherStatus::default();
        };
        match &self.forecast {
            Some(forecast) => WeatherStatus {
                offline: self.offline,
                ..model::status(forecast, place, now, self.checked, zone)
            },
            None => WeatherStatus {
                latitude: Some(place.0),
                longitude: Some(place.1),
                state: if self.failures > 0 {
                    State::Unavailable
                } else {
                    State::Loading
                },
                offline: self.offline,
                imperial: zone.imperial(),
                ..WeatherStatus::default()
            },
        }
    }
}

/// What the commands tell the provider.
struct Hub {
    wanted: Mutex<Wanted>,
    wake: Condvar,
}

#[derive(Default)]
struct Wanted {
    watch: Option<Watch>,
    /// Something changed that the provider has not looked at.
    changed: bool,
}

impl Hub {
    fn new() -> Self {
        Self {
            wanted: Mutex::new(Wanted::default()),
            wake: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Wanted> {
        self.wanted
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn set(&self, watch: Watch) {
        let mut wanted = self.lock();
        if wanted.watch != Some(watch) {
            wanted.watch = Some(watch);
            wanted.changed = true;
            drop(wanted);
            self.wake.notify_all();
        }
    }

    fn kick(&self) {
        self.lock().changed = true;
        self.wake.notify_all();
    }

    fn watch(&self) -> Option<Watch> {
        self.lock().watch
    }

    /// Sleeps until a command comes or `timeout` has passed.
    fn wait(&self, timeout: Duration, stopping: impl Fn() -> bool) {
        let mut wanted = self.lock();
        if !wanted.changed && !stopping() {
            wanted = self
                .wake
                .wait_timeout(wanted, timeout)
                .unwrap_or_else(|poison| poison.into_inner())
                .0;
        }
        wanted.changed = false;
    }
}

static HUB: LazyLock<Arc<Hub>> = LazyLock::new(|| Arc::new(Hub::new()));

/// What the provider calls out to.
#[derive(Clone)]
struct Services {
    fetcher: Arc<dyn Fetcher>,
    net: Arc<dyn Net>,
    zone: Arc<dyn Zone>,
    clock: fn() -> i64,
}

/// Starts what publishes the `weather` topic.
pub(super) fn register(supervisor: &mut ServiceSupervisor, publisher: &Arc<Publisher>) {
    let publisher = publisher.clone();
    supervisor.spawn("provider-weather", move |context| {
        let services = Services {
            fetcher: Arc::new(http::Service::new()),
            net: Arc::new(Windows),
            zone: Arc::new(zone::Windows),
            clock,
        };
        run(context, &publisher, PACE, &HUB, &services)
    });
}

type Answer = Result<Reply, String>;

/// The request on a thread of its own: the answer comes back on the channel.
fn spawn_request(fetcher: &Arc<dyn Fetcher>, request: Request) -> Receiver<Answer> {
    let (send, receive) = mpsc::channel();
    let fetcher = fetcher.clone();
    let worker = send.clone();
    let spawned = thread::Builder::new()
        .name("loof-weather-request".into())
        .spawn(move || {
            let _ = worker.send(fetcher.get(request.place, request.if_modified_since.as_deref()));
        });
    if spawned.is_err() {
        let _ = send.send(Err(
            "weather: a request thread could not be started".to_owned()
        ));
    }
    receive
}

fn run(
    context: ServiceContext,
    publisher: &Publisher,
    pace: Pace,
    hub: &Arc<Hub>,
    services: &Services,
) -> Result<(), String> {
    // The connection profile is a WinRT call: this thread needs an apartment.
    let _apartment = ComApartment::initialize(COINIT_MULTITHREADED)?;
    let waker = hub.clone();
    context.on_stop(move || waker.kick());
    let mut engine = Engine::default();
    let mut inflight: Option<((f64, f64), Receiver<Answer>)> = None;
    let mut published: Option<WeatherStatus> = None;
    while !context.is_stopping() {
        context.heartbeat();
        if !publisher.has_subscribers(TOPIC) {
            // Nobody listens: nothing is asked. What is known stays, small, until the next Bar.
            published = None;
            if !context.wait(pace.idle) {
                break;
            }
            continue;
        }
        let now = (services.clock)();
        engine.follow(hub.watch(), now);
        if let Some((place, receive)) = &inflight {
            let outcome = match receive.try_recv() {
                Ok(outcome) => Some(outcome),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err(
                    "weather: the request ended without an answer".to_owned(),
                )),
            };
            if let Some(outcome) = outcome {
                engine.finished(*place, now, outcome);
                inflight = None;
            }
        }
        if inflight.is_none()
            && engine.due(now)
            && let Some(request) = engine.request()
        {
            if services.net.online() {
                let place = request.place;
                inflight = Some((place, spawn_request(&services.fetcher, request)));
            } else {
                engine.offline(now);
            }
        }
        let status = engine.status(now, services.zone.as_ref());
        if published.as_ref() != Some(&status) {
            if let Ok(payload) = serde_json::to_value(&status) {
                publisher.publish(TOPIC, payload);
            }
            published = Some(status);
        }
        let wait = if inflight.is_some() {
            REQUEST_LOOK
        } else {
            engine
                .until_next(now)
                .map_or(pace.watch, |until| until.min(pace.watch))
                // Never a tight loop: an instant that is due and not served waits a beat.
                .max(Duration::from_millis(250))
        };
        context.expect_wait(wait);
        hub.wait(wait, || context.is_stopping());
    }
    Ok(())
}

/// What the Flyout reads on demand: nothing, the topic holds the forecast.
pub(super) fn detail() -> Result<Value, String> {
    Ok(json!({}))
}

/// The command `module.weather.<name>`, on the detail lane of [`crate::system_worker`]:
/// `watch` says which place and which interval the Bars follow.
pub(super) fn command(name: &str, params: &Value) -> Result<Value, String> {
    command_on(&HUB, name, params)
}

fn command_on(hub: &Hub, name: &str, params: &Value) -> Result<Value, String> {
    match name {
        "watch" => {
            hub.set(Watch::from_params(params)?);
            Ok(json!({}))
        }
        "search" => places::search(params),
        "locate" => places::locate(),
        _ => Err(super::unknown_command("weather", name)),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
    use std::time::Instant;

    use super::zone::{Utc, epoch_of};
    use super::*;

    const LYON: (f64, f64) = (45.7640, 4.8357);

    fn watch(place: Option<(f64, f64)>, interval: u32) -> Option<Watch> {
        Some(Watch { place, interval })
    }

    fn reply(status: u16, body: &str, expires: Option<i64>) -> Reply {
        Reply {
            status,
            body: body.to_owned(),
            expires,
            last_modified: (status == 200).then(|| "Thu, 29 Oct 2026 09:00:00 GMT".to_owned()),
        }
    }

    fn body() -> String {
        model::tests::fixture().to_string()
    }

    const T0: i64 = 1_793_000_000;

    fn ready(interval: u32, expires: Option<i64>) -> Engine {
        let mut engine = Engine::default();
        engine.follow(watch(Some(LYON), interval), T0);
        assert!(!engine.due(T0));
        engine.finished(LYON, T0 + SETTLE, Ok(reply(200, &body(), expires)));
        engine
    }

    #[test]
    fn without_a_place_nothing_is_due_and_the_status_is_empty() {
        let mut engine = Engine::default();
        assert!(!engine.due(T0 + 10_000) && engine.until_next(T0).is_none());
        assert_eq!(engine.request(), None);
        let zone = Utc { imperial: false };
        assert_eq!(engine.status(T0, &zone), WeatherStatus::default());
        engine.follow(watch(None, 30), T0);
        assert!(!engine.due(T0 + 10_000));
    }

    #[test]
    fn a_new_place_waits_a_few_seconds_so_that_typing_does_not_ask_for_each_digit() {
        let mut engine = Engine::default();
        engine.follow(watch(Some(LYON), 30), T0);
        assert!(!engine.due(T0 + SETTLE - 1));
        assert!(engine.due(T0 + SETTLE));
        engine.follow(watch(Some((45.7641, 4.8357)), 30), T0 + 2);
        assert!(!engine.due(T0 + SETTLE));
        assert!(engine.due(T0 + 2 + SETTLE));
        // The same place again changes nothing.
        engine.follow(watch(Some((45.7641, 4.8357)), 30), T0 + 100);
        assert_eq!(
            engine.until_next(T0 + 2).unwrap(),
            Duration::from_secs(SETTLE as u64)
        );
    }

    #[test]
    fn the_next_request_is_never_before_the_expires_nor_before_the_interval() {
        // Expires after the interval: Expires is the schedule.
        let engine = ready(15, Some(T0 + 4 * 3600));
        assert_eq!(engine.next, T0 + 4 * 3600);
        // Expires before the interval: the interval is the floor.
        let engine = ready(30, Some(T0));
        assert_eq!(engine.next, T0 + SETTLE + 30 * 60);
        // No Expires at all: the interval.
        let engine = ready(120, None);
        assert_eq!(engine.next, T0 + SETTLE + 120 * 60);
        assert!(!engine.due(engine.next - 1) && engine.due(engine.next));
    }

    #[test]
    fn the_next_request_asks_if_the_forecast_changed_and_a_304_keeps_it() {
        let mut engine = ready(30, None);
        assert_eq!(
            engine.request().unwrap().if_modified_since.as_deref(),
            Some("Thu, 29 Oct 2026 09:00:00 GMT")
        );
        let later = engine.next;
        let before = engine.forecast.clone();
        let mut not_modified = reply(304, "", Some(later + 7200));
        not_modified.last_modified = None;
        engine.finished(LYON, later, Ok(not_modified));
        assert_eq!(engine.forecast, before);
        assert_eq!(engine.checked, later);
        assert_eq!(engine.next, later + 7200);
        assert_eq!(engine.failures, 0);
        // The date to give back is the one the forecast came with.
        assert_eq!(
            engine.request().unwrap().if_modified_since.as_deref(),
            Some("Thu, 29 Oct 2026 09:00:00 GMT")
        );
        // The first request has nothing to be modified since.
        let mut fresh = Engine::default();
        fresh.follow(watch(Some(LYON), 30), T0);
        assert_eq!(fresh.request().unwrap().if_modified_since, None);
    }

    #[test]
    fn errors_back_off_from_five_minutes_to_an_hour_and_never_retry_tight() {
        assert_eq!(
            (1..=6).map(backoff).collect::<Vec<_>>(),
            [300, 600, 1200, 2400, 3600, 3600]
        );
        assert_eq!(backoff(500), 3600);
        let mut engine = Engine::default();
        engine.follow(watch(Some(LYON), 30), T0);
        let mut at = T0 + SETTLE;
        for expected in [300, 600, 1200] {
            engine.finished(LYON, at, Err("down".to_owned()));
            assert_eq!(engine.next, at + expected);
            assert!(!engine.due(at + expected - 1));
            at = engine.next;
        }
        // A service that answers 500 is the same; one that refuses us waits longer still.
        engine.finished(LYON, at, Ok(reply(500, "", None)));
        assert_eq!(engine.next, at + 2400);
        engine.finished(LYON, at, Ok(reply(429, "", None)));
        assert!(engine.next >= at + REFUSED_WAIT);
        let zone = Utc { imperial: false };
        assert_eq!(engine.status(at, &zone).state, State::Unavailable);
        // An answer that is not a forecast is an error too.
        engine.finished(LYON, at, Ok(reply(200, "{}", None)));
        assert!(engine.failures >= 5);
        // A good answer clears it.
        engine.finished(LYON, at, Ok(reply(200, &body(), None)));
        assert_eq!(engine.failures, 0);
        assert_eq!(engine.status(T0, &zone).state, State::Ready);
    }

    #[test]
    fn a_failure_keeps_the_last_forecast_and_an_answer_for_another_place_is_dropped() {
        let mut engine = ready(30, None);
        engine.finished(LYON, engine.next, Err("down".to_owned()));
        let zone = Utc { imperial: false };
        let status = engine.status(T0 + 10, &zone);
        assert_eq!(status.state, State::Ready);
        assert!(status.now.is_some());
        // The place changed while the request was on its way.
        engine.follow(watch(Some((60.0, 10.0)), 30), T0 + 5000);
        engine.finished(LYON, T0 + 5001, Ok(reply(200, &body(), None)));
        assert!(engine.forecast.is_none());
        assert_eq!(engine.status(T0 + 5001, &zone).state, State::Loading);
        assert_eq!(engine.status(T0 + 5001, &zone).latitude, Some(60.0));
    }

    #[test]
    fn offline_keeps_the_forecast_marked_and_looks_again_in_a_minute() {
        let mut engine = ready(30, None);
        let at = engine.next;
        engine.offline(at);
        assert_eq!(engine.next, at + OFFLINE_RETRY);
        let zone = Utc { imperial: false };
        let status = engine.status(at, &zone);
        assert!(status.offline);
        assert!(status.now.is_some());
        // Back online, the next success clears it.
        engine.finished(LYON, at + OFFLINE_RETRY, Ok(reply(200, &body(), None)));
        assert!(!engine.status(at + OFFLINE_RETRY, &zone).offline);
        // Offline with nothing to show is still no data.
        let mut empty = Engine::default();
        empty.follow(watch(Some(LYON), 30), T0);
        empty.offline(T0 + SETTLE);
        assert!(empty.status(T0, &zone).offline);
    }

    #[test]
    fn a_longer_interval_pushes_the_next_request_back_and_a_shorter_one_never_brings_it_forward() {
        let mut engine = ready(30, None);
        let next = engine.next;
        engine.follow(watch(Some(LYON), 120), engine.checked + 10);
        assert_eq!(engine.next, engine.checked + 120 * 60);
        assert!(engine.next > next);
        let next = engine.next;
        engine.follow(watch(Some(LYON), 15), engine.checked + 20);
        assert_eq!(engine.next, next);
    }

    #[test]
    fn the_watch_command_sets_the_place_and_refuses_what_is_not_one() {
        let hub = Hub::new();
        assert_eq!(hub.watch(), None);
        command_on(
            &hub,
            "watch",
            &json!({ "latitude": 45.76409, "longitude": 4.83579, "interval": 45 }),
        )
        .unwrap();
        assert_eq!(hub.watch(), watch(Some(LYON), 45));
        command_on(&hub, "watch", &json!({})).unwrap();
        assert_eq!(hub.watch(), watch(None, 30));
        for bad in [
            json!({ "latitude": 45.0 }),
            json!({ "latitude": 100, "longitude": 0 }),
        ] {
            let error = command_on(&hub, "watch", &bad).unwrap_err();
            assert!(error.contains("weather"), "{error}");
        }
        assert!(
            command_on(&hub, "forecast", &json!({}))
                .unwrap_err()
                .contains("forecast")
        );
        assert_eq!(detail().unwrap(), json!({}));
    }

    /// A service that answers what the test scripted, and counts the requests.
    struct Scripted {
        replies: Mutex<Vec<Answer>>,
        asked: AtomicU32,
        places: Mutex<Vec<(f64, f64)>>,
    }

    impl Fetcher for Scripted {
        fn get(&self, place: (f64, f64), _: Option<&str>) -> Answer {
            self.asked.fetch_add(1, Ordering::SeqCst);
            self.places.lock().unwrap().push(place);
            let mut replies = self.replies.lock().unwrap();
            if replies.is_empty() {
                Err("nothing scripted".to_owned())
            } else {
                replies.remove(0)
            }
        }
    }

    struct Connection(AtomicBool);

    impl Net for Connection {
        fn online(&self) -> bool {
            self.0.load(Ordering::SeqCst)
        }
    }

    /// The seconds the test's clock is ahead of its start.
    static ELAPSED: AtomicI64 = AtomicI64::new(0);

    fn test_clock() -> i64 {
        epoch_of(2026, 10, 29, 10, 20) + ELAPSED.load(Ordering::SeqCst)
    }

    /// The provider: no request without a subscriber or without a place, none while offline, one
    /// when a place is set, a Bar listens and the computer is online, the forecast published, and
    /// a stop that does not wait for anything. The clock is the test's, moved by hand.
    #[test]
    fn the_provider_asks_only_when_a_bar_listens_a_place_is_set_and_the_computer_is_online() {
        use crate::publisher::Outbox;

        let fetcher = Arc::new(Scripted {
            replies: Mutex::new(vec![Ok(reply(200, &body(), None))]),
            asked: AtomicU32::new(0),
            places: Mutex::new(Vec::new()),
        });
        let connection = Arc::new(Connection(AtomicBool::new(false)));
        let services = Services {
            fetcher: fetcher.clone(),
            net: connection.clone(),
            zone: Arc::new(Utc { imperial: false }),
            clock: test_clock,
        };
        let hub = Arc::new(Hub::new());
        let publisher = Arc::new(Publisher::new());
        let outbox = Arc::new(Outbox::new());
        publisher.add_connection(1, outbox.clone());
        let mut supervisor = ServiceSupervisor::new();
        let pace = Pace {
            idle: Duration::from_millis(20),
            watch: Duration::from_millis(100),
        };
        let (provider, shared, calls) = (publisher.clone(), hub.clone(), services.clone());
        supervisor.spawn("provider-weather-test", move |context| {
            run(context, &provider, pace, &shared, &calls)
        });
        // A place and no listener: nothing.
        hub.set(Watch {
            place: Some(LYON),
            interval: 30,
        });
        ELAPSED.store(100, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(fetcher.asked.load(Ordering::SeqCst), 0);
        assert!(
            outbox.try_take().is_none(),
            "published without a subscriber"
        );

        let next = |wanted: &dyn Fn(&WeatherStatus) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                if let Some(message) = outbox.try_take() {
                    let message: Value = serde_json::from_str(&message).unwrap();
                    assert_eq!(message["topic"], TOPIC);
                    let status = WeatherStatus::from_payload(&message["payload"]).unwrap();
                    if wanted(&status) {
                        return status;
                    }
                }
                assert!(Instant::now() < deadline, "no payload was published");
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        // A listener and a place, but no connection: the status says so and nothing is asked.
        publisher.subscribe(1, &[TOPIC.to_owned()]);
        // The settling time of a new place goes by.
        std::thread::sleep(Duration::from_millis(200));
        ELAPSED.store(110, Ordering::SeqCst);
        let offline = next(&|status| status.offline);
        assert_eq!(offline.state, State::Loading);
        assert_eq!(offline.latitude, Some(45.7640));
        assert_eq!(fetcher.asked.load(Ordering::SeqCst), 0);
        // The connection comes back and the minute of the offline look goes by: the one scripted
        // answer is fetched and published.
        connection.0.store(true, Ordering::SeqCst);
        ELAPSED.store(300, Ordering::SeqCst);
        let ready = next(&|status| status.state == State::Ready);
        assert!(!ready.offline);
        assert_eq!(ready.now.as_ref().unwrap().icon, "partly");
        assert_eq!(ready.days.len(), model::DAYS);
        assert_eq!(fetcher.asked.load(Ordering::SeqCst), 1);
        assert_eq!(fetcher.places.lock().unwrap()[0], LYON);
        // Nothing more is asked while the schedule says wait.
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(fetcher.asked.load(Ordering::SeqCst), 1);
        publisher.unsubscribe(1, &[TOPIC.to_owned()]);
        let started = Instant::now();
        supervisor.shutdown();
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "the service did not stop at once"
        );
    }
}
