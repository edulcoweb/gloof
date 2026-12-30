//! The performance recipe: phases, budgets, footprint maths, journal and summary.
//!
//! The recipe is a scripted run of a few minutes (rest far from the surfaces, pointer on the Dock,
//! a fullscreen window, a shell restart, rest after the restart, Settings memory). During each
//! phase the engine samples the gloof processes before and after; this module turns those two
//! samples into a [`ProcessFootprint`], checks it against the [`Budget`]s of the phase, stores the
//! run as a [`Journal`] (JSON) and writes the plain-text [`summary_text`] to paste in an issue.
//!
//! **Pure**: no Win32, no clock, no file. The sampler lives in `loof-winsys::perf` and the engine
//! that drives the phases in the Settings app; they feed this module [`RawProcess`] values, so the
//! maths and the report are tested here with plain numbers. In the figures,
//! "wake-ups"
//! are context switches, CPU is kernel + user time.

use std::cmp::Ordering;
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Version of the recipe (phases and metrics). A journal records it; a summary compared with a
/// journal of another version says so. Version 2 lets the shell settle before the rests
/// and scales their budgets to what the shell shows.
pub const RECIPE_VERSION: u32 = 2;

/// How many threads a footprint keeps, ordered by wake-ups.
pub const TOP_THREADS: usize = 8;

/// How many threads per process the summary prints.
const SUMMARY_THREADS: usize = 3;

/// Bytes in the "MB" of the report (the `1MB` of the PowerShell scripts).
const MB: f64 = 1_048_576.0;

/// A gloof process the recipe measures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// `gloof-core.exe`, the shell core.
    Core,
    /// `gloof-gpui-host.exe`, the process that draws the surfaces.
    Host,
    /// `gloof-settings.exe`, the Settings app.
    Settings,
}

impl Role {
    /// Every role, in report order.
    pub const ALL: [Role; 3] = [Role::Core, Role::Host, Role::Settings];

    /// The image name of the process. `loof-profile` (`install.rs`) owns the canonical names but
    /// this crate cannot depend on it, so they are restated here: keep them in step.
    pub fn exe_name(self) -> &'static str {
        match self {
            Role::Core => "gloof-core.exe",
            Role::Host => "gloof-gpui-host.exe",
            Role::Settings => "gloof-settings.exe",
        }
    }

    /// The word of the report.
    pub fn label(self) -> &'static str {
        match self {
            Role::Core => "Core",
            Role::Host => "Host",
            Role::Settings => "Settings",
        }
    }
}

/// What a phase does; the engine switches on it to drive the scenario.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhaseKind {
    /// Rest, the pointer far from every gloof surface.
    RestFar,
    /// Rest, the pointer on the Dock.
    RestNear,
    /// A black fullscreen window covers the screen.
    Fullscreen,
    /// The shell restarts; the phase measures the time until it is ready.
    Restart,
    /// Rest again once the restarted shell has settled.
    RestAfterRestart,
    /// The memory of the Settings app itself.
    SettingsMemory,
}

/// A measured quantity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Metric {
    /// CPU time (kernel + user) per second, in milliseconds.
    CpuMsPerSec,
    /// Thread wake-ups (context switches) per second.
    WakeupsPerSec,
    /// Working set at the end of the phase, in MB.
    WorkingSetMb,
    /// Private bytes at the end of the phase, in MB.
    PrivateMb,
    /// GDI handles at the end of the phase.
    GdiHandles,
    /// USER handles at the end of the phase.
    UserHandles,
    /// Time from the restart to the shell being ready, in milliseconds (no role).
    ReadyMs,
}

impl Metric {
    /// The word of the report (`wake-ups/s`).
    pub fn label(self) -> &'static str {
        match self {
            Metric::CpuMsPerSec => "CPU ms/s",
            Metric::WakeupsPerSec => "wake-ups/s",
            Metric::WorkingSetMb => "working set MB",
            Metric::PrivateMb => "private MB",
            Metric::GdiHandles => "GDI handles",
            Metric::UserHandles => "USER handles",
            Metric::ReadyMs => "ready time ms",
        }
    }

    /// Rates keep one decimal in the report, sizes and counts are integers.
    fn is_rate(self) -> bool {
        matches!(self, Metric::CpuMsPerSec | Metric::WakeupsPerSec)
    }
}

/// The Modules a provider of the core samples every second: they keep the core busy and redraw
/// their surface every second.
pub const LIVE_MODULES: [&str; 6] = ["cpu", "ram", "disk", "net", "gpu", "bat"];

/// How often an animated Gloofy plays an expression (the Brand module's `frequency`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GloofyPace {
    Calm,
    Normal,
    Lively,
}

impl GloofyPace {
    pub fn label(self) -> &'static str {
        match self {
            GloofyPace::Calm => "calm",
            GloofyPace::Normal => "normal",
            GloofyPace::Lively => "lively",
        }
    }
}

/// What the shell shows, as far as the budgets of the rests are concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Load {
    pub surfaces: usize,
    /// Surfaces with at least one of the [`LIVE_MODULES`]: they redraw every second.
    pub live_surfaces: usize,
    pub modules: usize,
    /// Modules among the [`LIVE_MODULES`].
    pub live_modules: usize,
    /// The liveliest animated Gloofy, if any.
    pub gloofy: Option<GloofyPace>,
}

impl Load {
    pub fn of(context: &ContextInfo) -> Self {
        let mut load = Load::default();
        for surface in &context.surfaces {
            let live = surface
                .modules
                .iter()
                .filter(|kind| LIVE_MODULES.contains(&kind.as_str()))
                .count();
            load.surfaces += 1;
            load.modules += surface.modules.len();
            load.live_modules += live;
            load.live_surfaces += usize::from(live > 0);
            load.gloofy = load.gloofy.max(surface.gloofy);
        }
        load
    }

    /// One line for the summary: what the budgets were scaled to.
    pub fn describe(&self) -> String {
        format!(
            "{} surfaces ({} redrawn every second), {} modules ({} sampled every second), {}",
            self.surfaces,
            self.live_surfaces,
            self.modules,
            self.live_modules,
            self.gloofy.map_or("no animated Gloofy".to_owned(), |pace| {
                format!("Gloofy {}", pace.label())
            }),
        )
    }
}

/// How a bound grows with the [`Load`]: what each surface, Module and Gloofy may add. The
/// coefficients are deliberately round; they come from the runs on the test laptop.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scale {
    pub per_surface: f64,
    pub per_live_surface: f64,
    pub per_module: f64,
    pub per_live_module: f64,
    /// By the pace of the liveliest Gloofy: calm, normal, lively.
    pub gloofy: [f64; 3],
}

impl Scale {
    /// A bound that does not depend on what the shell shows.
    pub const FIXED: Scale = Scale {
        per_surface: 0.0,
        per_live_surface: 0.0,
        per_module: 0.0,
        per_live_module: 0.0,
        gloofy: [0.0; 3],
    };

    fn extra(&self, load: &Load) -> f64 {
        let gloofy = load.gloofy.map_or(0.0, |pace| self.gloofy[pace as usize]);
        self.per_surface * load.surfaces as f64
            + self.per_live_surface * load.live_surfaces as f64
            + self.per_module * load.modules as f64
            + self.per_live_module * load.live_modules as f64
            + gloofy
    }
}

/// An upper bound on a metric during a phase.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Budget {
    /// The process the bound applies to; `None` for [`Metric::ReadyMs`].
    pub role: Option<Role>,
    /// The bounded metric.
    pub metric: Metric,
    /// The bound of a shell that shows nothing.
    pub max: f64,
    /// What the shell's content adds to `max`.
    pub scale: Scale,
}

