//! The Privacy Bar Module: which apps use the microphone or the camera right now, from the
//! consent store Windows keeps for its own privacy indicators ([`store`]).
//!
//! - Topic `privacy` ([`loof_ipc::privacy::PrivacyState`]): event-driven. While a Bar subscribes,
//!   the provider sleeps on `RegNotifyChangeKeyValue` for the subtrees of the two devices in the
//!   store; an app starting or stopping writes there, and that is the only thing that wakes it.
//!   It wakes every [`TICK_MS`] only to look at [`Publisher::has_subscribers`] (the core has no
//!   notification of a subscription; two seconds is the cost the other providers pay too), and
//!   releases the registrations when nobody listens.
//! - A record that says "in use" is trusted only while the app runs (an app killed in the middle of
//!   a capture never writes its stop, and neither does a program that updated itself: on the
//!   machine of the spike, three of the four "in use" programs were such leftovers). Whether it runs
//!   is a process snapshot, taken when the store moves. A process that ends is not an event of the
//!   store, so while something is in use the snapshot is taken again every [`RECHECK`] (the only
//!   poll of the Module, in a state that lasts a call at most; at rest there is none).
//! - Detail ([`loof_ipc::privacy::PrivacyDetail`]): the same scan, read when the Flyout opens and
//!   whenever the topic's `rev` moves, with the time each app started. It is read from the registry
//!   in a few milliseconds: no thread of its own.
//! - Command `module.privacy.open { device }`: the privacy page of Windows Settings for that
//!   device. gloof never changes a consent.

use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use loof_ipc::privacy::{
    DEVICES, PrivacyApp, PrivacyDetail, PrivacyState, TOPIC, command as names,
};
use loof_ipc::windows_update::LocalTime;
use serde_json::{Value, json};
use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTimeAsFileTime};

use crate::publisher::Publisher;
use crate::service_supervisor::{ServiceContext, ServiceSupervisor};
use store::{Device, Record, Running, Watches, Woken};

mod store;

/// How long the provider sleeps between two looks at the subscribers, in milliseconds.
const TICK_MS: u32 = 2_000;
/// The same without a subscriber (the registrations are released).
const IDLE_TICK: Duration = Duration::from_secs(2);
/// How often what runs is looked at again while an app is in use.
const RECHECK: Duration = Duration::from_secs(15);

// ── Shared state ─────────────────────────────────────────────────────────────────────────────

#[derive(Default)]
struct Shared {
    state: PrivacyState,
    publisher: Option<Arc<Publisher>>,
}

static SHARED: LazyLock<Mutex<Shared>> = LazyLock::new(|| Mutex::new(Shared::default()));

fn shared() -> std::sync::MutexGuard<'static, Shared> {
    SHARED.lock().unwrap_or_else(|poison| poison.into_inner())
}

// ── Pure logic ───────────────────────────────────────────────────────────────────────────────

/// A name for a program or a package that a person knows.
const KNOWN: [(&str, &str); 14] = [
    ("msedge", "Microsoft Edge"),
    ("chrome", "Google Chrome"),
    ("firefox", "Firefox"),
    ("obs64", "OBS Studio"),
    ("obs32", "OBS Studio"),
    ("msteams", "Microsoft Teams"),
    ("ms-teams", "Microsoft Teams"),
    ("teams", "Microsoft Teams"),
    ("ciscocollabhost", "Webex"),
    ("windows.immersivecontrolpanel", "Settings"),
    ("microsoft.windowscamera", "Camera"),
    ("microsoft.windows.photos", "Photos"),
    ("microsoft.windowssoundrecorder", "Sound Recorder"),
    ("slackdesktop", "Slack"),
];

/// The words of a CamelCase name: `RecipeKeeper` is `Recipe Keeper`, `MSTeams` is `MS Teams`.
fn split_words(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let mut words = String::new();
    for (at, &c) in chars.iter().enumerate() {
        let previous = at.checked_sub(1).map(|before| chars[before]);
        let next = chars.get(at + 1).copied();
        let boundary = c.is_uppercase()
            && previous.is_some_and(|before| {
                before.is_lowercase()
                    || before.is_ascii_digit()
                    || (before.is_uppercase() && next.is_some_and(char::is_lowercase))
            });
        if boundary {
            words.push(' ');
        }
        words.push(c);
    }
    words
}

