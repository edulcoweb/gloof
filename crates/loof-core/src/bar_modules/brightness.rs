//! The Brightness Bar Module: the brightness of the screens that can be dimmed from here,
//! and the shortcut to night light.
//!
//! - Sources ([`screens`], [`wmi`]): the panel of a laptop answers WMI (`root\wmi`,
//!   `WmiMonitorBrightness`; `WmiMonitorBrightnessEvent` says when it changed, by whatever means);
//!   an external screen answers DDC/CI over its cable (`dxva2`), slowly (50 to 100 ms a call) and
//!   without any event. A screen that does neither cannot be dimmed from here: it is listed as
//!   such and the chip of a Bar on it draws nothing.
//! - Topic `brightness`: [`loof_ipc::brightness::BrightnessStatus`], every screen with its level,
//!   published when it changes and only while a Bar declares the Module. The WMI event query and
//!   the table of the screens exist for the time of a subscription; the event is waited for in a
//!   thread of its own, which wakes at most every [`WATCH`] to see that anyone still cares.
//! - DDC/CI is never polled (a monitor's own buttons are not heard): the external screens are read
//!   when the first Bar subscribes, when the layout of the desktop changes, and by the detail the
//!   Flyout asks for when it opens ([`detail`]). The reads of the screens run side by side and
//!   are not waited for longer than [`READ_WITHIN`]; a screen that is late is asked at the next
//!   opening.
//! - Writes: the commands only record the level asked for, which the topic shows at once; the
//!   provider makes the write [`model::DEBOUNCE`] after the first value of a series, off every
//!   thread the user is waiting on, and writes the last value only. A write that fails is
//!   followed by a read, so that the chip says the truth.
//! - Commands: `module.brightness.set`, `module.brightness.step` (the wheel; relative to what the
//!   core holds, so quick notches add up) and `module.brightness.night_light` (the settings page:
//!   Windows has no public API for night light itself).
//!
//! The real calls are behind [`Backend`], so that everything above them is tested without a
//! screen.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use loof_ipc::brightness::{BrightnessStatus, TOPIC};
use serde_json::{Value, json};
use windows::Win32::System::Com::COINIT_MULTITHREADED;

use crate::publisher::Publisher;
use crate::service_supervisor::{ComApartment, ServiceContext, ServiceSupervisor};

mod model;
mod screens;
#[cfg(test)]
mod spike;
mod wmi;

use model::{Bounds, Pending, Screen, Table};

/// The rhythm of the provider.
#[derive(Clone, Copy)]
struct Pace {
    /// How often the provider looks for a subscriber when there is none. The publisher has no
    /// wake-up on a subscription (gpu and bluetooth do the same): a Module declared in Settings
    /// shows its first value within it.
    idle: Duration,
    /// How long it sleeps while it is subscribed when nothing comes, before looking whether
    /// anyone still listens and whether the layout of the screens changed (a cheap look at the
    /// monitor list, no DDC/CI). A command or an event wakes it at once.
    watch: Duration,
}

const PACE: Pace = Pace {
    idle: Duration::from_secs(5),
    watch: Duration::from_secs(10),
};

/// How long the thread that waits for the panel's event sleeps between two looks at whether it is
/// still wanted. Not a poll of the panel: an event wakes it at once.
const WATCH: Duration = Duration::from_secs(30);

/// How long the reads of the external screens are waited for, all of them side by side.
const READ_WITHIN: Duration = Duration::from_millis(2500);