impl Budget {
    /// The bound for a shell that shows `load`.
    pub fn max_for(&self, load: &Load) -> f64 {
        round2(self.max + self.scale.extra(load))
    }
}

const fn budget(role: Role, metric: Metric, max: f64) -> Budget {
    scaled(role, metric, max, Scale::FIXED)
}

const fn scaled(role: Role, metric: Metric, max: f64, scale: Scale) -> Budget {
    Budget {
        role: Some(role),
        metric,
        max,
        scale,
    }
}

/// The Host's CPU at rest: a surface redrawn every second costs one layout and paint per second,
/// every Module adds to it, and Gloofy redraws its surface at 60 frames/s while it plays.
const HOST_CPU_SCALE: Scale = Scale {
    per_live_surface: 5.0,
    per_module: 0.25,
    gloofy: [1.0, 2.0, 4.0],
    ..Scale::FIXED
};

/// One scripted phase of the recipe.
#[derive(Debug, Clone, Copy)]
pub struct Phase {
    /// Stable id, the key of the journal's phase records.
    pub id: &'static str,
    /// What the phase does.
    pub kind: PhaseKind,
    /// How long the phase measures (for [`PhaseKind::Restart`], the timeout of the restart).
    pub duration: Duration,
    /// Short title for the UI and the report.
    pub title: &'static str,
    /// One sentence for the UI.
    pub description: &'static str,
    /// The bounds the phase is checked against.
    pub budgets: &'static [Budget],
}

/// Budgets of the two rest phases. Version 1 held fixed bounds calibrated on a shell
/// that never redrew every second (0.1.0-beta.4). Now they grow with the [`Load`]: on the
/// test laptop (i5-1135G7) a Bar of eleven Modules, four of them sampled every second, plus a
/// lively Gloofy and a Dock gives the Host 15 ms/s and 80 wake-ups/s, the core 14 ms/s and 180
/// wake-ups/s. They stay far below the cost of the beta 2 (Host at 670 wake-ups/s).
const REST_BUDGETS: &[Budget] = &[
    scaled(
        Role::Core,
        Metric::CpuMsPerSec,
        8.0,
        Scale {
            per_live_module: 1.5,
            ..Scale::FIXED
        },
    ),
    scaled(
        Role::Core,
        Metric::WakeupsPerSec,
        120.0,
        Scale {
            per_live_module: 15.0,
            ..Scale::FIXED
        },
    ),
    scaled(Role::Host, Metric::CpuMsPerSec, 3.0, HOST_CPU_SCALE),
    scaled(
        Role::Host,
        Metric::WakeupsPerSec,
        30.0,
        Scale {
            per_surface: 15.0,
            per_live_module: 5.0,
            ..Scale::FIXED
        },
    ),
];

/// The phases of the recipe, in order. The rests' budgets scale with the [`Load`]
/// ([`REST_BUDGETS`]); the pointer on the Dock adds 7 ms/s to the rest's CPU.
pub const PHASES_V1: [Phase; 6] = [
    Phase {
        id: "rest-far",
        kind: PhaseKind::RestFar,
        duration: Duration::from_secs(30),
        title: "Rest, pointer far away",
        description: "Hands off: the pointer stays away from every gloof surface.",
        budgets: REST_BUDGETS,
    },
    Phase {
        id: "rest-near",
        kind: PhaseKind::RestNear,
        duration: Duration::from_secs(10),
        title: "Pointer on the Dock",
        description: "The pointer rests on the Dock.",
        budgets: &[scaled(
            Role::Host,
            Metric::CpuMsPerSec,
            10.0,
            HOST_CPU_SCALE,
        )],
    },
    Phase {
        id: "fullscreen",
        kind: PhaseKind::Fullscreen,
        duration: Duration::from_secs(20),
        title: "Fullscreen window",
        description: "A black fullscreen window covers the screen.",
        budgets: &[
            budget(Role::Host, Metric::CpuMsPerSec, 8.0),
            budget(Role::Host, Metric::WakeupsPerSec, 30.0),
        ],
    },
    Phase {
        id: "restart",
        kind: PhaseKind::Restart,
        duration: Duration::from_secs(30),
        title: "Shell restart",
        description: "gloof restarts; the time until it is ready is measured.",
        budgets: &[Budget {
            role: None,
            metric: Metric::ReadyMs,
            max: 3000.0,
            scale: Scale::FIXED,
        }],
    },
    Phase {
        id: "rest-after-restart",
        kind: PhaseKind::RestAfterRestart,
        duration: Duration::from_secs(15),
        title: "Rest after restart",
        description: "Rest again once the restarted shell has settled.",
        budgets: REST_BUDGETS,
    },
    Phase {
        id: "settings-memory",
        kind: PhaseKind::SettingsMemory,
        duration: Duration::from_secs(5),
        title: "Settings memory",
        description: "The memory of the Settings app itself.",
        budgets: &[budget(Role::Settings, Metric::PrivateMb, 150.0)],
    },
];

/// The phase of recipe v1 with this id.
pub fn phase_by_id(id: &str) -> Option<&'static Phase> {
    PHASES_V1.iter().find(|phase| phase.id == id)
}

/// A thread at one sampling moment, as the engine reads it from the system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawThread {
    /// Thread id.
    pub tid: u32,
    /// The thread name when it has one.
    pub name: Option<String>,
    /// Kernel + user time, in units of 100 ns.
    pub cpu_100ns: u64,
    /// Context switches since the thread started.
    pub context_switches: u64,
}

/// A process at one sampling moment, as the engine reads it from the system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawProcess {
    /// Which gloof process it is.
    pub role: Role,
    /// Process id.
    pub pid: u32,
    /// Kernel + user time, in units of 100 ns.
    pub cpu_100ns: u64,
    /// Context switches of the live threads, summed.
    pub context_switches: u64,
    /// Working set, in bytes.
    pub working_set: u64,
    /// Private bytes.
    pub private_bytes: u64,
    /// Private working set, in bytes: the Memory column of the Task Manager.
    pub private_working_set: u64,
    /// GDI handles.
    pub gdi: u32,
    /// USER handles.
    pub user: u32,
    /// The live threads.
    pub threads: Vec<RawThread>,
}

/// What a thread cost during a phase.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThreadFootprint {
    /// Thread id.
    pub tid: u32,
    /// The thread name when it has one.
    pub name: Option<String>,
    /// CPU milliseconds per second.
    pub cpu_ms_per_s: f64,
    /// Wake-ups per second.
    pub wakeups_per_s: f64,
}

/// What a process cost during a phase.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProcessFootprint {
    /// Which gloof process it is.
    pub role: Role,
    /// Process id at the end of the phase.
    pub pid: u32,
    /// The process was not the same at the start and at the end (it restarted): the rates are not
    /// meaningful and are zero.
    pub restarted: bool,
    /// CPU milliseconds per second.
    pub cpu_ms_per_s: f64,
    /// Wake-ups (context switches) per second.
    pub wakeups_per_s: f64,
    /// Working set at the end, in MB.
    pub working_set_mb: f64,
    /// Private bytes at the end, in MB.
    pub private_mb: f64,
    /// Private working set at the end, in MB: the Memory column of the Task Manager. Zero in the
    /// journals written before it was measured.
    #[serde(default)]
    pub private_ws_mb: f64,
    /// GDI handles at the end.
    pub gdi: u32,
    /// USER handles at the end.
    pub user: u32,
    /// The [`TOP_THREADS`] threads that woke up the most, most first.
    pub threads: Vec<ThreadFootprint>,
}

fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

/// A counter's rate over `secs` seconds; a counter that went backwards (a thread ended) is zero.
fn rate(before: u64, after: u64, secs: f64) -> f64 {
    if secs <= 0.0 {
        return 0.0;
    }
    after.saturating_sub(before) as f64 / secs
}