/// The name of the app of `record`: the table's, else the package's last word or the program's
/// file name without its extension, in words.
fn app_name(record: &Record) -> String {
    if record.packaged {
        let family = record.key.split('_').next().unwrap_or(&record.key);
        if let Some((_, name)) = KNOWN
            .iter()
            .find(|(key, _)| family.eq_ignore_ascii_case(key))
        {
            return (*name).to_owned();
        }
        let last = family.rsplit('.').next().unwrap_or(family);
        return split_words(last);
    }
    let path = store::path_of(&record.key);
    let file = path.rsplit('\\').next().unwrap_or(&path);
    let stem = file
        .strip_suffix(".exe")
        .or_else(|| file.strip_suffix(".EXE"))
        .unwrap_or(file);
    if let Some((_, name)) = KNOWN.iter().find(|(key, _)| stem.eq_ignore_ascii_case(key)) {
        return (*name).to_owned();
    }
    // A file name in lowercase (`zen`, `parla`) is capitalised; any other is left as written.
    if stem.chars().any(char::is_uppercase) {
        return stem.to_owned();
    }
    let mut letters = stem.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}

/// The apps using `device`, from the records that run: the first to start first, the same app
/// (two versions or two profiles of one program) once, at its earliest start.
fn apps_of(records: &[Record], device: Device, running: &Running) -> Vec<(PrivacyApp, u64)> {
    let mut apps: Vec<(PrivacyApp, u64)> = Vec::new();
    let mut live: Vec<&Record> = records
        .iter()
        .filter(|record| record.device == device && store::is_running(record, running))
        .collect();
    live.sort_by_key(|record| record.start);
    for record in live {
        let name = app_name(record);
        if apps.iter().all(|(app, _)| app.name != name) {
            apps.push((PrivacyApp { name, since: None }, record.start));
        }
    }
    apps
}

/// FILETIME ticks (100 ns) between 1601-01-01 and 1970-01-01, in seconds.
const EPOCH_GAP: i64 = 11_644_473_600;

/// A FILETIME as the wall-clock time of the zone `bias` minutes east of UTC.
fn local_since(filetime: u64, bias_minutes: i64) -> Option<LocalTime> {
    let unix = i64::try_from(filetime / 10_000_000)
        .ok()?
        .checked_sub(EPOCH_GAP)?;
    (unix > 0).then(|| LocalTime::from_local_seconds(unix + bias_minutes * 60))
}

/// Days since 1970-01-01 of a calendar date (proleptic Gregorian).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let shifted = (month + 9) % 12;
    let day_of_year = (153 * shifted + 2) / 5 + day - 1;
    era * 146_097 + year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year - 719_468
}

/// How far the user's clock is east of UTC, in minutes, rounded to a quarter of an hour: the
/// offset of now, which is also the one of a start that is hours old (a start across a change of
/// summer time is shown an hour off, which a capture that long is unlikely to be).
fn local_bias_minutes() -> i64 {
    // SAFETY: two documented reads into values of the stack.
    let (local, utc) = unsafe { (GetLocalTime(), GetSystemTimeAsFileTime()) };
    let local_seconds = days_from_civil(
        i64::from(local.wYear),
        i64::from(local.wMonth),
        i64::from(local.wDay),
    ) * 86_400
        + i64::from(local.wHour) * 3_600
        + i64::from(local.wMinute) * 60
        + i64::from(local.wSecond);
    let ticks = (u64::from(utc.dwHighDateTime) << 32) | u64::from(utc.dwLowDateTime);
    let utc_seconds = (ticks / 10_000_000) as i64 - EPOCH_GAP;
    let minutes = (local_seconds - utc_seconds) as f64 / 60.;
    ((minutes / 15.).round() as i64) * 15
}

/// What the store says now, once the records that do not run are set aside.
struct Scan {
    microphone: Vec<(PrivacyApp, u64)>,
    camera: Vec<(PrivacyApp, u64)>,
}

impl Scan {
    fn of(records: &[Record], running: &Running) -> Self {
        Self {
            microphone: apps_of(records, Device::Microphone, running),
            camera: apps_of(records, Device::Camera, running),
        }
    }

    fn read() -> Self {
        let records = store::records();
        // Nothing in use: no snapshot of the processes either.
        let running = if records.is_empty() {
            Running::default()
        } else {
            store::running()
        };
        Self::of(&records, &running)
    }

    /// The name of the app that started last, if any does.
    fn latest(apps: &[(PrivacyApp, u64)]) -> String {
        apps.iter()
            .max_by_key(|(_, start)| *start)
            .map(|(app, _)| app.name.clone())
            .unwrap_or_default()
    }

