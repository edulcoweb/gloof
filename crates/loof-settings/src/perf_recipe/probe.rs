//! The pure decisions of the performance recipe engine: which processes are ours, which
//! window is the Dock to aim at, how the restart's "ready" time is read from the incident journal,
//! when a user input disturbed a phase, what the journal's context says and where the journals
//! live. No Win32 and no clock here (`native` and `runner` own those), so each rule is tested with
//! plain values.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use loof_settings_model::perf_recipe::{
    ContextInfo, GloofyPace, Journal, SurfaceInfo, file_stem, latest_journal_name,
    previous_journal_name, summary_text,
};
use serde_json::Value;

/// The folder of the journals inside the profile's log folder.
pub const PERF_FOLDER: &str = "perf";

/// The incident journal the core and the host write the `startup_phase` records to.
pub const INCIDENT_LOG: &str = "shell-incidents.jsonl";

// ---------------------------------------------------------------------------------------------
// Geometry and windows
// ---------------------------------------------------------------------------------------------

/// A rectangle in physical pixels of the virtual desktop (`RECT`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn width(&self) -> i32 {
        self.right - self.left
    }

    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }

    /// Nothing to point at: no area.
    pub fn is_empty(&self) -> bool {
        self.width() <= 0 || self.height() <= 0
    }

    /// The point in the middle, where the pointer is parked.
    pub fn centre(&self) -> (i32, i32) {
        (self.left + self.width() / 2, self.top + self.height() / 2)
    }
}

/// A top-level window as `EnumWindows` reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowInfo {
    /// The process that owns it.
    pub pid: u32,
    pub title: String,
    /// Its visible frame.
    pub rect: Rect,
    pub visible: bool,
}

/// The title the host gives the window of the surface `name` (`surface.rs`, `set_window_title`).
pub fn surface_window_title(name: &str) -> String {
    format!("gloof {name}")
}

/// The window of the first Dock of the configuration that the host shows: a visible window of a
/// host process, titled after the Dock, with an area. `docks` is in configuration order.
pub fn pick_dock_window<'a>(
    windows: &'a [WindowInfo],
    host_pids: &[u32],
    docks: &[String],
) -> Option<&'a WindowInfo> {
    docks.iter().find_map(|dock| {
        let title = surface_window_title(dock);
        windows.iter().find(|window| {
            window.visible
                && !window.rect.is_empty()
                && host_pids.contains(&window.pid)
                && window.title == title
        })
    })
}

// ---------------------------------------------------------------------------------------------
// Processes
// ---------------------------------------------------------------------------------------------

/// A process of the right image name and the place its image was loaded from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub pid: u32,
    /// `None` when the system refuses to tell (another session, a protected process).
    pub image: Option<PathBuf>,
}

/// The candidates whose image sits in `directory`: a development build measures the siblings of
/// its own `target\debug`, an installed one the processes of its own install, and a second
/// gloof running elsewhere (the daily install next to a dev build) is left alone.
pub fn pids_beside(candidates: &[Candidate], directory: &Path) -> Vec<u32> {
    candidates
        .iter()
        .filter(|candidate| {
            candidate
                .image
                .as_deref()
                .and_then(Path::parent)
                .is_some_and(|folder| loof_profile::install::same_path(folder, directory))
        })
        .map(|candidate| candidate.pid)
        .collect()
}

// ---------------------------------------------------------------------------------------------
// The restart's ready time
// ---------------------------------------------------------------------------------------------

/// The time the restart took to get every surface ready, in milliseconds from the new core's
/// launch: the `since_launch_ms` of the last `surfaces_ready` `startup_phase` record written at or
/// after `since_unix_ms` by a core other than `old_core_pid`. The time to
/// every surface ready. `None` when there is no
/// such record (yet).
pub fn ready_ms_from_incidents(text: &str, since_unix_ms: u64, old_core_pid: u32) -> Option<u64> {
    text.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .rfind(|record| {
            record["event"] == "startup_phase"
                && record["details"]["phase"] == "surfaces_ready"
                && record["timestamp_unix_ms"]
                    .as_u64()
                    .is_some_and(|at| at >= since_unix_ms)
                && record["core_pid"].as_u64() != Some(u64::from(old_core_pid))
        })
        .and_then(|record| record["details"]["since_launch_ms"].as_f64())
        .map(|ms| ms.round().max(0.) as u64)
}