/// Context switches of `after`'s threads since `before`: each thread counts its own change,
/// a thread born during the phase counts from zero. Taking the live threads' total at both ends
/// instead lost a thread that ended: its count left the total, which fell, and the rate read zero.
/// A sample without threads falls back on the totals.
fn switches_between(before: &RawProcess, after: &RawProcess) -> u64 {
    if after.threads.is_empty() {
        return after
            .context_switches
            .saturating_sub(before.context_switches);
    }
    after
        .threads
        .iter()
        .map(|thread| {
            let first = before
                .threads
                .iter()
                .find(|t| t.tid == thread.tid)
                .map_or(0, |t| t.context_switches);
            thread.context_switches.saturating_sub(first)
        })
        .sum()
}

/// The footprint of `role` between two samples taken `elapsed` apart.
///
/// Rates use saturating maths: a counter that went backwards gives zero rather than a huge
/// number. Threads that were not in `before` count from zero; threads gone from `after` are
/// ignored. If the two samples are not the same process (the shell restarted in between), the
/// footprint is flagged [`restarted`](ProcessFootprint::restarted), its rates and threads are
/// empty, and the memory and handles are those of `after`.
pub fn footprint(
    role: Role,
    before: &RawProcess,
    after: &RawProcess,
    elapsed: Duration,
) -> ProcessFootprint {
    let secs = elapsed.as_secs_f64();
    let mut result = ProcessFootprint {
        role,
        pid: after.pid,
        restarted: before.pid != after.pid,
        cpu_ms_per_s: 0.0,
        wakeups_per_s: 0.0,
        working_set_mb: round2(after.working_set as f64 / MB),
        private_mb: round2(after.private_bytes as f64 / MB),
        private_ws_mb: round2(after.private_working_set as f64 / MB),
        gdi: after.gdi,
        user: after.user,
        threads: Vec::new(),
    };
    if result.restarted {
        return result;
    }
    // 10_000 units of 100 ns make a millisecond.
    result.cpu_ms_per_s = round2(rate(before.cpu_100ns, after.cpu_100ns, secs) / 10_000.0);
    result.wakeups_per_s = round2(rate(0, switches_between(before, after), secs));
    let mut threads: Vec<ThreadFootprint> = after
        .threads
        .iter()
        .map(|thread| {
            let first = before.threads.iter().find(|t| t.tid == thread.tid);
            ThreadFootprint {
                tid: thread.tid,
                name: thread
                    .name
                    .clone()
                    .or_else(|| first.and_then(|t| t.name.clone())),
                cpu_ms_per_s: round2(
                    rate(first.map_or(0, |t| t.cpu_100ns), thread.cpu_100ns, secs) / 10_000.0,
                ),
                wakeups_per_s: round2(rate(
                    first.map_or(0, |t| t.context_switches),
                    thread.context_switches,
                    secs,
                )),
            }
        })
        .collect();
    threads.sort_by(|a, b| {
        b.wakeups_per_s
            .partial_cmp(&a.wakeups_per_s)
            .unwrap_or(Ordering::Equal)
            .then(
                b.cpu_ms_per_s
                    .partial_cmp(&a.cpu_ms_per_s)
                    .unwrap_or(Ordering::Equal),
            )
            .then(a.tid.cmp(&b.tid))
    });
    threads.truncate(TOP_THREADS);
    result.threads = threads;
    result
}

/// The gloof running, as the journal records it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GloofInfo {
    /// Version (`0.9.0-beta.3`).
    pub version: String,
    /// Update channel (`beta`).
    pub channel: String,
    /// Which installation runs (`installed`, `dev`, …).
    pub installation: String,
    /// Git commit of the build when known.
    #[serde(default)]
    pub commit: Option<String>,
}

/// A display of the machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplayInfo {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Scale, in percent (`150`).
    pub scale_percent: u32,
    /// The primary display.
    pub primary: bool,
}

/// The machine the recipe ran on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineInfo {
    /// Windows build number.
    pub windows_build: String,
    /// CPU model.
    pub cpu: String,
    /// Logical processors.
    pub logical_cpus: u32,
    /// `"ac"`, `"battery"` or `"unknown"`.
    pub power: String,
    /// Physical memory of the machine, in MB, when known.
    #[serde(default)]
    pub ram_total_mb: Option<u64>,
    /// Physical memory available when the run started, in MB, when known.
    #[serde(default)]
    pub ram_available_mb: Option<u64>,
    /// The displays.
    pub displays: Vec<DisplayInfo>,
}

/// A surface (Bar, Dock…) of the configuration the recipe ran with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SurfaceInfo {
    /// Name of the instance.
    pub name: String,
    /// Kind of surface.
    pub kind: String,
    /// The Modules it carries (not those in standby).
    pub modules: Vec<String>,
    /// The pace of its liveliest Gloofy that plays expressions on its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gloofy: Option<GloofyPace>,
}

/// The configuration the recipe ran with: what the figures are the figures of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextInfo {
    /// The active Theme.
    pub theme: String,
    /// The surfaces and their Modules.
    pub surfaces: Vec<SurfaceInfo>,
}

/// A bound checked against a measured value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Verdict {
    /// The process; `None` for the ready time.
    pub role: Option<Role>,
    /// The checked metric.
    pub metric: Metric,
    /// The measured value.
    pub value: f64,
    /// The bound.
    pub max: f64,
    /// `value <= max`.
    pub ok: bool,
}

/// What one phase produced.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhaseRecord {
    /// Id of the phase ([`Phase::id`]).
    pub id: String,
    /// How long it really measured, in milliseconds.
    pub duration_ms: u64,
    /// Something disturbed the phase (the figures may be off).
    pub perturbed: bool,
    /// The phase was cut short.
    pub cancelled: bool,
    /// The phase did not run because the machine has nothing to run it on (no Dock for the
    /// pointer-on-the-Dock phase, no full-screen window): it has no figures and no verdict.
    #[serde(default)]
    pub skipped: bool,
    /// For the restart phase: time until the shell was ready.
    #[serde(default)]
    pub ready_ms: Option<u64>,
    /// The footprint of each measured process.
    pub processes: Vec<ProcessFootprint>,
    /// The budgets of the phase checked against the figures.
    pub verdicts: Vec<Verdict>,
}

/// A whole run of the recipe, the JSON the engine writes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Journal {
    /// [`RECIPE_VERSION`] the run followed.
    pub recipe: u32,
    /// Start of the run, UTC (`2026-10-28T14:32:05Z`).
    pub started_utc: String,
    /// The gloof that ran.
    pub gloof: GloofInfo,
    /// The machine.
    pub machine: MachineInfo,
    /// The configuration.
    pub context: ContextInfo,
    /// The phases, in the order they ran.
    pub phases: Vec<PhaseRecord>,
}

fn metric_value(footprint: &ProcessFootprint, metric: Metric) -> Option<f64> {
    match metric {
        Metric::CpuMsPerSec if !footprint.restarted => Some(footprint.cpu_ms_per_s),
        Metric::WakeupsPerSec if !footprint.restarted => Some(footprint.wakeups_per_s),
        Metric::WorkingSetMb => Some(footprint.working_set_mb),
        Metric::PrivateMb => Some(footprint.private_mb),
        Metric::GdiHandles => Some(f64::from(footprint.gdi)),
        Metric::UserHandles => Some(f64::from(footprint.user)),
        _ => None,
    }
}