    fn state(&self, rev: u64) -> PrivacyState {
        PrivacyState {
            microphone: !self.microphone.is_empty(),
            camera: !self.camera.is_empty(),
            microphone_app: Self::latest(&self.microphone),
            camera_app: Self::latest(&self.camera),
            rev,
        }
    }

    fn in_use(&self) -> bool {
        !self.microphone.is_empty() || !self.camera.is_empty()
    }

    /// The apps with the time they started, in the zone `bias_minutes` east of UTC.
    fn apps(list: &[(PrivacyApp, u64)], bias_minutes: i64) -> Vec<PrivacyApp> {
        list.iter()
            .map(|(app, start)| PrivacyApp {
                since: local_since(*start, bias_minutes),
                ..app.clone()
            })
            .collect()
    }
}

/// Whether two states say the same, their `rev` aside.
fn same_but_rev(a: &PrivacyState, b: &PrivacyState) -> bool {
    PrivacyState {
        rev: b.rev,
        ..a.clone()
    } == *b
}

/// `device` of `open`: one of [`DEVICES`].
fn parse_device(params: &Value) -> Result<&'static str, String> {
    let device = params.get("device").and_then(Value::as_str);
    match device {
        Some("microphone") => Ok("privacy_microphone"),
        Some("camera") => Ok("privacy_webcam"),
        _ => Err(format!(
            "privacy open: device must be one of {}",
            DEVICES.join(", ")
        )),
    }
}

// ── Provider ─────────────────────────────────────────────────────────────────────────────────

/// Starts what publishes the `privacy` topic.
pub(super) fn register(supervisor: &mut ServiceSupervisor, publisher: &Arc<Publisher>) {
    shared().publisher = Some(publisher.clone());
    let publisher = publisher.clone();
    supervisor.spawn("provider-privacy", move |context| {
        run(context, publisher.clone())
    });
}

/// Publishes the scan if it differs from the last state (or `force`, for a Bar that has just
/// subscribed and may hold an older value), with the next `rev`.
fn commit(scan: &Scan, force: bool) {
    let mut shared = shared();
    let mut next = scan.state(shared.state.rev);
    let changed = !same_but_rev(&shared.state, &next);
    if changed {
        next.rev += 1;
        shared.state = next;
    }
    if (changed || force)
        && let Some(publisher) = &shared.publisher
    {
        publisher.publish(
            TOPIC,
            serde_json::to_value(&shared.state).unwrap_or_else(|_| json!({})),
        );
    }
}

fn run(context: ServiceContext, publisher: Arc<Publisher>) -> Result<(), String> {
    // The stop of the core ends the wait on the registry events at once.
    let stop = store::Event::new()?;
    {
        let stop = stop.clone();
        context.on_stop(move || stop.signal());
    }
    let mut live: Option<Watches> = None;
    let mut warned = false;
    // When what runs was last looked at, and whether something is in use.
    let mut scanned = Instant::now();
    let mut in_use = false;
    loop {
        context.heartbeat();
        if publisher.has_subscribers(TOPIC) {
            if live.is_none() {
                match Watches::start(stop.clone()) {
                    Ok(watches) => {
                        live = Some(watches);
                        warned = false;
                        let scan = Scan::read();
                        in_use = scan.in_use();
                        scanned = Instant::now();
                        commit(&scan, true);
                    }
                    Err(error) if !warned => {
                        warned = true;
                        eprintln!("[privacy] {error}");
                    }
                    Err(_) => {}
                }
            }
        } else {
            // Nobody listens: the registrations are released.
            live = None;
        }
        let woken = match &live {
            Some(watches) => watches.wait(TICK_MS),
            None => {
                if !context.wait(IDLE_TICK) {
                    return Ok(());
                }
                Woken::Timeout
            }
        };
        let due = in_use && scanned.elapsed() >= RECHECK;
        match woken {
            Woken::Stop => return Ok(()),
            Woken::Changed => {}
            Woken::Timeout if live.is_some() && due => {}
            Woken::Timeout => continue,
        }
        let scan = Scan::read();
        in_use = scan.in_use();
        scanned = Instant::now();
        commit(&scan, false);
    }
}

// ── Detail ───────────────────────────────────────────────────────────────────────────────────

/// What the Flyout reads (module doc), on the detail lane.
pub(super) fn detail() -> Result<Value, String> {
    let scan = Scan::read();
    let bias = local_bias_minutes();
    let state = scan.state(shared().state.rev);
    serde_json::to_value(PrivacyDetail {
        state,
        microphone: Scan::apps(&scan.microphone, bias),
        camera: Scan::apps(&scan.camera, bias),
    })
    .map_err(|error| format!("privacy detail unreadable: {error}"))
}