/// The ready time the journal records: the one the incident journal gave, else the wall-clock time
/// from the restart request to the reconnection of the replacement core (an upper bound of the
/// time to the first answer, not of the surfaces).
pub fn ready_or_wall_clock(from_incidents: Option<u64>, wall_clock: Duration) -> u64 {
    from_incidents.unwrap_or(wall_clock.as_millis() as u64)
}

// ---------------------------------------------------------------------------------------------
// User input
// ---------------------------------------------------------------------------------------------

/// Tells a user input from the recipe's own pointer moves, through the tick of the last input
/// (`GetLastInputInfo`).
///
/// To verify on a real run: whether `SetCursorPos` itself refreshes that tick is not documented
/// and not certain. The watch is built for either answer: after every move of its own the recipe
/// calls [`InputWatch::rebase`], which takes the tick as it then stands as the reference, and
/// only a later change counts as the user's.
#[derive(Debug, Clone, Copy, Default)]
pub struct InputWatch {
    reference: Option<u32>,
}

impl InputWatch {
    /// The current tick becomes the reference: whatever happened until now is not the user's.
    pub fn rebase(&mut self, tick: Option<u32>) {
        self.reference = tick;
    }

    /// The tick moved since the reference. It becomes the new reference, so each input is
    /// reported once. An unreadable tick never reports anything.
    pub fn disturbed(&mut self, tick: Option<u32>) -> bool {
        let moved = matches!((self.reference, tick), (Some(before), Some(now)) if before != now);
        if tick.is_some() {
            self.reference = tick;
        }
        moved
    }
}

// ---------------------------------------------------------------------------------------------
// The context of a run
// ---------------------------------------------------------------------------------------------

/// The zones of a surface that carry Modules, in the configuration (`objects.rs`).
const ZONES: [&str; 3] = ["start", "center", "end"];

/// The options of a Module declaration: its `options` table, or the declaration itself (the
/// configuration writes them inline).
fn module_options(module: &Value) -> &Value {
    module.get("options").unwrap_or(module)
}

/// A Module in standby (`enabled = false`) draws and samples nothing.
fn in_standby(module: &Value) -> bool {
    module_options(module)
        .get("enabled")
        .and_then(Value::as_bool)
        == Some(false)
}

/// The pace of the Gloofy of a Brand Module when it plays expressions on its own (`playful`, the
/// default, with at least one expression), like the host's `gloofy::Options`.
fn gloofy_pace(module: &Value) -> Option<GloofyPace> {
    let kind = match module {
        Value::String(kind) => kind.as_str(),
        other => other.get("type")?.as_str()?,
    };
    if kind != "brand" {
        return None;
    }
    let options = module_options(module);
    let text = |key: &str| options.get(key).and_then(Value::as_str);
    if matches!(text("motion"), Some("still" | "reactive")) {
        return None;
    }
    if options
        .get("expressions")
        .and_then(Value::as_array)
        .is_some_and(Vec::is_empty)
    {
        return None;
    }
    Some(match text("frequency") {
        Some("calm") => GloofyPace::Calm,
        Some("normal") => GloofyPace::Normal,
        _ => GloofyPace::Lively,
    })
}

/// The surfaces of the configuration with their kind and the types of their Modules, in
/// configuration order, without the Modules in standby. A surface without a name is not
/// addressable and not listed.
pub fn context_of(config: &Value, theme: String) -> ContextInfo {
    let surfaces = config
        .get("surface")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|surface| {
            let name = surface
                .get("name")?
                .as_str()
                .filter(|name| !name.is_empty())?;
            let declared: Vec<&Value> = ZONES
                .iter()
                .filter_map(|zone| surface.get(zone)?.as_array())
                .flatten()
                .filter(|module| !in_standby(module))
                .collect();
            let modules = declared
                .iter()
                .filter_map(|module| match module {
                    Value::String(kind) => Some(kind.clone()),
                    other => other.get("type")?.as_str().map(str::to_owned),
                })
                .collect();
            let gloofy = declared
                .iter()
                .filter_map(|module| gloofy_pace(module))
                .max();
            Some(SurfaceInfo {
                name: name.to_owned(),
                kind: surface
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown")
                    .to_owned(),
                modules,
                gloofy,
            })
        })
        .collect();
    ContextInfo { theme, surfaces }
}