/// Checks the budgets of `phase` against the figures of its processes.
///
/// A budget on a process that is not among `processes` (not running) or whose rates are
/// meaningless (it restarted) produces no verdict: the journal's process list shows the absence.
/// The ready-time budget is checked against `ready_ms`; a restart that never became ready
/// (`None`) fails it with the timeout of the phase as value. The bounds are those of a shell that
/// shows `load`.
pub fn verdicts(
    phase: &Phase,
    load: &Load,
    processes: &[ProcessFootprint],
    ready_ms: Option<u64>,
) -> Vec<Verdict> {
    phase
        .budgets
        .iter()
        .filter_map(|budget| {
            let value = match (budget.role, budget.metric) {
                (_, Metric::ReadyMs) => Some(match ready_ms {
                    Some(ms) => ms as f64,
                    None => phase.duration.as_millis() as f64,
                }),
                (Some(role), metric) => processes
                    .iter()
                    .find(|p| p.role == role)
                    .and_then(|p| metric_value(p, metric)),
                (None, _) => None,
            }?;
            let timed_out = budget.metric == Metric::ReadyMs && ready_ms.is_none();
            let max = budget.max_for(load);
            Some(Verdict {
                role: budget.role,
                metric: budget.metric,
                value,
                max,
                ok: !timed_out && value <= max,
            })
        })
        .collect()
}

/// Keeps ASCII letters, digits, `.` and `-`; anything else becomes `-`.
fn file_safe(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect()
}

/// The file stem of a journal, `perf-<version>-<YYYYMMDD-HHMM>`.
///
/// `started_utc_compact` is the start of the run; only its digits are read, so `20261028-1432`
/// and `2026-10-28T14:32:05Z` both give `20261028-1432`. The version is made file-safe.
pub fn file_stem(version: &str, started_utc_compact: &str) -> String {
    let digits: String = started_utc_compact
        .chars()
        .filter(char::is_ascii_digit)
        .take(12)
        .collect();
    let stamp = if digits.len() == 12 {
        format!("{}-{}", &digits[..8], &digits[8..])
    } else {
        file_safe(started_utc_compact)
    };
    format!("perf-{}-{stamp}", file_safe(version))
}

/// `(YYYYMMDD-HHMM, whole stem)` of a journal name (`perf-0.9.0-20261028-1432[.json]`).
fn name_key(name: &str) -> Option<(&str, &str)> {
    let stem = name.strip_suffix(".json").unwrap_or(name);
    let stem = stem.strip_prefix("perf-")?;
    let stamp = stem.get(stem.len().checked_sub(13)?..)?;
    let bytes = stamp.as_bytes();
    let well_formed = bytes[8] == b'-'
        && bytes[..8].iter().all(u8::is_ascii_digit)
        && bytes[9..].iter().all(u8::is_ascii_digit);
    well_formed.then_some((stamp, stem))
}

/// The journal that came right before `current` among `names` (the `perf-*.json` files of the
/// folder): the latest one by timestamp, strictly earlier than `current`. `current` may be given
/// with or without `.json`. Names that are not journal names are ignored.
pub fn previous_journal_name<'a>(
    names: impl Iterator<Item = &'a str>,
    current: &str,
) -> Option<&'a str> {
    let current = name_key(current)?;
    names
        .filter(|name| name.ends_with(".json"))
        .filter_map(|name| name_key(name).map(|key| (key, name)))
        .filter(|(key, _)| *key < current)
        .max_by_key(|(key, _)| *key)
        .map(|(_, name)| name)
}

/// The newest journal among `names` (the `perf-*.json` files of the folder), by timestamp. Names
/// that are not journal names are ignored.
pub fn latest_journal_name<'a>(names: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    names
        .filter(|name| name.ends_with(".json"))
        .filter_map(|name| name_key(name).map(|key| (key, name)))
        .max_by_key(|(key, _)| *key)
        .map(|(_, name)| name)
}