// ── Commands ─────────────────────────────────────────────────────────────────────────────────

/// The command `module.privacy.<name>`, on the detail lane of [`crate::system_worker`].
pub(super) fn command(name: &str, params: &Value) -> Result<Value, String> {
    match name {
        names::OPEN => loof_winsys::shell::open_settings_uri(parse_device(params)?),
        other => return Err(super::unknown_command(TOPIC, other)),
    }
    .map(|()| json!({}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(device: Device, key: &str, packaged: bool, start: u64) -> Record {
        Record {
            device,
            key: key.to_owned(),
            packaged,
            start,
        }
    }

    fn running(paths: &[&str], families: &[&str]) -> Running {
        Running {
            paths: paths.iter().map(|path| (*path).to_owned()).collect(),
            names: Default::default(),
            families: families.iter().map(|family| (*family).to_owned()).collect(),
        }
    }

    #[test]
    fn a_program_is_named_by_its_file_in_words() {
        let name = |key: &str| app_name(&record(Device::Microphone, key, false, 1));
        assert_eq!(name("C:#Program Files#Zen Browser#zen.exe"), "Zen");
        assert_eq!(name("C:#Users#me#AppData#Local#Parla#parla.exe"), "Parla");
        // Already written the way its maker writes it.
        assert_eq!(
            name("C:#Users#me#AppData#Local#Discord#app-1#Discord.exe"),
            "Discord"
        );
        assert_eq!(
            name("C:#Program Files#Tracktion#Waveform 13#Waveform 13.exe"),
            "Waveform 13"
        );
        // The table.
        assert_eq!(
            name("C:#Program Files (x86)#Microsoft#Edge#Application#msedge.exe"),
            "Microsoft Edge"
        );
        assert_eq!(
            name("C:#Program Files#obs-studio#bin#64bit#obs64.exe"),
            "OBS Studio"
        );
    }

    #[test]
    fn a_package_is_named_by_its_last_word_in_words() {
        let name = |key: &str| app_name(&record(Device::Camera, key, true, 1));
        assert_eq!(name("MSTeams_8wekyb3d8bbwe"), "Microsoft Teams");
        assert_eq!(name("Raycast.Raycast_qypenmj9wpt2a"), "Raycast");
        assert_eq!(
            name("TudorspanLimited.RecipeKeeperFree_mnckez06wj9wa"),
            "Recipe Keeper Free"
        );
        assert_eq!(
            name("windows.immersivecontrolpanel_cw5n1h2txyewy"),
            "Settings"
        );
        assert_eq!(name("Microsoft.WindowsCamera_8wekyb3d8bbwe"), "Camera");
        assert_eq!(name("Claude_pzs8sxrjxfjjc"), "Claude");
    }

    #[test]
    fn camel_case_becomes_words() {
        assert_eq!(split_words("RecipeKeeperFree"), "Recipe Keeper Free");
        assert_eq!(split_words("MSTeams"), "MS Teams");
        assert_eq!(split_words("Raycast"), "Raycast");
        assert_eq!(split_words("App2Go"), "App2 Go");
        assert_eq!(split_words(""), "");
    }

    #[test]
    fn only_the_apps_that_run_use_a_device_the_first_to_start_first() {
        let records = vec![
            record(Device::Microphone, "C:#a#Zen Browser#zen.exe", false, 30),
            record(Device::Microphone, "C:#a#Zen Twilight#zen.exe", false, 10),
            record(Device::Microphone, "C:#a#gone#old.exe", false, 5),
            record(Device::Microphone, "MSTeams_8wekyb3d8bbwe", true, 20),
            record(Device::Camera, "MSTeams_8wekyb3d8bbwe", true, 25),
        ];
        let running = running(
            &[r"c:\a\zen browser\zen.exe", r"c:\a\zen twilight\zen.exe"],
            &["msteams_8wekyb3d8bbwe"],
        );
        let microphone = apps_of(&records, Device::Microphone, &running);
        let names: Vec<(&str, u64)> = microphone
            .iter()
            .map(|(app, start)| (app.name.as_str(), *start))
            .collect();
        // The two profiles of one program are one app, at its earliest start.
        assert_eq!(names, [("Zen", 10), ("Microsoft Teams", 20)]);
        let camera = apps_of(&records, Device::Camera, &running);
        assert_eq!(camera.len(), 1);
        assert!(apps_of(&records, Device::Camera, &Running::default()).is_empty());
    }

    #[test]
    fn the_state_names_the_app_that_started_last_and_is_hidden_when_nothing_is_in_use() {
        let records = vec![
            record(Device::Microphone, "MSTeams_8wekyb3d8bbwe", true, 20),
            record(Device::Microphone, "C:#a#rec.exe", false, 40),
        ];
        let running = running(&[r"c:\a\rec.exe"], &["msteams_8wekyb3d8bbwe"]);
        let state = Scan::of(&records, &running).state(7);
        assert!(state.microphone && !state.camera);
        assert_eq!(state.microphone_app, "Rec");
        assert_eq!((state.camera_app.as_str(), state.rev), ("", 7));
        let quiet = Scan::of(&records, &Running::default());
        assert!(!quiet.in_use());
        assert_eq!(quiet.state(0), PrivacyState::default());
    }

    #[test]
    fn a_start_is_a_wall_clock_time_of_the_users_zone() {
        // 2026-10-29 12:05:00 UTC as a FILETIME, seen from Paris in summer (+2 h) and from India.
        let filetime = (1_793_275_500 + EPOCH_GAP as u64) * 10_000_000;
        let paris = local_since(filetime, 120).unwrap();
        assert_eq!((paris.day, paris.hour, paris.minute), (29, 14, 5));
        let india = local_since(filetime, 330).unwrap();
        assert_eq!((india.hour, india.minute), (17, 35));
        // Across midnight.
        assert_eq!(local_since(filetime, 12 * 60).unwrap().day, 30);
        // A start Windows did not say.
        assert_eq!(local_since(0, 120), None);
    }

    #[test]
    fn the_calendar_counts_days_from_the_epoch() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 2, 29), 11_016);
        assert_eq!(days_from_civil(2026, 10, 29), 20_755);
        assert_eq!(days_from_civil(1969, 12, 31), -1);
    }

    #[test]
    fn the_bias_of_this_machine_is_a_quarter_hour_multiple_within_a_day() {
        let bias = local_bias_minutes();
        assert_eq!(bias % 15, 0);
        assert!((-14 * 60..=14 * 60).contains(&bias), "{bias}");
    }

    #[test]
    fn a_state_is_published_only_when_it_changes() {
        let one = |microphone: bool| PrivacyState {
            microphone,
            ..PrivacyState::default()
        };
        assert!(same_but_rev(
            &one(true),
            &PrivacyState {
                rev: 9,
                ..one(true)
            }
        ));
        assert!(!same_but_rev(&one(true), &one(false)));
    }

    #[test]
    fn only_a_device_of_the_list_has_a_page() {
        assert_eq!(
            parse_device(&json!({ "device": "microphone" })),
            Ok("privacy_microphone")
        );
        assert_eq!(
            parse_device(&json!({ "device": "camera" })),
            Ok("privacy_webcam")
        );
        for refused in [
            json!({}),
            json!({ "device": "location" }),
            json!({ "device": 3 }),
        ] {
            assert!(parse_device(&refused).is_err(), "{refused}");
        }
        let error = command("nothing_yet", &json!({})).unwrap_err();
        assert!(error.contains("privacy"), "{error}");
        assert!(command(names::OPEN, &json!({ "device": "../x" })).is_err());
    }

    /// One reading of the real consent store: what this machine answers (run once, by hand). Read
    /// only: no consent is touched.
    #[test]
    #[ignore = "reads the real consent store and the running processes"]
    fn spike_real_consent_store() {
        let started = Instant::now();
        let records = store::records();
        println!("records in use per the store ({:?}):", started.elapsed());
        for record in &records {
            println!(
                "  {:?} packaged={} start={} {}",
                record.device, record.packaged, record.start, record.key
            );
        }
        let started = Instant::now();
        let running = store::running();
        println!(
            "running: {} paths, {} unreadable names, {} families ({:?})",
            running.paths.len(),
            running.names.len(),
            running.families.len(),
            started.elapsed()
        );
        for record in &records {
            println!(
                "  {} -> running={}",
                record.key,
                store::is_running(record, &running)
            );
        }
        let scan = Scan::of(&records, &running);
        println!("bias: {} min", local_bias_minutes());
        println!(
            "microphone: {:?}",
            Scan::apps(&scan.microphone, local_bias_minutes())
        );
        println!(
            "camera: {:?}",
            Scan::apps(&scan.camera, local_bias_minutes())
        );
        println!("state: {:?}", scan.state(0));
        println!("detail: {:?}", detail());
    }
}