/// The names of the Docks, in configuration order.
pub fn dock_names(context: &ContextInfo) -> Vec<String> {
    context
        .surfaces
        .iter()
        .filter(|surface| surface.kind == "dock")
        .map(|surface| surface.name.clone())
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Time
// ---------------------------------------------------------------------------------------------

/// `2026-10-28T14:32:05Z`: the form the journal records and the file stem reads.
pub fn utc_stamp(time: SystemTime) -> String {
    let full = loof_profile::logs::utc_timestamp(time);
    format!("{}Z", full.get(..19).unwrap_or(&full))
}

/// Days since 1970-01-01 of a proleptic Gregorian date (H. Hinnant's `days_from_civil`).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let shifted_month = (month + 9) % 12;
    let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The instant of a `2026-10-28T14:32:05Z` stamp, in milliseconds since the Unix epoch.
pub fn parse_utc_ms(stamp: &str) -> Option<u64> {
    let number = |range: std::ops::Range<usize>| stamp.get(range)?.parse::<i64>().ok();
    let bytes = stamp.as_bytes();
    if bytes.len() < 19 || bytes[4] != b'-' || bytes[7] != b'-' || bytes[10] != b'T' {
        return None;
    }
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    let seconds = days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second;
    u64::try_from(seconds).ok().map(|seconds| seconds * 1_000)
}

// ---------------------------------------------------------------------------------------------
// The journals on disk
// ---------------------------------------------------------------------------------------------

/// Where the journals of this profile live: `<logs>\perf`.
pub fn perf_dir() -> Option<PathBuf> {
    loof_profile::logs::dir().map(|logs| logs.join(PERF_FOLDER))
}

/// The two files a run leaves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    pub json: PathBuf,
    pub text: PathBuf,
}

/// The names of the files of `directory`; an absent folder has none.
fn file_names(directory: &Path) -> Vec<String> {
    std::fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect()
}

/// Reads a journal; a file that is missing or not a journal of this model gives `None`.
pub fn read_journal(path: &Path) -> Option<Journal> {
    let body = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&body).ok()
}

/// Writes `perf-<version>-<stamp>.json` and its `.txt` summary in `directory` (created if needed).
/// The summary compares with the journal that came right before in the same folder. A run in the
/// same minute as another of the same version replaces its files.
pub fn write_journal(directory: &Path, journal: &Journal) -> io::Result<Written> {
    std::fs::create_dir_all(directory)?;
    let stem = file_stem(&journal.gloof.version, &journal.started_utc);
    let names = file_names(directory);
    let previous = previous_journal_name(names.iter().map(String::as_str), &stem)
        .and_then(|name| read_journal(&directory.join(name)));
    let json = directory.join(format!("{stem}.json"));
    let text = directory.join(format!("{stem}.txt"));
    let body = serde_json::to_string_pretty(journal).map_err(io::Error::other)?;
    std::fs::write(&json, body)?;
    std::fs::write(&text, summary_text(journal, previous.as_ref()))?;
    Ok(Written { json, text })
}

/// The newest run on disk and the one before it, for the Developer line and the result card.
#[derive(Debug, Clone, PartialEq)]
pub struct LastRun {
    pub journal: Journal,
    pub previous: Option<Journal>,
    pub json: PathBuf,
}

impl LastRun {
    /// The summary to paste in an issue: the `.txt` beside the journal if it is there, else
    /// rebuilt from the journals.
    pub fn summary(&self) -> String {
        std::fs::read_to_string(self.json.with_extension("txt"))
            .unwrap_or_else(|_| summary_text(&self.journal, self.previous.as_ref()))
    }
}