/// Lays out rows in columns: the first left-aligned, the others right-aligned, ` | ` between.
fn table(rows: &[Vec<String>]) -> Vec<String> {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let widths: Vec<usize> = (0..columns)
        .map(|c| {
            rows.iter()
                .filter_map(|row| row.get(c))
                .map(|cell| cell.chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    rows.iter()
        .map(|row| {
            let cells: Vec<String> = row
                .iter()
                .enumerate()
                .map(|(c, cell)| {
                    let pad = widths[c].saturating_sub(cell.chars().count());
                    if c == 0 {
                        format!("{cell}{}", " ".repeat(pad))
                    } else {
                        format!("{}{cell}", " ".repeat(pad))
                    }
                })
                .collect();
            cells.join(" | ").trim_end().to_string()
        })
        .collect()
}

/// A value of a metric as the report writes it: rates with one decimal, the rest as integers.
fn format_metric(metric: Metric, value: f64) -> String {
    if metric.is_rate() {
        format!("{value:.1}")
    } else {
        format!("{value:.0}")
    }
}

fn signed_rate(delta: f64) -> String {
    format!("{delta:+.1}")
}

fn first_of(processes: &[ProcessFootprint], role: Role) -> Option<&ProcessFootprint> {
    processes.iter().find(|p| p.role == role)
}

fn seconds(duration_ms: u64) -> String {
    format!("{:.1} s", duration_ms as f64 / 1000.0)
}

fn verdict_subject(verdict: &Verdict) -> String {
    match verdict.role {
        Some(role) => format!("{} {}", role.label(), verdict.metric.label()),
        None => verdict.metric.label().to_string(),
    }
}

/// The plain-text report of a run, meant to be pasted in an issue (the user wraps it in a
/// code fence): header, then for each phase a table of the processes, the failed budgets, the
/// marks and the busiest threads of the Core and the Host. With `previous`, the CPU and wake-up
/// columns get a delta against the same phase and process of that earlier run.
/// CPU as the Task Manager shows it: the share of the whole machine, in percent.
pub fn cpu_percent(cpu_ms_per_s: f64, logical_cpus: u32) -> f64 {
    if logical_cpus == 0 {
        return 0.0;
    }
    cpu_ms_per_s / 10.0 / f64::from(logical_cpus)
}

/// "0.11 % CPU, 52 MB memory".
fn task_manager_figures(cpu_ms_per_s: f64, private_ws_mb: f64, logical_cpus: u32) -> String {
    format!(
        "{:.2} % CPU, {:.0} MB memory",
        cpu_percent(cpu_ms_per_s, logical_cpus),
        private_ws_mb
    )
}

/// What the Task Manager would show for the phase, the figures to quote in public: the
/// processes summed as "gloof", then each of them. `None` when a process restarted during the
/// phase (no CPU to show) or when the journal predates the private working set.
pub fn task_manager_line(record: &PhaseRecord, logical_cpus: u32) -> Option<String> {
    let processes = &record.processes;
    if processes.is_empty()
        || processes
            .iter()
            .any(|p| p.restarted || p.private_ws_mb <= 0.0)
    {
        return None;
    }
    let figures =
        |p: &ProcessFootprint| task_manager_figures(p.cpu_ms_per_s, p.private_ws_mb, logical_cpus);
    if let [only] = processes.as_slice() {
        return Some(format!("{} {}", only.role.label(), figures(only)));
    }
    let cpu: f64 = processes.iter().map(|p| p.cpu_ms_per_s).sum();
    let memory: f64 = processes.iter().map(|p| p.private_ws_mb).sum();
    let each: Vec<String> = processes
        .iter()
        .map(|p| format!("{} {}", p.role.label(), figures(p)))
        .collect();
    Some(format!(
        "gloof {} ({})",
        task_manager_figures(cpu, memory, logical_cpus),
        each.join("; ")
    ))
}

/// "16 GB RAM (9.2 GB free)" when the journal knows it.
fn ram_text(machine: &MachineInfo) -> Option<String> {
    let total = machine.ram_total_mb?;
    let gb = |mb: u64| mb as f64 / 1024.0;
    Some(match machine.ram_available_mb {
        Some(free) => format!("{:.0} GB RAM ({:.1} GB free)", gb(total), gb(free)),
        None => format!("{:.0} GB RAM", gb(total)),
    })
}

pub fn summary_text(journal: &Journal, previous: Option<&Journal>) -> String {
    let mut lines: Vec<String> = Vec::new();
    let started = format!(
        "{} UTC",
        journal.started_utc.trim_end_matches('Z').replace('T', " ")
    );
    lines.push(format!(
        "gloof performance recipe v{} - {}",
        journal.recipe, started
    ));
    lines.push(format!(
        "gloof {} ({}, {}{})",
        journal.gloof.version,
        journal.gloof.channel,
        journal.gloof.installation,
        journal
            .gloof
            .commit
            .as_deref()
            .map_or(String::new(), |commit| format!(", {commit}")),
    ));
    let displays: Vec<String> = journal
        .machine
        .displays
        .iter()
        .map(|d| {
            format!(
                "{}x{} @{}%{}",
                d.width,
                d.height,
                d.scale_percent,
                if d.primary { " primary" } else { "" }
            )
        })
        .collect();
    lines.push(format!(
        "Windows build {}; {} ({} logical CPUs){}; power: {}; displays: {}",
        journal.machine.windows_build,
        journal.machine.cpu,
        journal.machine.logical_cpus,
        ram_text(&journal.machine).map_or(String::new(), |ram| format!("; {ram}")),
        journal.machine.power,
        if displays.is_empty() {
            "unknown".to_string()
        } else {
            displays.join(", ")
        },
    ));
    lines.push(format!("Theme: {}", journal.context.theme));
    if journal.recipe >= 2 {
        lines.push(format!(
            "Budgets scaled to: {}",
            Load::of(&journal.context).describe()
        ));
    }
    if let Some(previous) = previous {
        lines.push(format!(
            "Compared with: gloof {} ({})",
            previous.gloof.version, previous.started_utc
        ));
        if previous.recipe != journal.recipe {
            lines.push(format!(
                "Note: the previous run followed recipe v{}, phases may not be comparable.",
                previous.recipe
            ));
        }
    }

    for record in &journal.phases {
        lines.push(String::new());
        let title = phase_by_id(&record.id).map_or("", |phase| phase.title);
        let mut head = format!("== {} ({})", record.id, seconds(record.duration_ms));
        if !title.is_empty() {
            head.push_str(&format!(" - {title}"));
        }
        head.push_str(" ==");
        lines.push(head);

        let earlier = previous.and_then(|p| p.phases.iter().find(|r| r.id == record.id));
        let compare = earlier.is_some_and(|r| !r.processes.is_empty());
        if let Some(ready) = record.ready_ms {
            lines.push(format!("Ready after {ready} ms"));
        }
        if !record.processes.is_empty() {
            let mut rows = Vec::new();
            let mut header = vec!["process".to_string(), "CPU ms/s".to_string()];
            if compare {
                header.push("d CPU".into());
            }
            header.push("wake-ups/s".into());
            if compare {
                header.push("d wake-ups".into());
            }
            header.extend(["WS MB", "private MB", "GDI", "USER"].map(String::from));
            rows.push(header);
            for process in &record.processes {
                let old = earlier
                    .and_then(|r| first_of(&r.processes, process.role))
                    .filter(|old| !old.restarted && !process.restarted);
                let mut row = vec![process.role.label().to_string()];
                row.push(if process.restarted {
                    "-".into()
                } else {
                    format!("{:.1}", process.cpu_ms_per_s)
                });
                if compare {
                    row.push(old.map_or("-".into(), |o| {
                        signed_rate(process.cpu_ms_per_s - o.cpu_ms_per_s)
                    }));
                }
                row.push(if process.restarted {
                    "-".into()
                } else {
                    format!("{:.1}", process.wakeups_per_s)
                });
                if compare {
                    row.push(old.map_or("-".into(), |o| {
                        signed_rate(process.wakeups_per_s - o.wakeups_per_s)
                    }));
                }
                row.push(format!("{:.0}", process.working_set_mb));
                row.push(format!("{:.0}", process.private_mb));
                row.push(process.gdi.to_string());
                row.push(process.user.to_string());
                rows.push(row);
            }
            lines.extend(table(&rows));
            for process in record.processes.iter().filter(|p| p.restarted) {
                lines.push(format!(
                    "{} restarted during the phase: no rates.",
                    process.role.label()
                ));
            }
            if let Some(line) = task_manager_line(record, journal.machine.logical_cpus) {
                lines.push(format!("Task Manager: {line}"));
            }
        }

        let failed: Vec<&Verdict> = record.verdicts.iter().filter(|v| !v.ok).collect();
        for verdict in &failed {
            lines.push(format!(
                "over budget: {} {} > {}",
                verdict_subject(verdict),
                format_metric(verdict.metric, verdict.value),
                format_metric(verdict.metric, verdict.max),
            ));
        }
        if failed.is_empty() && !record.verdicts.is_empty() {
            lines.push("budgets: all within".to_string());
        }
        if record.perturbed {
            lines.push("perturbed: something disturbed this phase, the figures may be off".into());
        }
        if record.cancelled {
            lines.push("cancelled: the phase was cut short".into());
        }
        if record.skipped {
            lines.push("skipped: the phase did not run on this machine".into());
        }

        for role in [Role::Core, Role::Host] {
            let Some(process) = first_of(&record.processes, role) else {
                continue;
            };
            if process.threads.is_empty() {
                continue;
            }
            lines.push(format!(
                "{} busiest threads (wake-ups/s, CPU ms/s):",
                role.label()
            ));
            for thread in process.threads.iter().take(SUMMARY_THREADS) {
                lines.push(format!(
                    "  {:>8.1}  {:>6.1}  {} (tid {})",
                    thread.wakeups_per_s,
                    thread.cpu_ms_per_s,
                    thread.name.as_deref().unwrap_or("unnamed"),
                    thread.tid,
                ));
            }
        }
    }
    lines.push(String::new());
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECS_10: Duration = Duration::from_secs(10);

    fn thread(tid: u32, name: Option<&str>, cpu_100ns: u64, switches: u64) -> RawThread {
        RawThread {
            tid,
            name: name.map(String::from),
            cpu_100ns,
            context_switches: switches,
        }
    }

    fn process(
        role: Role,
        pid: u32,
        cpu: u64,
        switches: u64,
        threads: Vec<RawThread>,
    ) -> RawProcess {
        RawProcess {
            role,
            pid,
            cpu_100ns: cpu,
            context_switches: switches,
            working_set: 50 * 1_048_576,
            private_bytes: 30 * 1_048_576 + 524_288,
            private_working_set: 20 * 1_048_576 + 262_144,
            gdi: 12,
            user: 7,
            threads,
        }
    }

    #[test]
    fn exe_names_and_phase_table() {
        assert_eq!(Role::Core.exe_name(), "gloof-core.exe");
        assert_eq!(Role::Host.exe_name(), "gloof-gpui-host.exe");
        assert_eq!(Role::Settings.exe_name(), "gloof-settings.exe");
        let ids: Vec<_> = PHASES_V1.iter().map(|p| p.id).collect();
        assert_eq!(
            ids,
            [
                "rest-far",
                "rest-near",
                "fullscreen",
                "restart",
                "rest-after-restart",
                "settings-memory"
            ]
        );
        let secs: Vec<_> = PHASES_V1.iter().map(|p| p.duration.as_secs()).collect();
        assert_eq!(secs, [30, 10, 20, 30, 15, 5]);
        assert_eq!(phase_by_id("fullscreen").unwrap().budgets.len(), 2);
        assert!(phase_by_id("nope").is_none());
        assert_eq!(phase_by_id("rest-after-restart").unwrap().budgets.len(), 4);
    }

    #[test]
    fn footprint_rates_and_memory() {
        let before = process(Role::Host, 100, 1_000_000, 500, vec![]);
        let after = process(Role::Host, 100, 4_100_000, 2_500, vec![]);
        let f = footprint(Role::Host, &before, &after, SECS_10);
        assert!(!f.restarted);
        // 3_100_000 units of 100 ns = 310 ms over 10 s.
        assert_eq!(f.cpu_ms_per_s, 31.0);
        assert_eq!(f.wakeups_per_s, 200.0);
        assert_eq!(f.working_set_mb, 50.0);
        assert_eq!(f.private_mb, 30.5);
        assert_eq!(f.private_ws_mb, 20.25);
        assert_eq!((f.gdi, f.user, f.pid), (12, 7, 100));
    }

    #[test]
    fn footprint_saturates_and_survives_zero_elapsed() {
        let before = process(Role::Core, 1, 900, 900, vec![]);
        let after = process(Role::Core, 1, 100, 100, vec![]);
        let f = footprint(Role::Core, &before, &after, SECS_10);
        assert_eq!((f.cpu_ms_per_s, f.wakeups_per_s), (0.0, 0.0));
        let g = footprint(Role::Core, &after, &before, Duration::ZERO);
        assert_eq!((g.cpu_ms_per_s, g.wakeups_per_s), (0.0, 0.0));
    }

    #[test]
    fn footprint_flags_a_restart_instead_of_inventing_rates() {
        let before = process(
            Role::Host,
            100,
            9_000_000,
            9_000,
            vec![thread(1, None, 1, 1)],
        );
        let after = process(Role::Host, 200, 10, 10, vec![thread(1, None, 1, 1)]);
        let f = footprint(Role::Host, &before, &after, SECS_10);
        assert!(f.restarted);
        assert_eq!(f.pid, 200);
        assert_eq!((f.cpu_ms_per_s, f.wakeups_per_s), (0.0, 0.0));
        assert!(f.threads.is_empty());
        assert_eq!(f.working_set_mb, 50.0);
    }

    #[test]
    fn footprint_threads_appearing_ordering_and_top_eight() {
        let before = process(
            Role::Host,
            1,
            0,
            0,
            vec![
                thread(1, Some("render"), 0, 100),
                thread(2, None, 0, 100),
                thread(3, Some("gone"), 0, 5),
            ],
        );
        let mut after_threads = vec![
            thread(1, Some("render"), 20_000_000, 1_100),
            thread(2, Some("late-name"), 0, 100),
            // Appeared during the phase: counts from zero.
            thread(50, Some("born"), 1_000_000, 300),
        ];
        // Eight quiet extra threads: only the top 8 stay.
        for tid in 100..108 {
            after_threads.push(thread(tid, None, 0, u64::from(tid - 100)));
        }
        let after = process(Role::Host, 1, 0, 0, after_threads);
        let f = footprint(Role::Host, &before, &after, SECS_10);
        // The process rate sums its threads' changes: 1 000 + 0 + 300 (born) + 28 (the quiet
        // ones), the ended thread left out, over 10 s.
        assert_eq!(f.wakeups_per_s, 132.8);
        assert_eq!(f.threads.len(), TOP_THREADS);
        assert_eq!(f.threads[0].tid, 1);
        assert_eq!(f.threads[0].wakeups_per_s, 100.0);
        assert_eq!(f.threads[0].cpu_ms_per_s, 200.0);
        assert_eq!(f.threads[0].name.as_deref(), Some("render"));
        assert_eq!(f.threads[1].tid, 50);
        assert_eq!(f.threads[1].wakeups_per_s, 30.0);
        assert_eq!(f.threads[1].cpu_ms_per_s, 10.0);
        // The name read later wins over a missing one earlier.
        assert!(f.threads.iter().all(|t| t.tid != 3));
        // Descending wake-ups, ties by cpu then tid.
        let rates: Vec<f64> = f.threads.iter().map(|t| t.wakeups_per_s).collect();
        assert!(rates.windows(2).all(|w| w[0] >= w[1]), "{rates:?}");
        assert_eq!(f.threads[2].tid, 107);
    }

    #[test]
    fn footprint_wakeups_survive_a_thread_that_ends_during_the_phase() {
        // The busy thread 2 ends: the live total falls from 10 500 to 700, the rate is not zero.
        let before = process(
            Role::Settings,
            1,
            0,
            10_500,
            vec![thread(1, None, 0, 500), thread(2, None, 0, 10_000)],
        );
        let after = process(Role::Settings, 1, 0, 700, vec![thread(1, None, 0, 700)]);
        let f = footprint(Role::Settings, &before, &after, SECS_10);
        assert_eq!(f.wakeups_per_s, 20.0);
    }

    #[test]
    fn footprint_thread_keeps_the_name_of_the_first_sample() {
        let before = process(Role::Core, 1, 0, 0, vec![thread(9, Some("ipc"), 0, 0)]);
        let after = process(Role::Core, 1, 0, 0, vec![thread(9, None, 0, 10)]);
        let f = footprint(Role::Core, &before, &after, SECS_10);
        assert_eq!(f.threads[0].name.as_deref(), Some("ipc"));
    }

    fn fp(role: Role, cpu: f64, wake: f64) -> ProcessFootprint {
        ProcessFootprint {
            role,
            pid: 1,
            restarted: false,
            cpu_ms_per_s: cpu,
            wakeups_per_s: wake,
            working_set_mb: 80.0,
            private_mb: 260.0,
            private_ws_mb: 40.0,
            gdi: 10,
            user: 5,
            threads: vec![],
        }
    }

    #[test]
    fn verdicts_check_budgets_per_role() {
        let rest = phase_by_id("rest-far").unwrap();
        let load = Load::of(&laptop());
        let v = verdicts(
            rest,
            &load,
            &[fp(Role::Core, 3.0, 45.0), fp(Role::Host, 5.0, 412.0)],
            None,
        );
        assert_eq!(v.len(), 4);
        let host_wake = v
            .iter()
            .find(|v| v.role == Some(Role::Host) && v.metric == Metric::WakeupsPerSec)
            .unwrap();
        assert_eq!(
            (host_wake.value, host_wake.max, host_wake.ok),
            (412.0, 80.0, false)
        );
        assert_eq!(v.iter().filter(|v| !v.ok).count(), 1);
        // Only the Host is running: the Core budgets produce nothing.
        assert_eq!(
            verdicts(rest, &load, &[fp(Role::Host, 1.0, 1.0)], None).len(),
            2
        );
    }

    #[test]
    fn the_rest_budgets_grow_with_what_the_shell_shows() {
        let load = Load::of(&laptop());
        assert_eq!(
            load,
            Load {
                surfaces: 2,
                live_surfaces: 1,
                modules: 12,
                live_modules: 4,
                gloofy: Some(GloofyPace::Lively),
            }
        );
        let bound = |id: &str, role: Role, metric: Metric, load: &Load| {
            phase_by_id(id)
                .unwrap()
                .budgets
                .iter()
                .find(|b| b.role == Some(role) && b.metric == metric)
                .unwrap()
                .max_for(load)
        };
        let cpu = Metric::CpuMsPerSec;
        let wake = Metric::WakeupsPerSec;
        // The laptop.
        assert_eq!(bound("rest-far", Role::Host, cpu, &load), 15.0);
        assert_eq!(bound("rest-far", Role::Host, wake, &load), 80.0);
        assert_eq!(bound("rest-far", Role::Core, cpu, &load), 14.0);
        assert_eq!(bound("rest-far", Role::Core, wake, &load), 180.0);
        assert_eq!(bound("rest-near", Role::Host, cpu, &load), 22.0);
        assert_eq!(bound("rest-after-restart", Role::Host, cpu, &load), 15.0);
        // Behind a full screen nothing is drawn: the bound does not move.
        assert_eq!(bound("fullscreen", Role::Host, cpu, &load), 8.0);
        // A calmer Gloofy, and an empty shell.
        let calm = Load {
            gloofy: Some(GloofyPace::Calm),
            ..load
        };
        assert_eq!(bound("rest-far", Role::Host, cpu, &calm), 12.0);
        let empty = Load::default();
        assert_eq!(bound("rest-far", Role::Host, cpu, &empty), 3.0);
        assert_eq!(bound("rest-far", Role::Host, wake, &empty), 30.0);
        assert_eq!(
            load.describe(),
            "2 surfaces (1 redrawn every second), 12 modules (4 sampled every second), Gloofy lively"
        );
    }

    #[test]
    fn verdicts_for_ready_time_and_settings_memory() {
        let restart = phase_by_id("restart").unwrap();
        let ok = verdicts(restart, &Load::default(), &[], Some(2400));
        assert_eq!(ok.len(), 1);
        assert!(ok[0].ok && ok[0].role.is_none() && ok[0].value == 2400.0);
        assert!(!verdicts(restart, &Load::default(), &[], Some(3001))[0].ok);
        let timeout = &verdicts(restart, &Load::default(), &[], None)[0];
        assert!(!timeout.ok);
        assert_eq!(timeout.value, 30_000.0);

        let memory = phase_by_id("settings-memory").unwrap();
        let v = verdicts(
            memory,
            &Load::default(),
            &[fp(Role::Settings, 0.0, 0.0)],
            None,
        );
        assert_eq!(v[0].metric, Metric::PrivateMb);
        assert!(!v[0].ok, "260 MB > 150 MB");
    }

    #[test]
    fn verdicts_skip_rates_of_a_restarted_process() {
        let mut host = fp(Role::Host, 0.0, 0.0);
        host.restarted = true;
        let rest = phase_by_id("rest-far").unwrap();
        assert!(verdicts(rest, &Load::default(), &[host], None).is_empty());
    }

    #[test]
    fn file_stem_is_version_and_minute() {
        assert_eq!(
            file_stem("0.9.0-beta.3", "20261028-1432"),
            "perf-0.9.0-beta.3-20261028-1432"
        );
        assert_eq!(
            file_stem("0.9.0+abc", "2026-10-28T14:32:05Z"),
            "perf-0.9.0-abc-20261028-1432"
        );
    }

    #[test]
    fn previous_journal_is_the_latest_before_current() {
        let names = [
            "perf-0.9.0-beta.2-20261020-0900.json",
            "perf-0.9.0-beta.3-20261026-1000.json",
            "perf-0.9.0-beta.3-20261028-1432.json",
            "perf-0.9.0-beta.3-20261029-0800.json",
            "perf-0.9.0-beta.3-20261026-1000.txt",
            "notes.json",
        ];
        let previous = previous_journal_name(
            names.iter().copied(),
            "perf-0.9.0-beta.3-20261028-1432.json",
        );
        assert_eq!(previous, Some("perf-0.9.0-beta.3-20261026-1000.json"));
        // Without the extension, and across a version whose text sorts the other way.
        let across = previous_journal_name(
            [
                "perf-0.10.0-20261101-1200.json",
                "perf-0.9.0-20261201-1200.json",
            ]
            .into_iter(),
            "perf-0.11.0-20261115-0000",
        );
        assert_eq!(across, Some("perf-0.10.0-20261101-1200.json"));
        assert_eq!(
            previous_journal_name(
                names.iter().copied(),
                "perf-0.9.0-beta.2-20261020-0900.json"
            ),
            None
        );
        assert_eq!(
            previous_journal_name(names.iter().copied(), "whatever.json"),
            None
        );
    }

    #[test]
    fn latest_journal_is_the_newest_by_timestamp() {
        let names = [
            "perf-0.9.0-beta.3-20261028-1432.json",
            "perf-0.9.0-beta.2-20261029-0800.json",
            "perf-0.9.0-beta.3-20261029-0800.txt",
            "notes.json",
        ];
        assert_eq!(
            latest_journal_name(names.iter().copied()),
            Some("perf-0.9.0-beta.2-20261029-0800.json")
        );
        assert_eq!(latest_journal_name(["notes.json"].into_iter()), None);
    }

    /// A Dock of two Modules, none of them live.
    fn context() -> ContextInfo {
        ContextInfo {
            theme: "Aero".into(),
            surfaces: vec![SurfaceInfo {
                name: "main".into(),
                kind: "dock".into(),
                modules: vec!["clock".into(), "tasks".into()],
                gloofy: None,
            }],
        }
    }

    /// The test laptop's shell: a Bar of eleven Modules with a lively Gloofy, and a Dock.
    fn laptop() -> ContextInfo {
        let bar = [
            "system_menu",
            "brand",
            "media",
            "datetime",
            "systray",
            "cpu",
            "ram",
            "net",
            "bat",
            "vol",
            "notifications",
        ];
        ContextInfo {
            theme: "Daylight".into(),
            surfaces: vec![
                SurfaceInfo {
                    name: "bar".into(),
                    kind: "bar".into(),
                    modules: bar.map(String::from).to_vec(),
                    gloofy: Some(GloofyPace::Lively),
                },
                SurfaceInfo {
                    name: "dock".into(),
                    kind: "dock".into(),
                    modules: vec!["applications".into()],
                    gloofy: None,
                },
            ],
        }
    }

    fn journal(host_cpu: f64, host_wake: f64) -> Journal {
        let mut host = fp(Role::Host, host_cpu, host_wake);
        host.threads = vec![
            ThreadFootprint {
                tid: 4242,
                name: Some("gpui-render".into()),
                cpu_ms_per_s: 6.5,
                wakeups_per_s: 180.0,
            },
            ThreadFootprint {
                tid: 77,
                name: None,
                cpu_ms_per_s: 0.2,
                wakeups_per_s: 12.0,
            },
        ];
        let processes = vec![fp(Role::Core, 3.0, 45.0), host];
        let rest = phase_by_id("rest-far").unwrap();
        Journal {
            recipe: RECIPE_VERSION,
            started_utc: "2026-10-28T14:32:05Z".into(),
            gloof: GloofInfo {
                version: "0.9.0-beta.3".into(),
                channel: "beta".into(),
                installation: "installed".into(),
                commit: Some("ffd28729".into()),
            },
            machine: MachineInfo {
                windows_build: "26100".into(),
                cpu: "Test CPU".into(),
                logical_cpus: 8,
                power: "ac".into(),
                ram_total_mb: Some(16_384),
                ram_available_mb: Some(9_421),
                displays: vec![
                    DisplayInfo {
                        width: 2560,
                        height: 1440,
                        scale_percent: 150,
                        primary: true,
                    },
                    DisplayInfo {
                        width: 1920,
                        height: 1080,
                        scale_percent: 100,
                        primary: false,
                    },
                ],
            },
            context: context(),
            phases: vec![
                PhaseRecord {
                    id: "rest-far".into(),
                    duration_ms: 30_000,
                    perturbed: true,
                    cancelled: false,
                    skipped: false,
                    ready_ms: None,
                    verdicts: verdicts(rest, &Load::of(&context()), &processes, None),
                    processes,
                },
                PhaseRecord {
                    id: "restart".into(),
                    duration_ms: 2_400,
                    perturbed: false,
                    cancelled: true,
                    skipped: false,
                    ready_ms: Some(2_400),
                    processes: vec![],
                    verdicts: verdicts(
                        phase_by_id("restart").unwrap(),
                        &Load::default(),
                        &[],
                        Some(2_400),
                    ),
                },
            ],
        }
    }

    #[test]
    fn journal_round_trips_through_json_with_stable_names() {
        let original = journal(20.0, 412.0);
        let text = serde_json::to_string_pretty(&original).unwrap();
        let back: Journal = serde_json::from_str(&text).unwrap();
        assert_eq!(back, original);
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["recipe"], 2);
        assert_eq!(value["gloof"]["channel"], "beta");
        assert_eq!(value["machine"]["displays"][0]["scale_percent"], 150);
        let phase = &value["phases"][0];
        assert_eq!(phase["processes"][1]["role"], "host");
        assert_eq!(phase["processes"][1]["wakeups_per_s"], 412.0);
        assert_eq!(phase["verdicts"][0]["metric"], "cpu_ms_per_sec");
        assert_eq!(
            value["phases"][1]["verdicts"][0]["role"],
            serde_json::Value::Null
        );
        assert_eq!(value["phases"][1]["ready_ms"], 2400);
    }

    #[test]
    fn journal_without_optional_fields_still_reads() {
        let mut value = serde_json::to_value(journal(1.0, 1.0)).unwrap();
        value["gloof"].as_object_mut().unwrap().remove("commit");
        value["phases"][1]
            .as_object_mut()
            .unwrap()
            .remove("ready_ms");
        // Written by an older version: no private working set, no RAM of the machine.
        value["phases"][0]["processes"][0]
            .as_object_mut()
            .unwrap()
            .remove("private_ws_mb");
        let machine = value["machine"].as_object_mut().unwrap();
        machine.remove("ram_total_mb");
        machine.remove("ram_available_mb");
        let back: Journal = serde_json::from_value(value).unwrap();
        assert_eq!(back.gloof.commit, None);
        assert_eq!(back.phases[1].ready_ms, None);
        assert_eq!(back.phases[0].processes[0].private_ws_mb, 0.0);
        assert_eq!(back.machine.ram_total_mb, None);
        assert_eq!(task_manager_line(&back.phases[0], 8), None);
    }

    #[test]
    fn task_manager_line_sums_the_processes_as_gloof() {
        let mut record = PhaseRecord {
            id: "rest-far".into(),
            duration_ms: 30_000,
            perturbed: false,
            cancelled: false,
            skipped: false,
            ready_ms: None,
            processes: vec![fp(Role::Core, 4.0, 100.0), fp(Role::Host, 12.0, 10.0)],
            verdicts: vec![],
        };
        assert_eq!(
            task_manager_line(&record, 8).as_deref(),
            Some(
                "gloof 0.20 % CPU, 80 MB memory (Core 0.05 % CPU, 40 MB memory; Host 0.15 % CPU, 40 MB memory)"
            )
        );
        assert_eq!(cpu_percent(12.0, 0), 0.0);
        record.processes.truncate(1);
        assert_eq!(
            task_manager_line(&record, 8).as_deref(),
            Some("Core 0.05 % CPU, 40 MB memory")
        );
        record.processes[0].restarted = true;
        assert_eq!(task_manager_line(&record, 8), None);
    }

    #[test]
    fn summary_without_previous_has_the_key_lines() {
        let text = summary_text(&journal(20.0, 412.0), None);
        assert!(
            text.contains("gloof 0.9.0-beta.3 (beta, installed, ffd28729)"),
            "{text}"
        );
        assert!(text.contains("2026-10-28 14:32:05 UTC"), "{text}");
        assert!(
            text.contains("2560x1440 @150% primary, 1920x1080 @100%"),
            "{text}"
        );
        assert!(text.contains("Theme: Aero"), "{text}");
        assert!(
            text.contains("Budgets scaled to: 1 surfaces (0 redrawn every second), 2 modules"),
            "{text}"
        );
        assert!(
            text.contains("; 16 GB RAM (9.2 GB free); power: ac"),
            "{text}"
        );
        assert!(text.contains("Task Manager: gloof "), "{text}");
        assert!(text.contains(", 80 MB memory (Core "), "{text}");
        assert!(
            text.contains("== rest-far (30.0 s) - Rest, pointer far away =="),
            "{text}"
        );
        assert!(
            text.contains("process | CPU ms/s | wake-ups/s | WS MB | private MB | GDI | USER"),
            "{text}"
        );
        assert!(
            text.contains("over budget: Host wake-ups/s 412.0 > 45.0"),
            "{text}"
        );
        assert!(text.contains("perturbed:"), "{text}");
        assert!(text.contains("cancelled:"), "{text}");
        assert!(text.contains("Ready after 2400 ms"), "{text}");
        assert!(text.contains("gpui-render (tid 4242)"), "{text}");
        assert!(text.contains("unnamed (tid 77)"), "{text}");
        assert!(!text.contains("d CPU"), "{text}");
        // Settings is not in the thread lists, and the Core has no thread recorded.
        assert!(text.contains("Host busiest threads"), "{text}");
        assert!(!text.contains("Core busiest threads"), "{text}");
    }

    #[test]
    fn summary_with_previous_adds_deltas() {
        let current = journal(24.0, 412.0);
        let before = journal(20.9, 452.0);
        let text = summary_text(&current, Some(&before));
        assert!(text.contains("d CPU"), "{text}");
        assert!(text.contains("d wake-ups"), "{text}");
        let host = text.lines().find(|l| l.starts_with("Host ")).unwrap();
        assert!(host.contains("+3.1"), "{host}");
        assert!(host.contains("-40.0"), "{host}");
        let core = text.lines().find(|l| l.starts_with("Core ")).unwrap();
        assert!(core.contains("+0.0"), "{core}");
        assert!(text.contains("Compared with: gloof 0.9.0-beta.3"), "{text}");
    }

    #[test]
    fn summary_marks_a_restarted_process_and_a_clean_phase() {
        let mut j = journal(1.0, 1.0);
        j.phases[0].processes[1].restarted = true;
        j.phases[0].perturbed = false;
        j.phases[0].verdicts = verdicts(
            phase_by_id("rest-far").unwrap(),
            &Load::of(&j.context),
            &j.phases[0].processes,
            None,
        );
        let text = summary_text(&j, None);
        assert!(text.contains("Host restarted during the phase"), "{text}");
        assert!(!text.contains("over budget"), "{text}");
        assert!(text.contains("budgets: all within"), "{text}");
        assert!(!text.contains("perturbed:"), "{text}");
    }

    #[test]
    fn summary_says_a_phase_was_skipped() {
        let mut j = journal(1.0, 1.0);
        j.phases.push(PhaseRecord {
            id: "rest-near".into(),
            duration_ms: 0,
            perturbed: false,
            cancelled: false,
            skipped: true,
            ready_ms: None,
            processes: vec![],
            verdicts: vec![],
        });
        let text = summary_text(&j, None);
        assert!(text.contains("== rest-near (0.0 s)"), "{text}");
        assert!(text.contains("skipped: the phase did not run"), "{text}");
        // A journal written before the field existed reads as not skipped.
        let mut value = serde_json::to_value(&j).unwrap();
        value["phases"][2]
            .as_object_mut()
            .unwrap()
            .remove("skipped");
        let back: Journal = serde_json::from_value(value).unwrap();
        assert!(!back.phases[2].skipped);
    }

    #[test]
    fn summary_notes_another_recipe_version() {
        let mut old = journal(1.0, 1.0);
        old.recipe = 0;
        let text = summary_text(&journal(1.0, 1.0), Some(&old));
        assert!(text.contains("recipe v0"), "{text}");
    }
}