/// The real calls the Module makes, which the tests replace.
trait Backend: Send + Sync {
    /// The devices and rectangles of the screens: cheap.
    fn layout(&self) -> Vec<(String, Bounds)>;
    /// The screens with their identities.
    fn screens(&self) -> Vec<Screen>;
    /// The panels of the computer with their level (`InstanceName`, percent). `Err`: no panel, or
    /// WMI does not answer.
    fn panels(&self) -> Result<Vec<(String, u8)>, String>;
    /// The level of an external screen over DDC/CI; `None`: it does not answer.
    fn read_external(&self, device: &str) -> Option<u8>;
    fn write(&self, route: Route<'_>, percent: u8) -> Result<(), String>;
}

/// Where a write goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route<'a> {
    /// The WMI instance of a panel.
    Panel(&'a str),
    /// The GDI device of an external screen.
    External(&'a str),
}

/// A write that is due.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Write {
    device: String,
    percent: u8,
    /// The WMI instance when the screen is a panel.
    instance: Option<String>,
}

#[derive(Default)]
struct State {
    /// A session is open: there is a table, and commands have something to act on.
    open: bool,
    table: Table,
    pending: Pending,
    /// Something changed that the topic has not said.
    changed: bool,
    /// WMI said a panel's level changed.
    panels: bool,
}

/// What the provider, the commands and the detail share.
struct Hub {
    state: Mutex<State>,
    wake: Condvar,
}

impl Hub {
    fn new() -> Self {
        Self {
            state: Mutex::new(State::default()),
            wake: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// Wakes the provider: it has something to publish or to do.
    fn kick(&self) {
        self.lock().changed = true;
        self.wake.notify_all();
    }

    fn open(&self, screens: Vec<Screen>, panels: &[(String, u8)]) {
        let mut state = self.lock();
        state.open = true;
        state.table.rebuild(screens, panels);
        state.changed = true;
    }

    /// The last Bar went: nothing is kept.
    fn close(&self) {
        *self.lock() = State::default();
    }

    fn status(&self) -> BrightnessStatus {
        self.lock().table.status()
    }

    fn panels_changed(&self) {
        let mut state = self.lock();
        state.panels = true;
        state.changed = true;
        drop(state);
        self.wake.notify_all();
    }

    /// Asks for `percent` on `device`: shown at once, written after the debounce.
    fn request(&self, device: &str, percent: u8) -> Result<(), String> {
        let mut state = self.lock();
        if !state.open {
            return Err("brightness: no Bar shows this Module".to_owned());
        }
        if !state.table.target(device, percent) {
            return Err(format!("brightness: {device} cannot be dimmed from here"));
        }
        let device = state
            .table
            .row(device)
            .map_or_else(|| device.to_owned(), |row| row.screen.device.clone());
        state.pending.request(&device, percent, Instant::now());
        state.changed = true;
        drop(state);
        self.wake.notify_all();
        Ok(())
    }

    /// Moves `device` by `delta` percent from the level it is at, or is about to be at.
    fn step(&self, device: &str, delta: i32) -> Result<(), String> {
        let current = {
            let state = self.lock();
            let known = state
                .table
                .row(device)
                .map_or(device, |row| row.screen.device.as_str());
            state
                .pending
                .value(known)
                .or_else(|| state.table.percent(known))
        };
        let current = current.ok_or_else(|| format!("brightness: {device} has no level yet"))?;
        self.request(device, loof_ipc::brightness::stepped(current, delta))
    }

    /// The answers of DDC/CI. A screen with a write waiting keeps the level asked for.
    fn apply_externals(&self, answers: &[(String, Option<u8>)]) {
        let mut state = self.lock();
        let mut changed = false;
        for (device, level) in answers {
            if state.pending.value(device).is_none() {
                changed |= state.table.set_external(device, *level);
            }
        }
        state.changed |= changed;
        drop(state);
        if changed {
            self.wake.notify_all();
        }
    }

    fn apply_panels(&self, panels: &[(String, u8)]) {
        let mut state = self.lock();
        let changed = state.table.set_panels(panels);
        state.changed |= changed;
    }

    /// The external screens a read is worth: those that have not refused.
    fn externals(&self) -> Vec<String> {
        let state = self.lock();
        if state.open {
            state.table.externals()
        } else {
            Vec::new()
        }
    }

    fn unread(&self) -> Vec<String> {
        self.lock().table.unread_externals()
    }

    /// Sleeps until something is to be done: a command, an event, a write that is due, or `watch`.
    fn wait(&self, watch: Duration, stopping: impl Fn() -> bool) {
        let state = self.lock();
        if !state.changed && !state.panels && !stopping() {
            let wait = state
                .pending
                .next_due(Instant::now())
                .map_or(watch, |due| due.min(watch));
            drop(
                self.wake
                    .wait_timeout(state, wait)
                    .unwrap_or_else(|poison| poison.into_inner()),
            );
        }
    }

    /// Whether WMI said a panel changed, and forgets it.
    fn take_panels(&self) -> bool {
        std::mem::take(&mut self.lock().panels)
    }

    /// The writes due at `now`, with the route of each.
    fn take_writes(&self, now: Instant) -> Vec<Write> {
        let mut state = self.lock();
        let due = state.pending.take_due(now);
        due.into_iter()
            .map(|(device, percent)| Write {
                instance: state
                    .table
                    .row(&device)
                    .and_then(|row| row.instance.clone()),
                device,
                percent,
            })
            .collect()
    }

    fn rebuild(&self, screens: Vec<Screen>, panels: &[(String, u8)]) {
        let mut state = self.lock();
        state.table.rebuild(screens, panels);
        state.changed = true;
    }

    /// Whether the layout of the desktop is not the one the table was made for.
    fn layout_changed(&self, layout: &[(String, Bounds)]) -> bool {
        self.lock().table.differs(layout)
    }

    /// Takes the "changed" mark.
    fn take_changed(&self) {
        self.lock().changed = false;
    }
}

static HUB: LazyLock<Arc<Hub>> = LazyLock::new(|| Arc::new(Hub::new()));
static SYSTEM: LazyLock<Arc<dyn Backend>> = LazyLock::new(|| Arc::new(screens::System));

/// Reads the level of each external screen in `devices`, side by side, waiting `within` at most.
/// A screen that is late is not in the answer.
fn read_externals(
    backend: &Arc<dyn Backend>,
    devices: Vec<String>,
    within: Duration,
) -> Vec<(String, Option<u8>)> {
    let count = devices.len();
    let (send, receive) = mpsc::channel();
    for device in devices {
        let (backend, send) = (backend.clone(), send.clone());
        let _ = thread::Builder::new()
            .name("loof-brightness-ddc".into())
            .spawn(move || {
                let level = backend.read_external(&device);
                let _ = send.send((device, level));
            });
    }
    drop(send);
    let deadline = Instant::now() + within;
    let mut answers = Vec::new();
    while answers.len() < count {
        match receive.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(answer) => answers.push(answer),
            Err(_) => break,
        }
    }
    answers
}

/// The thread that waits for the panel's event. It is not a service: a wait cannot be interrupted
/// and is bounded by [`WATCH`] instead.
struct Watcher {
    stop: Arc<AtomicBool>,
    /// The event query could not be kept: the provider then reads the panel when it wakes.
    broken: Arc<AtomicBool>,
}

impl Watcher {
    fn start(hub: &Arc<Hub>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let broken = Arc::new(AtomicBool::new(false));
        let (hub, flag, dead) = (hub.clone(), stop.clone(), broken.clone());
        let started = thread::Builder::new()
            .name("loof-brightness-wmi".into())
            .spawn(move || {
                let _apartment = ComApartment::initialize(COINIT_MULTITHREADED);
                match wmi::Events::open() {
                    Ok(events) => {
                        while !flag.load(Ordering::Acquire) {
                            match events.wait(WATCH.as_millis() as i32) {
                                wmi::Wait::Changed => hub.panels_changed(),
                                wmi::Wait::Timeout => {}
                                wmi::Wait::Failed(error) => {
                                    eprintln!("[loof-core] {error}");
                                    break;
                                }
                            }
                        }
                    }
                    Err(error) => eprintln!("[loof-core] {error}"),
                }
                if !flag.load(Ordering::Acquire) {
                    dead.store(true, Ordering::Release);
                }
            });
        if started.is_err() {
            broken.store(true, Ordering::Release);
        }
        Self { stop, broken }
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

/// What exists while a Bar declares the Module.
struct Session {
    hub: Arc<Hub>,
    backend: Arc<dyn Backend>,
    /// `None` on a computer without a panel (or when the event is not wanted).
    watcher: Option<Watcher>,
    layout_looked: Instant,
}

impl Session {
    fn open(hub: &Arc<Hub>, backend: &Arc<dyn Backend>, watch: bool) -> Self {
        let panels = backend.panels().unwrap_or_default();
        hub.open(backend.screens(), &panels);
        let session = Self {
            hub: hub.clone(),
            backend: backend.clone(),
            watcher: (watch && !panels.is_empty()).then(|| Watcher::start(hub)),
            layout_looked: Instant::now(),
        };
        session.read_unread();
        session
    }

    fn read_unread(&self) {
        let answers = read_externals(&self.backend, self.hub.unread(), READ_WITHIN);
        self.hub.apply_externals(&answers);
    }

    /// What the provider does each time it wakes: what the event and the failures asked for, the
    /// writes that are due, and a look at the layout every `watch`.
    fn work(&mut self, now: Instant, watch: Duration) {
        let blind = self
            .watcher
            .as_ref()
            .is_some_and(|watcher| watcher.broken.load(Ordering::Acquire));
        // Without the event, the panel is read each time the provider wakes.
        let mut panels = self.hub.take_panels() || blind;
        let mut reread = Vec::new();
        for write in self.hub.take_writes(now) {
            let route = match &write.instance {
                Some(instance) => Route::Panel(instance),
                None => Route::External(&write.device),
            };
            if let Err(error) = self.backend.write(route, write.percent) {
                eprintln!("[loof-core] {error}");
                // The chip showed the level that was asked for: it must hear the truth.
                if write.instance.is_some() {
                    panels = true;
                } else {
                    reread.push(write.device);
                }
            }
        }
        if panels && let Ok(levels) = self.backend.panels() {
            self.hub.apply_panels(&levels);
        }
        if !reread.is_empty() {
            let answers = read_externals(&self.backend, reread, READ_WITHIN);
            // The failed write is over: what the monitor says is the truth.
            self.hub.apply_externals(&answers);
        }
        if now.saturating_duration_since(self.layout_looked) >= watch {
            self.layout_looked = now;
            if self.hub.layout_changed(&self.backend.layout()) {
                let levels = self.backend.panels().unwrap_or_default();
                self.hub.rebuild(self.backend.screens(), &levels);
                self.read_unread();
            }
        }
    }
}

/// Starts what publishes the `brightness` topic.
pub(super) fn register(supervisor: &mut ServiceSupervisor, publisher: &Arc<Publisher>) {
    let publisher = publisher.clone();
    supervisor.spawn("provider-brightness", move |context| {
        run(context, &publisher, PACE, &HUB, &SYSTEM, true)
    });
}

fn run(
    context: ServiceContext,
    publisher: &Publisher,
    pace: Pace,
    hub: &Arc<Hub>,
    backend: &Arc<dyn Backend>,
    watch: bool,
) -> Result<(), String> {
    // The calls of WMI need an apartment on this thread.
    let _apartment = ComApartment::initialize(COINIT_MULTITHREADED)?;
    let waker = hub.clone();
    context.on_stop(move || waker.kick());
    let mut session: Option<Session> = None;
    let mut published: Option<BrightnessStatus> = None;
    while !context.is_stopping() {
        context.heartbeat();
        if !publisher.has_subscribers(TOPIC) {
            // Nobody listens: the event query stops and the table is forgotten.
            if session.take().is_some() {
                hub.close();
            }
            published = None;
            if !context.wait(pace.idle) {
                break;
            }
            continue;
        }
        let session = session.get_or_insert_with(|| Session::open(hub, backend, watch));
        hub.wait(pace.watch, || context.is_stopping());
        // A wait that ends the service is not worth a publication.
        if context.is_stopping() {
            break;
        }
        context.heartbeat();
        hub.take_changed();
        session.work(Instant::now(), pace.watch);
        let status = hub.status();
        if published.as_ref() != Some(&status) {
            if let Ok(payload) = serde_json::to_value(&status) {
                publisher.publish(TOPIC, payload);
            }
            published = Some(status);
        }
    }
    hub.close();
    Ok(())
}

/// What the Flyout reads on demand (`system.module_detail` with `{ "module": "brightness" }`), on
/// the detail lane of [`crate::system_worker`]: the external screens are asked their level again
/// (DDC/CI has no event), then the state of every screen is given. The topic hears of the new
/// levels at once.
pub(super) fn detail() -> Result<Value, String> {
    detail_of(&HUB, &SYSTEM)
}

fn detail_of(hub: &Arc<Hub>, backend: &Arc<dyn Backend>) -> Result<Value, String> {
    let answers = read_externals(backend, hub.externals(), READ_WITHIN);
    hub.apply_externals(&answers);
    serde_json::to_value(hub.status()).map_err(|error| error.to_string())
}

/// The command `module.brightness.<name>`, on the detail lane of [`crate::system_worker`].
pub(super) fn command(name: &str, params: &Value) -> Result<Value, String> {
    command_on(&HUB, name, params)
}

fn command_on(hub: &Hub, name: &str, params: &Value) -> Result<Value, String> {
    match name {
        "set" => {
            let (device, percent) = loof_ipc::brightness::set_params(params)
                .ok_or("brightness: set takes { \"device\": text, \"pct\": 0 to 100 }")?;
            hub.request(&device, percent)?;
            Ok(json!({}))
        }
        "step" => {
            let (device, delta) = loof_ipc::brightness::step_params(params)
                .ok_or("brightness: step takes { \"device\": text, \"delta\": -100 to 100 }")?;
            hub.step(&device, delta)?;
            Ok(json!({}))
        }
        "night_light" => {
            loof_winsys::shell::open_settings_uri("night_light")?;
            Ok(json!({}))
        }
        _ => Err(super::unknown_command("brightness", name)),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    const PANEL: &str = r"DISPLAY\BOE0A3F\4&2a5&0&UID265988_0";
    const LAPTOP: &str = r"\\.\DISPLAY1";
    const MONITOR: &str = r"\\.\DISPLAY2";
    const OLD_TV: &str = r"\\.\DISPLAY3";

    fn screen(device: &str, key: &str, primary: bool, x: i32) -> Screen {
        Screen {
            device: device.into(),
            key: key.into(),
            primary,
            bounds: (x, 0, 1920, 1080),
            ..Screen::default()
        }
    }

    /// A computer whose screens, panel and monitors are said by the test.
    #[derive(Default)]
    struct Fake {
        screens: Mutex<Vec<Screen>>,
        panels: Mutex<Vec<(String, u8)>>,
        /// `None`: the monitor does not answer DDC/CI.
        externals: Mutex<HashMap<String, Option<u8>>>,
        slow: Mutex<HashMap<String, Duration>>,
        written: Mutex<Vec<(String, u8)>>,
        fail_writes: AtomicBool,
    }

    impl Fake {
        fn laptop_with_a_monitor() -> Arc<Self> {
            let fake = Fake::default();
            *fake.screens.lock().unwrap() = vec![
                screen(LAPTOP, r"DISPLAY\BOE0A3F\4&2A5&0&UID265988", true, 0),
                screen(MONITOR, r"DISPLAY\DEL4056\5&1&0&UID4353", false, 1920),
            ];
            *fake.panels.lock().unwrap() = vec![(PANEL.to_owned(), 70)];
            fake.externals
                .lock()
                .unwrap()
                .insert(MONITOR.to_owned(), Some(45));
            Arc::new(fake)
        }

        /// This machine: three screens, no panel, and not all of them answer.
        fn desktop() -> Arc<Self> {
            let fake = Fake::default();
            *fake.screens.lock().unwrap() = vec![
                screen(LAPTOP, "A", true, 0),
                screen(MONITOR, "B", false, 1920),
                screen(OLD_TV, "C", false, 3840),
            ];
            let mut externals = fake.externals.lock().unwrap();
            externals.insert(LAPTOP.to_owned(), Some(30));
            externals.insert(MONITOR.to_owned(), None);
            externals.insert(OLD_TV.to_owned(), None);
            drop(externals);
            Arc::new(fake)
        }

        fn writes(&self) -> Vec<(String, u8)> {
            self.written.lock().unwrap().clone()
        }
    }

    impl Backend for Fake {
        fn layout(&self) -> Vec<(String, Bounds)> {
            self.screens
                .lock()
                .unwrap()
                .iter()
                .map(|screen| (screen.device.clone(), screen.bounds))
                .collect()
        }

        fn screens(&self) -> Vec<Screen> {
            self.screens.lock().unwrap().clone()
        }

        fn panels(&self) -> Result<Vec<(String, u8)>, String> {
            let panels = self.panels.lock().unwrap().clone();
            if panels.is_empty() {
                Err("no WmiMonitorBrightness".to_owned())
            } else {
                Ok(panels)
            }
        }

        fn read_external(&self, device: &str) -> Option<u8> {
            let wait = self.slow.lock().unwrap().get(device).copied();
            if let Some(wait) = wait {
                thread::sleep(wait);
            }
            self.externals
                .lock()
                .unwrap()
                .get(device)
                .copied()
                .flatten()
        }

        fn write(&self, route: Route<'_>, percent: u8) -> Result<(), String> {
            if self.fail_writes.load(Ordering::Relaxed) {
                return Err("refused".to_owned());
            }
            let name = match route {
                Route::Panel(instance) => format!("panel {instance}"),
                Route::External(device) => device.to_owned(),
            };
            self.written.lock().unwrap().push((name, percent));
            Ok(())
        }
    }

    fn open(fake: &Arc<Fake>) -> (Arc<Hub>, Session) {
        let hub = Arc::new(Hub::new());
        let backend: Arc<dyn Backend> = fake.clone();
        let session = Session::open(&hub, &backend, false);
        (hub, session)
    }

    fn percent(hub: &Hub, device: &str) -> Option<u8> {
        hub.status()
            .find(device)
            .and_then(|display| display.percent)
    }

    #[test]
    fn a_laptop_reads_its_panel_and_asks_its_monitor() {
        let (hub, _session) = open(&Fake::laptop_with_a_monitor());
        let status = hub.status();
        assert!(status.displays[0].internal);
        assert_eq!(status.displays[0].percent, Some(70));
        assert!(!status.displays[1].internal);
        assert_eq!(status.displays[1].percent, Some(45));
        assert_eq!(status.unadjustable(), 0);
    }

    #[test]
    fn this_desktop_has_no_panel_and_the_screens_that_do_not_answer_are_counted() {
        let (hub, session) = open(&Fake::desktop());
        assert!(session.watcher.is_none());
        let status = hub.status();
        assert!(status.displays.iter().all(|display| !display.internal));
        assert_eq!(status.adjustable().count(), 1);
        assert_eq!(status.unadjustable(), 2);
        assert_eq!(percent(&hub, LAPTOP), Some(30));
    }

    #[test]
    fn a_level_asked_for_is_shown_at_once_and_written_once_after_the_wait() {
        let fake = Fake::laptop_with_a_monitor();
        let (hub, mut session) = open(&fake);
        for level in [50, 55, 60, 65] {
            command_on(&hub, "set", &json!({ "device": MONITOR, "pct": level })).unwrap();
        }
        // The wait runs from the last level asked for: the clock of the test starts after it, so
        // that a slow machine does not move the deadline past the instants the test works at.
        let start = Instant::now();
        assert_eq!(percent(&hub, MONITOR), Some(65));
        // Nothing is written before the wait of the series is over...
        session.work(start, Duration::from_secs(10));
        assert!(fake.writes().is_empty());
        // ...and then the last value only is.
        session.work(
            start + model::DEBOUNCE + Duration::from_millis(10),
            Duration::from_secs(10),
        );
        assert_eq!(fake.writes(), [(MONITOR.to_owned(), 65)]);
        session.work(start + Duration::from_secs(1), Duration::from_secs(10));
        assert_eq!(fake.writes().len(), 1);
    }

    #[test]
    fn the_panel_is_written_through_wmi() {
        let fake = Fake::laptop_with_a_monitor();
        let (hub, mut session) = open(&fake);
        command_on(&hub, "set", &json!({ "device": LAPTOP, "pct": 20 })).unwrap();
        session.work(
            Instant::now() + model::DEBOUNCE + Duration::from_millis(10),
            Duration::from_secs(10),
        );
        assert_eq!(fake.writes(), [(format!("panel {PANEL}"), 20)]);
    }

    #[test]
    fn quick_steps_add_up_from_the_level_about_to_be_written() {
        let (hub, _session) = open(&Fake::laptop_with_a_monitor());
        for _ in 0..3 {
            command_on(&hub, "step", &json!({ "device": LAPTOP, "delta": -5 })).unwrap();
        }
        assert_eq!(percent(&hub, LAPTOP), Some(55));
        command_on(&hub, "step", &json!({ "device": LAPTOP, "delta": 100 })).unwrap();
        assert_eq!(percent(&hub, LAPTOP), Some(100));
        // The screen's name is matched without regard to case.
        command_on(
            &hub,
            "step",
            &json!({ "device": LAPTOP.to_lowercase(), "delta": -10 }),
        )
        .unwrap();
        assert_eq!(percent(&hub, LAPTOP), Some(90));
    }

    #[test]
    fn a_command_is_refused_for_what_cannot_be_dimmed_or_is_malformed() {
        let (hub, _session) = open(&Fake::desktop());
        let refused = |name: &str, params: Value| command_on(&hub, name, &params).unwrap_err();
        assert!(
            refused("set", json!({ "device": MONITOR, "pct": 10 })).contains("cannot be dimmed")
        );
        assert!(
            refused("set", json!({ "device": r"\\.\DISPLAY9", "pct": 10 })).contains("DISPLAY9")
        );
        assert!(refused("set", json!({ "device": MONITOR })).contains("set takes"));
        assert!(refused("set", json!({ "device": LAPTOP, "pct": 101 })).contains("set takes"));
        assert!(refused("step", json!({ "device": LAPTOP, "delta": "up" })).contains("step takes"));
        assert!(refused("step", json!({ "device": MONITOR, "delta": 5 })).contains("no level"));
        assert!(refused("dim", json!({})).contains("unknown command dim"));
        // With no Bar showing the Module there is nothing to act on.
        let closed = Hub::new();
        assert!(
            command_on(&closed, "set", &json!({ "device": LAPTOP, "pct": 10 }))
                .unwrap_err()
                .contains("no Bar")
        );
    }

    #[test]
    fn a_panel_that_refuses_the_write_is_read_again_so_that_the_chip_tells_the_truth() {
        let fake = Fake::laptop_with_a_monitor();
        let (hub, mut session) = open(&fake);
        fake.fail_writes.store(true, Ordering::Relaxed);
        command_on(&hub, "set", &json!({ "device": LAPTOP, "pct": 10 })).unwrap();
        assert_eq!(percent(&hub, LAPTOP), Some(10));
        session.work(
            Instant::now() + model::DEBOUNCE + Duration::from_millis(10),
            Duration::from_secs(10),
        );
        assert_eq!(percent(&hub, LAPTOP), Some(70));
    }

    #[test]
    fn a_monitor_that_refuses_the_write_is_read_again() {
        let fake = Fake::laptop_with_a_monitor();
        let (hub, mut session) = open(&fake);
        fake.fail_writes.store(true, Ordering::Relaxed);
        command_on(&hub, "set", &json!({ "device": MONITOR, "pct": 5 })).unwrap();
        session.work(
            Instant::now() + model::DEBOUNCE + Duration::from_millis(10),
            Duration::from_secs(10),
        );
        assert_eq!(percent(&hub, MONITOR), Some(45));
    }

    #[test]
    fn the_event_of_wmi_moves_the_panel_and_nothing_else() {
        let fake = Fake::laptop_with_a_monitor();
        let (hub, mut session) = open(&fake);
        *fake.panels.lock().unwrap() = vec![(PANEL.to_owned(), 33)];
        // Nothing changes before the event is heard of.
        session.work(Instant::now(), Duration::from_secs(10));
        assert_eq!(percent(&hub, LAPTOP), Some(70));
        hub.panels_changed();
        session.work(Instant::now(), Duration::from_secs(10));
        assert_eq!(percent(&hub, LAPTOP), Some(33));
        assert_eq!(percent(&hub, MONITOR), Some(45));
    }

    #[test]
    fn a_new_layout_is_noticed_and_its_new_screen_is_read() {
        let fake = Fake::desktop();
        let (hub, mut session) = open(&fake);
        let mut screens = fake.screens.lock().unwrap();
        screens.push(screen(r"\\.\DISPLAY4", "D", false, 5760));
        drop(screens);
        fake.externals
            .lock()
            .unwrap()
            .insert(r"\\.\DISPLAY4".to_owned(), Some(80));
        // Not before the look is due.
        session.work(
            session.layout_looked + Duration::from_secs(1),
            Duration::from_secs(10),
        );
        assert_eq!(hub.status().displays.len(), 3);
        session.work(
            session.layout_looked + Duration::from_secs(10),
            Duration::from_secs(10),
        );
        assert_eq!(hub.status().displays.len(), 4);
        assert_eq!(percent(&hub, r"\\.\DISPLAY4"), Some(80));
        // The screens that stay keep what was read of them.
        assert_eq!(percent(&hub, LAPTOP), Some(30));
    }

    #[test]
    fn a_monitor_that_is_late_is_left_for_the_next_opening() {
        // Wide margins: the test must hold on a machine saturated by a build, where a thread
        // can start hundreds of milliseconds late. The product's own deadline is not the one tested.
        let fake = Fake::desktop();
        fake.slow
            .lock()
            .unwrap()
            .insert(LAPTOP.to_owned(), Duration::from_secs(60));
        let backend: Arc<dyn Backend> = fake.clone();
        let started = Instant::now();
        let answers = read_externals(
            &backend,
            vec![LAPTOP.to_owned(), MONITOR.to_owned()],
            Duration::from_secs(2),
        );
        assert!(started.elapsed() < Duration::from_secs(10));
        assert_eq!(answers, [(MONITOR.to_owned(), None)]);
        // Side by side: two slow monitors cost the time of one, not of both.
        fake.slow
            .lock()
            .unwrap()
            .insert(MONITOR.to_owned(), Duration::from_secs(1));
        fake.slow
            .lock()
            .unwrap()
            .insert(LAPTOP.to_owned(), Duration::from_secs(1));
        let started = Instant::now();
        let answers = read_externals(
            &backend,
            vec![LAPTOP.to_owned(), MONITOR.to_owned()],
            Duration::from_secs(30),
        );
        assert_eq!(answers.len(), 2);
        assert!(started.elapsed() < Duration::from_millis(1900));
    }

    #[test]
    fn the_detail_asks_the_monitors_again_and_says_the_state_of_every_screen() {
        let fake = Fake::laptop_with_a_monitor();
        let (hub, _session) = open(&fake);
        fake.externals
            .lock()
            .unwrap()
            .insert(MONITOR.to_owned(), Some(10));
        let backend: Arc<dyn Backend> = fake.clone();
        let detail = detail_of(&hub, &backend).unwrap();
        let status = BrightnessStatus::from_payload(&detail).unwrap();
        assert_eq!(status.displays.len(), 2);
        assert_eq!(status.find(MONITOR).and_then(|d| d.percent), Some(10));
        // A monitor that was silent once is no longer asked: it does not talk DDC/CI.
        let fake = Fake::desktop();
        let (hub, _session) = open(&fake);
        assert_eq!(hub.externals(), [LAPTOP.to_owned()]);
        // Without a session there is nothing to read.
        assert!(Hub::new().externals().is_empty());
    }

    #[test]
    fn a_level_asked_for_is_not_overwritten_by_a_read_that_started_before() {
        let (hub, _session) = open(&Fake::laptop_with_a_monitor());
        command_on(&hub, "set", &json!({ "device": MONITOR, "pct": 90 })).unwrap();
        hub.apply_externals(&[(MONITOR.to_owned(), Some(45))]);
        assert_eq!(percent(&hub, MONITOR), Some(90));
    }

    #[test]
    fn night_light_and_the_other_names_are_the_only_other_commands() {
        let error = command("brighten", &json!({})).unwrap_err();
        assert!(error.contains("brightness") && error.contains("brighten"));
        // The commands act on the hub of the provider, which has no session here.
        let error = command("set", &json!({ "device": LAPTOP, "pct": 10 })).unwrap_err();
        assert!(error.contains("no Bar"), "{error}");
        assert_eq!(detail().unwrap()["displays"], json!([]));
    }

    /// The provider on a machine of any kind: nothing is read or published without a subscriber,
    /// a subscription brings the screens, a command is published at once and written once, and an
    /// unsubscription lets everything go.
    #[test]
    fn the_provider_works_only_while_the_topic_has_a_subscriber() {
        use crate::publisher::Outbox;

        let fake = Fake::laptop_with_a_monitor();
        let backend: Arc<dyn Backend> = fake.clone();
        let hub = Arc::new(Hub::new());
        let publisher = Arc::new(Publisher::new());
        let outbox = Arc::new(Outbox::new());
        publisher.add_connection(1, outbox.clone());
        let mut supervisor = ServiceSupervisor::new();
        let pace = Pace {
            idle: Duration::from_millis(20),
            watch: Duration::from_millis(100),
        };
        let (provider, shared) = (publisher.clone(), hub.clone());
        supervisor.spawn("provider-brightness-test", move |context| {
            run(context, &provider, pace, &shared, &backend, false)
        });
        thread::sleep(Duration::from_millis(300));
        assert!(
            outbox.try_take().is_none(),
            "published without a subscriber"
        );
        assert!(!hub.lock().open, "a session without a subscriber");

        let next = |wanted: &dyn Fn(&BrightnessStatus) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                if let Some(message) = outbox.try_take() {
                    let message: Value = serde_json::from_str(&message).unwrap();
                    assert_eq!(message["topic"], TOPIC);
                    let status = BrightnessStatus::from_payload(&message["payload"]).unwrap();
                    if wanted(&status) {
                        return status;
                    }
                }
                assert!(Instant::now() < deadline, "no payload was published");
                thread::sleep(Duration::from_millis(10));
            }
        };
        publisher.subscribe(1, &[TOPIC.to_owned()]);
        let first = next(&|_| true);
        assert_eq!(first.displays.len(), 2);
        assert_eq!(first.displays[0].percent, Some(70));

        command_on(&hub, "set", &json!({ "device": LAPTOP, "pct": 10 })).unwrap();
        let moved = next(&|status| status.displays[0].percent == Some(10));
        assert!(moved.displays[0].internal);
        let deadline = Instant::now() + Duration::from_secs(5);
        while fake.writes().is_empty() {
            assert!(Instant::now() < deadline, "the write never came");
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(fake.writes(), [(format!("panel {PANEL}"), 10)]);

        publisher.unsubscribe(1, &[TOPIC.to_owned()]);
        let deadline = Instant::now() + Duration::from_secs(5);
        while hub.lock().open {
            assert!(Instant::now() < deadline, "the session did not end");
            thread::sleep(Duration::from_millis(10));
        }
        assert!(hub.status().displays.is_empty());
        let started = Instant::now();
        supervisor.shutdown();
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "the service did not stop at once"
        );
    }
}