/// The newest readable journal of `directory`, with the one before it.
pub fn load_last(directory: &Path) -> Option<LastRun> {
    let names = file_names(directory);
    let latest = latest_journal_name(names.iter().map(String::as_str))?;
    let json = directory.join(latest);
    let journal = read_journal(&json)?;
    let previous = previous_journal_name(names.iter().map(String::as_str), latest)
        .and_then(|name| read_journal(&directory.join(name)));
    Some(LastRun {
        journal,
        previous,
        json,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn window(pid: u32, title: &str, rect: Rect, visible: bool) -> WindowInfo {
        WindowInfo {
            pid,
            title: title.to_owned(),
            rect,
            visible,
        }
    }

    const DOCK_RECT: Rect = Rect {
        left: 500,
        top: 1300,
        right: 2060,
        bottom: 1400,
    };

    #[test]
    fn a_rect_has_a_centre_and_an_area() {
        assert_eq!(DOCK_RECT.centre(), (1280, 1350));
        assert!(!DOCK_RECT.is_empty());
        let flat = Rect {
            bottom: DOCK_RECT.top,
            ..DOCK_RECT
        };
        assert!(flat.is_empty());
        // A rectangle left of the origin (a screen on the left) keeps its centre.
        let left = Rect {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1080,
        };
        assert_eq!(left.centre(), (-960, 540));
    }

    #[test]
    fn the_dock_window_is_the_visible_one_of_the_host_titled_after_the_first_dock() {
        let windows = [
            window(10, "gloof top", DOCK_RECT, true),
            // Same title in another process: not the host.
            window(
                99,
                "gloof main",
                Rect {
                    left: 0,
                    ..DOCK_RECT
                },
                true,
            ),
            window(
                10,
                "gloof side",
                Rect {
                    left: 10,
                    ..DOCK_RECT
                },
                true,
            ),
            window(10, "gloof main", DOCK_RECT, true),
        ];
        let docks = ["main".to_owned(), "side".to_owned()];
        let picked = pick_dock_window(&windows, &[10], &docks).expect("a Dock");
        assert_eq!(picked.rect, DOCK_RECT);
        assert_eq!(picked.title, "gloof main");
        // The first Dock is hidden: the next one is aimed at.
        let hidden = [
            window(10, "gloof main", DOCK_RECT, false),
            window(10, "gloof side", DOCK_RECT, true),
        ];
        assert_eq!(
            pick_dock_window(&hidden, &[10], &docks).map(|w| w.title.as_str()),
            Some("gloof side")
        );
    }

    #[test]
    fn no_dock_window_means_the_phase_has_nothing_to_aim_at() {
        let docks = ["main".to_owned()];
        // A Bar is not a Dock, an empty rect has no centre, no Dock configured, no host process.
        let windows = [
            window(10, "gloof top", DOCK_RECT, true),
            window(
                10,
                "gloof main",
                Rect {
                    right: DOCK_RECT.left,
                    ..DOCK_RECT
                },
                true,
            ),
        ];
        assert_eq!(pick_dock_window(&windows, &[10], &docks), None);
        let ok = [window(10, "gloof main", DOCK_RECT, true)];
        assert_eq!(pick_dock_window(&ok, &[10], &[]), None);
        assert_eq!(pick_dock_window(&ok, &[], &docks), None);
    }

    #[test]
    fn the_processes_are_those_beside_the_settings_executable() {
        let candidate = |pid, image: Option<&str>| Candidate {
            pid,
            image: image.map(PathBuf::from),
        };
        let candidates = [
            candidate(1, Some(r"D:\src\target\debug\gloof-core.exe")),
            // The installed gloof running next to the development build.
            candidate(
                2,
                Some(r"C:\Users\me\AppData\Local\gloof\current\gloof-core.exe"),
            ),
            candidate(3, None),
            candidate(4, Some(r"d:/src/target/DEBUG/gloof-core.exe")),
        ];
        assert_eq!(
            pids_beside(&candidates, Path::new(r"D:\src\target\debug")),
            [1, 4]
        );
        assert_eq!(
            pids_beside(
                &candidates,
                Path::new(r"C:\Users\me\AppData\Local\gloof\current\")
            ),
            [2]
        );
        assert!(pids_beside(&candidates, Path::new(r"D:\elsewhere")).is_empty());
    }

    fn incident(at: u64, core_pid: u32, phase: &str, since_launch: u64) -> String {
        json!({
            "timestamp_unix_ms": at,
            "event": "startup_phase",
            "core_pid": core_pid,
            "details": { "phase": phase, "since_launch_ms": since_launch },
        })
        .to_string()
    }

    #[test]
    fn the_ready_time_is_the_new_cores_surfaces_ready_after_the_request() {
        let log = [
            // The old core's own start, long before.
            incident(1_000, 100, "surfaces_ready", 3_900),
            incident(50_000, 100, "handoff_requested", 40_000),
            incident(50_500, 200, "server_ready", 400),
            "not json".to_owned(),
            json!({ "timestamp_unix_ms": 50_900, "event": "ui_host_exited", "core_pid": 200 })
                .to_string(),
            incident(54_700, 200, "surfaces_ready", 4_720),
            incident(55_100, 200, "windows_ready", 5_100),
        ]
        .join("\n");
        assert_eq!(ready_ms_from_incidents(&log, 49_900, 100), Some(4_720));
        // Not there yet: the request was after every record.
        assert_eq!(ready_ms_from_incidents(&log, 60_000, 100), None);
        // The record of the old core never counts, even when it is recent.
        assert_eq!(ready_ms_from_incidents(&log, 900, 200), Some(3_900));
        assert_eq!(ready_ms_from_incidents("", 0, 1), None);
    }

    #[test]
    fn the_last_ready_record_wins_and_the_wall_clock_is_the_fallback() {
        let log = [
            incident(2_000, 5, "surfaces_ready", 4_100),
            incident(3_000, 6, "surfaces_ready", 4_500),
        ]
        .join("\n");
        assert_eq!(ready_ms_from_incidents(&log, 0, 1), Some(4_500));
        assert_eq!(
            ready_or_wall_clock(Some(4_500), Duration::from_secs(9)),
            4_500
        );
        assert_eq!(
            ready_or_wall_clock(None, Duration::from_millis(7_250)),
            7_250
        );
    }

    #[test]
    fn only_a_change_of_the_input_tick_after_a_rebase_disturbs() {
        let mut watch = InputWatch::default();
        // Nothing known yet: nothing to report, whatever the tick.
        assert!(!watch.disturbed(Some(10)));
        watch.rebase(Some(10));
        assert!(!watch.disturbed(Some(10)));
        // The user typed: reported once, then it is the reference.
        assert!(watch.disturbed(Some(25)));
        assert!(!watch.disturbed(Some(25)));
        // The recipe moved the pointer and the tick moved with it: rebased, not reported.
        watch.rebase(Some(40));
        assert!(!watch.disturbed(Some(40)));
        // An unreadable tick reports nothing and keeps the reference.
        assert!(!watch.disturbed(None));
        assert!(watch.disturbed(Some(41)));
    }

    #[test]
    fn the_context_lists_the_surfaces_with_their_kind_and_module_types() {
        let config = json!({ "surface": [
            { "type": "bar", "name": "top", "start": ["start"], "center": [], "end": ["datetime"] },
            { "type": "dock", "name": "main-dock",
              "center": ["applications", { "type": "separator" }, "systray"],
              "end": [{ "type": "system_menu", "design": "power" }] },
            { "type": "dock" },
            { "type": "dock", "name": "side-dock" },
        ] });
        let context = context_of(&config, "Daylight".to_owned());
        assert_eq!(context.theme, "Daylight");
        let shown: Vec<(&str, &str, Vec<&str>)> = context
            .surfaces
            .iter()
            .map(|s| {
                (
                    s.name.as_str(),
                    s.kind.as_str(),
                    s.modules.iter().map(String::as_str).collect(),
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                ("top", "bar", vec!["start", "datetime"]),
                (
                    "main-dock",
                    "dock",
                    vec!["applications", "separator", "systray", "system_menu"]
                ),
                ("side-dock", "dock", vec![]),
            ]
        );
        assert_eq!(dock_names(&context), ["main-dock", "side-dock"]);
        assert!(context_of(&json!({}), String::new()).surfaces.is_empty());
        assert!(context.surfaces.iter().all(|s| s.gloofy.is_none()));
    }

    #[test]
    fn the_context_leaves_out_standby_and_knows_the_pace_of_gloofy() {
        let config = json!({ "surface": [
            { "type": "bar", "name": "bar", "start": ["brand", "cpu"],
              "end": [{ "type": "systray", "enabled": false }] },
            { "type": "bar", "name": "calm", "start": [
                { "type": "brand", "frequency": "calm" },
                { "type": "brand", "options": { "frequency": "normal" } },
            ] },
            { "type": "bar", "name": "quiet", "start": [
                { "type": "brand", "motion": "reactive" },
                { "type": "brand", "expressions": [] },
                { "type": "brand", "options": { "enabled": false } },
            ] },
        ] });
        let context = context_of(&config, String::new());
        let shown: Vec<(&str, usize, Option<GloofyPace>)> = context
            .surfaces
            .iter()
            .map(|s| (s.name.as_str(), s.modules.len(), s.gloofy))
            .collect();
        assert_eq!(
            shown,
            [
                ("bar", 2, Some(GloofyPace::Lively)),
                ("calm", 2, Some(GloofyPace::Normal)),
                ("quiet", 2, None),
            ]
        );
    }

    #[test]
    fn stamps_are_utc_seconds_and_read_back_to_the_same_instant() {
        let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_793_197_925);
        let stamp = utc_stamp(time);
        assert_eq!(stamp, "2026-10-28T14:32:05Z");
        assert_eq!(parse_utc_ms(&stamp), Some(1_793_197_925_000));
        assert_eq!(parse_utc_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_utc_ms("2026-13-01T00:00:00Z"), None);
        assert_eq!(parse_utc_ms("yesterday"), None);
        assert_eq!(parse_utc_ms("1969-12-31T23:59:59Z"), None);
    }

    fn scratch(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("loof-settings-perf-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        folder
    }

    #[test]
    fn journals_are_written_with_a_summary_that_compares_with_the_previous_run() {
        use crate::perf_recipe::demo;
        let folder = scratch("write");
        let first = demo::journal("0.9.0-beta.2", "2026-10-26T09:00:12Z", 31.0, 573.0);
        let second = demo::journal("0.9.0-beta.3", "2026-10-28T14:32:05Z", 25.0, 512.0);
        let one = write_journal(&folder, &first).expect("first journal");
        assert!(one.json.ends_with("perf-0.9.0-beta.2-20261026-0900.json"));
        assert!(
            !std::fs::read_to_string(&one.text)
                .unwrap()
                .contains("Compared with")
        );
        let two = write_journal(&folder, &second).expect("second journal");
        assert!(two.json.ends_with("perf-0.9.0-beta.3-20261028-1432.json"));
        let text = std::fs::read_to_string(&two.text).unwrap();
        assert!(text.contains("Compared with: gloof 0.9.0-beta.2"), "{text}");
        assert_eq!(read_journal(&two.json).as_ref(), Some(&second));

        let last = load_last(&folder).expect("the newest run");
        assert_eq!(last.journal, second);
        assert_eq!(last.previous.as_ref(), Some(&first));
        assert_eq!(last.summary(), text);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn an_absent_or_junk_folder_has_no_last_run() {
        let folder = scratch("junk");
        assert!(load_last(&folder).is_none());
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join("perf-0.9.0-20261028-1432.json"),
            "{ not a journal",
        )
        .unwrap();
        std::fs::write(folder.join("notes.json"), "{}").unwrap();
        assert!(load_last(&folder).is_none());
        let _ = std::fs::remove_dir_all(&folder);
    }
}
