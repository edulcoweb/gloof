//! What the result card says, as plain values: the line under the "Performance recipe"
//! row, the header, the badge, the table of figures with its deltas and its over-budget cells, and
//! the busiest threads. `view` only paints these.

use loof_settings_model::perf_recipe::{
    Journal, Metric, PhaseRecord, Role, cpu_percent, phase_by_id,
};
use loof_settings_model::update::when_text;

use super::probe::parse_utc_ms;

/// The state dot and the badge: never the brand colour, which is for gestures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Ok,
    Warn,
}

/// How many Thread names the "most wake-ups" line gives per process.
const BUSIEST: usize = 3;

/// The number of budgets the run is over, in all its phases.
pub fn over_budget(journal: &Journal) -> usize {
    journal
        .phases
        .iter()
        .flat_map(|phase| &phase.verdicts)
        .filter(|verdict| !verdict.ok)
        .count()
}

/// The badge: "2 over budget" or "All within budget".
pub fn badge(journal: &Journal) -> (Tone, String) {
    match over_budget(journal) {
        0 => (Tone::Ok, "All within budget".to_owned()),
        count => (Tone::Warn, format!("{count} over budget")),
    }
}

/// When a run started, in the words of the rest of Settings, with "today" before a clock time:
/// "today 14:32", "26 Oct, 09:14", "just now".
pub fn when_label(started_utc: &str, now_ms: u64, utc_offset_secs: i64) -> String {
    let Some(at) = parse_utc_ms(started_utc) else {
        return started_utc.to_owned();
    };
    let text = when_text(at, now_ms, utc_offset_secs);
    let clock_only = text.len() == 5 && text.as_bytes()[2] == b':';
    if clock_only {
        format!("today {text}")
    } else {
        text
    }
}

/// "Last run: today 14:32 · 0.1.0-beta.3 · 2 over budget", under the label of the row.
pub fn last_run_line(journal: &Journal, now_ms: u64, utc_offset_secs: i64) -> (Tone, String) {
    let (tone, summary) = badge(journal);
    let summary = if tone == Tone::Ok {
        "all within budget".to_owned()
    } else {
        summary
    };
    (
        tone,
        format!(
            "Last run: {} \u{b7} {} \u{b7} {summary}",
            when_label(&journal.started_utc, now_ms, utc_offset_secs),
            journal.gloof.version,
        ),
    )
}

/// "2 screens (150 %, 100 %)".
fn screens(journal: &Journal) -> Option<String> {
    let displays = &journal.machine.displays;
    if displays.is_empty() {
        return None;
    }
    let scales: Vec<String> = displays
        .iter()
        .map(|display| format!("{} %", display.scale_percent))
        .collect();
    Some(format!(
        "{} screen{} ({})",
        displays.len(),
        if displays.len() == 1 { "" } else { "s" },
        scales.join(", ")
    ))
}

/// The head of the card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    /// "Result · today 14:32 · 0.1.0-beta.3 (beta)"
    pub title: String,
    /// "Daylight · 2 screens (150 %, 100 %) · on battery · compared with the run of 0.1.0-beta.2, 26 Oct, 09:14"
    pub subtitle: String,
}

pub fn header(
    journal: &Journal,
    previous: Option<&Journal>,
    now_ms: u64,
    utc_offset_secs: i64,
) -> Header {
    let when = |journal: &Journal| when_label(&journal.started_utc, now_ms, utc_offset_secs);
    let title = format!(
        "Result \u{b7} {} \u{b7} {} ({})",
        when(journal),
        journal.gloof.version,
        journal.gloof.channel
    );
    let mut parts: Vec<String> = Vec::new();
    if !journal.context.theme.is_empty() {
        parts.push(journal.context.theme.clone());
    }
    parts.extend(screens(journal));
    match journal.machine.power.as_str() {
        "battery" => parts.push("on battery".to_owned()),
        "ac" => parts.push("on AC power".to_owned()),
        _ => {}
    }
    if journal.phases.iter().any(|phase| phase.cancelled) {
        parts.push("stopped before the end".to_owned());
    }
    if let Some(previous) = previous {
        // "today 09:14" reads oddly after "compared with the run of 0.1.0-beta.2,".
        let at = when_label(&previous.started_utc, now_ms, utc_offset_secs);
        let at = at.strip_prefix("today ").unwrap_or(&at);
        parts.push(format!(
            "compared with the run of {}, {at}",
            previous.gloof.version
        ));
    }
    Header {
        title,
        subtitle: parts.join(" \u{b7} "),
    }
}

// ---------------------------------------------------------------------------------------------
// The table
// ---------------------------------------------------------------------------------------------

/// The columns after the step and the process.
pub const COLUMNS: [&str; 6] = [
    "CPU ms/s",
    "Wake-ups/s",
    "Working set MB",
    "Private MB",
    "GDI",
    "USER",
];

/// A figure with its delta against the previous run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    pub text: String,
    /// "−4.5": the signed change, only for the two rates and only when there is a previous run.
    pub delta: Option<String>,
    /// The figure is over its budget.
    pub over: bool,
}

/// What a row of the table holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    /// The six figures of a process.
    Figures(Vec<Cell>),
    /// A single statement across the figures' columns ("4 720 ms", "skipped").
    Statement { text: String, over: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// The step's name, on the first row of the step only.
    pub step: Option<String>,
    /// "perturbed" or "stopped", beside the step's name.
    pub note: Option<&'static str>,
    /// "core", "host", "settings", "ready in", or empty.
    pub process: String,
    pub body: Body,
}

/// A figure with the thousands spaced, as the mockup writes the restart ("4 720 ms").
fn spaced(value: u64) -> String {
    let digits = value.to_string();
    let mut grouped = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push('\u{a0}');
        }
        grouped.push(digit);
    }
    grouped
}

/// `+3.1` and `−4.5` (a true minus sign); a change too small to show is not shown.
fn signed(delta: f64, decimals: usize) -> Option<String> {
    let scale = 10_f64.powi(decimals as i32);
    let rounded = (delta * scale).round() / scale;
    if rounded == 0. {
        return None;
    }
    let sign = if rounded < 0. { '\u{2212}' } else { '+' };
    Some(format!("{sign}{:.decimals$}", rounded.abs()))
}

fn over_of(record: &PhaseRecord, role: Role, metric: Metric) -> bool {
    record
        .verdicts
        .iter()
        .any(|verdict| verdict.role == Some(role) && verdict.metric == metric && !verdict.ok)
}

fn figures(record: &PhaseRecord, earlier: Option<&PhaseRecord>) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    for process in &record.processes {
        let old = earlier
            .and_then(|earlier| earlier.processes.iter().find(|p| p.role == process.role))
            .filter(|old| !old.restarted && !process.restarted);
        let over = |metric| over_of(record, process.role, metric);
        // A process that restarted during the phase has no rates to show.
        let rate = |value: f64, delta: Option<f64>, decimals: usize, metric| Cell {
            text: if process.restarted {
                "\u{2013}".to_owned()
            } else {
                format!("{value:.decimals$}")
            },
            delta: delta.and_then(|delta| signed(delta, decimals)),
            over: over(metric),
        };
        let size = |value: f64, metric| Cell {
            text: format!("{value:.0}"),
            delta: None,
            over: over(metric),
        };
        let count = |value: u32, metric| Cell {
            text: value.to_string(),
            delta: None,
            over: over(metric),
        };
        rows.push(Row {
            step: None,
            note: None,
            process: process.role.label().to_lowercase(),
            body: Body::Figures(vec![
                rate(
                    process.cpu_ms_per_s,
                    old.map(|old| process.cpu_ms_per_s - old.cpu_ms_per_s),
                    1,
                    Metric::CpuMsPerSec,
                ),
                rate(
                    process.wakeups_per_s,
                    old.map(|old| process.wakeups_per_s - old.wakeups_per_s),
                    0,
                    Metric::WakeupsPerSec,
                ),
                size(process.working_set_mb, Metric::WorkingSetMb),
                size(process.private_mb, Metric::PrivateMb),
                count(process.gdi, Metric::GdiHandles),
                count(process.user, Metric::UserHandles),
            ]),
        });
    }
    rows
}

/// The rows of the table: a group per phase, one row per measured process, the ready time for the
/// restart, a statement for a phase that was skipped.
pub fn rows(journal: &Journal, previous: Option<&Journal>) -> Vec<Row> {
    let mut all: Vec<Row> = Vec::new();
    for record in &journal.phases {
        let title =
            phase_by_id(&record.id).map_or_else(|| record.id.clone(), |p| p.title.to_owned());
        let earlier = previous.and_then(|p| p.phases.iter().find(|r| r.id == record.id));
        let mut group: Vec<Row> = if record.skipped {
            vec![Row {
                step: None,
                note: None,
                process: String::new(),
                body: Body::Statement {
                    text: "skipped".to_owned(),
                    over: false,
                },
            }]
        } else if record.processes.is_empty() {
            // The restart (or a phase cut before any figure): its ready time, or its absence.
            let ready_budget_failed = record
                .verdicts
                .iter()
                .any(|verdict| verdict.metric == Metric::ReadyMs && !verdict.ok);
            let text = match record.ready_ms {
                Some(ms) => format!("{} ms", spaced(ms)),
                None if record.cancelled => "stopped".to_owned(),
                None => "did not get ready in time".to_owned(),
            };
            vec![Row {
                step: None,
                note: None,
                process: if record.ready_ms.is_some() || !record.cancelled {
                    "ready in".to_owned()
                } else {
                    String::new()
                },
                body: Body::Statement {
                    text,
                    over: ready_budget_failed,
                },
            }]
        } else {
            figures(record, earlier)
        };
        if let Some(first) = group.first_mut() {
            first.step = Some(title);
            first.note = if record.cancelled {
                Some("stopped")
            } else if record.perturbed {
                Some("perturbed")
            } else {
                None
            };
        }
        all.extend(group);
    }
    all
}

/// "Most wake-ups at rest": the busiest threads of the Host, then of the Core, in the first
/// phase. Each entry is `(process, ["cursor-tracking 20/s", …])`.
pub fn busiest_at_rest(journal: &Journal) -> Vec<(String, Vec<String>)> {
    let Some(rest) = journal.phases.iter().find(|phase| phase.id == "rest-far") else {
        return Vec::new();
    };
    [Role::Host, Role::Core]
        .into_iter()
        .filter_map(|role| {
            let process = rest.processes.iter().find(|p| p.role == role)?;
            let threads: Vec<String> = process
                .threads
                .iter()
                .take(BUSIEST)
                .map(|thread| {
                    format!(
                        "{} {:.0}/s",
                        thread.name.as_deref().unwrap_or("unnamed"),
                        thread.wakeups_per_s
                    )
                })
                .collect();
            (!threads.is_empty()).then(|| (role.label().to_lowercase(), threads))
        })
        .collect()
}

/// "Task Manager at rest": what the Task Manager shows for gloof in the first phase, the
/// figures to quote in public. The processes summed as "gloof", then each of them; `None` for a
/// journal written before the private working set was measured.
pub fn task_manager_at_rest(journal: &Journal) -> Option<Vec<String>> {
    let rest = journal.phases.iter().find(|phase| phase.id == "rest-far")?;
    let processes = &rest.processes;
    if processes.is_empty()
        || processes
            .iter()
            .any(|p| p.restarted || p.private_ws_mb <= 0.)
    {
        return None;
    }
    let cpus = journal.machine.logical_cpus;
    let figures = |cpu: f64, memory: f64| {
        format!("{:.2} % CPU \u{b7} {memory:.0} MB", cpu_percent(cpu, cpus))
    };
    let mut items = vec![format!(
        "gloof {}",
        figures(
            processes.iter().map(|p| p.cpu_ms_per_s).sum(),
            processes.iter().map(|p| p.private_ws_mb).sum(),
        )
    )];
    items.extend(processes.iter().map(|p| {
        format!(
            "{} {}",
            p.role.label().to_lowercase(),
            figures(p.cpu_ms_per_s, p.private_ws_mb)
        )
    }));
    Some(items)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::perf_recipe::demo;

    #[test]
    fn the_task_manager_line_sums_gloof_then_each_process() {
        let (mut current, _) = demo::pair();
        let items = task_manager_at_rest(&current).unwrap();
        assert_eq!(items.len(), 3, "{items:?}");
        assert!(
            items[0].starts_with("gloof ") && items[0].ends_with(" MB"),
            "{items:?}"
        );
        assert!(
            items[1].starts_with("core ") && items[2].starts_with("host "),
            "{items:?}"
        );
        // A journal written by an older version has no private working set: no line.
        for process in &mut current.phases[0].processes {
            process.private_ws_mb = 0.;
        }
        assert_eq!(task_manager_at_rest(&current), None);
    }

    /// 2026-10-28 18:00 UTC, at UTC+1: the run of the day started 14:32 UTC, 15:32 local.
    const NOW: u64 = 1_793_210_400_000;

    #[test]
    fn the_badge_counts_the_budgets_that_are_over() {
        let (current, _) = demo::pair();
        assert_eq!(over_budget(&current), 2);
        assert_eq!(badge(&current), (Tone::Warn, "2 over budget".to_owned()));
        let mut clean = current;
        for phase in &mut clean.phases {
            for verdict in &mut phase.verdicts {
                verdict.ok = true;
            }
        }
        assert_eq!(badge(&clean), (Tone::Ok, "All within budget".to_owned()));
    }

    #[test]
    fn the_last_run_line_gives_when_which_version_and_how_it_went() {
        let (current, _) = demo::pair();
        let (tone, line) = last_run_line(&current, NOW, 3_600);
        assert_eq!(tone, Tone::Warn);
        assert_eq!(
            line,
            "Last run: today 15:32 \u{b7} 0.1.0-beta.3 \u{b7} 2 over budget"
        );
        let mut clean = current;
        for phase in &mut clean.phases {
            for verdict in &mut phase.verdicts {
                verdict.ok = true;
            }
        }
        let (tone, line) = last_run_line(&clean, NOW, 3_600);
        assert_eq!(tone, Tone::Ok);
        assert!(line.ends_with("all within budget"), "{line}");
        // An older run says the day, not "today".
        let (_, old) = demo::pair();
        assert!(
            last_run_line(&old, NOW, 3_600)
                .1
                .starts_with("Last run: 26 Oct, 10:14"),
        );
    }

    #[test]
    fn the_header_says_what_the_figures_are_the_figures_of() {
        let (current, previous) = demo::pair();
        let head = header(&current, Some(&previous), NOW, 3_600);
        assert_eq!(
            head.title,
            "Result \u{b7} today 15:32 \u{b7} 0.1.0-beta.3 (beta)"
        );
        assert_eq!(
            head.subtitle,
            "Daylight \u{b7} 2 screens (150 %, 100 %) \u{b7} on battery \u{b7} compared with the run of 0.1.0-beta.2, 26 Oct, 10:14"
        );
        let alone = header(&current, None, NOW, 3_600);
        assert!(!alone.subtitle.contains("compared"));
        let mut stopped = current;
        stopped.phases[2].cancelled = true;
        assert!(
            header(&stopped, None, NOW, 0)
                .subtitle
                .contains("stopped before the end")
        );
    }

    #[test]
    fn the_rows_group_by_phase_and_mark_over_budget_cells_and_deltas() {
        let (current, previous) = demo::pair();
        let table = rows(&current, Some(&previous));
        // rest-far (2) + rest-near (2) + fullscreen (2) + restart (1) + rest-after (2) + memory (1).
        assert_eq!(table.len(), 10);
        let steps: Vec<Option<&str>> = table.iter().map(|r| r.step.as_deref()).collect();
        assert_eq!(
            steps,
            [
                Some("Rest, pointer far away"),
                None,
                Some("Pointer on the Dock"),
                None,
                Some("Fullscreen window"),
                None,
                Some("Shell restart"),
                Some("Rest after restart"),
                None,
                Some("Settings memory"),
            ]
        );
        let Body::Figures(host) = &table[1].body else {
            panic!("the Host's figures")
        };
        assert_eq!(table[1].process, "host");
        assert_eq!(host[0].text, "3.1");
        assert_eq!(host[0].delta.as_deref(), Some("\u{2212}0.5"));
        assert!(!host[0].over);
        assert_eq!(host[1].text, "72");
        assert_eq!(host[1].delta.as_deref(), Some("\u{2212}9"));
        assert!(host[1].over, "72 wake-ups/s is over the 65 budget");
        assert_eq!(host[2].text, "51");
        assert_eq!(host[2].delta, None);
        let Body::Statement { text, over } = &table[6].body else {
            panic!("the restart's statement")
        };
        assert_eq!((text.as_str(), *over), ("1\u{a0}120 ms", false));
        assert_eq!(table[6].process, "ready in");
        // Without a previous run, no deltas at all.
        let alone = rows(&current, None);
        assert!(alone.iter().all(|row| match &row.body {
            Body::Figures(cells) => cells.iter().all(|cell| cell.delta.is_none()),
            Body::Statement { .. } => true,
        }));
    }

    #[test]
    fn a_skipped_phase_a_late_restart_and_marks_are_told() {
        let (mut current, _) = demo::pair();
        current.phases[1].skipped = true;
        current.phases[1].processes.clear();
        current.phases[1].verdicts.clear();
        current.phases[0].perturbed = true;
        current.phases[2].cancelled = true;
        current.phases[3].ready_ms = None;
        current.phases[3].verdicts = loof_settings_model::perf_recipe::verdicts(
            phase_by_id("restart").unwrap(),
            &loof_settings_model::perf_recipe::Load::default(),
            &[],
            None,
        );
        let table = rows(&current, None);
        assert_eq!(table[0].note, Some("perturbed"));
        let skipped = table
            .iter()
            .find(|r| r.step.as_deref() == Some("Pointer on the Dock"))
            .unwrap();
        assert_eq!(
            skipped.body,
            Body::Statement {
                text: "skipped".to_owned(),
                over: false
            }
        );
        let full = table
            .iter()
            .find(|r| r.step.as_deref() == Some("Fullscreen window"))
            .unwrap();
        assert_eq!(full.note, Some("stopped"));
        let restart = table
            .iter()
            .find(|r| r.step.as_deref() == Some("Shell restart"))
            .unwrap();
        assert_eq!(
            restart.body,
            Body::Statement {
                text: "did not get ready in time".to_owned(),
                over: true
            }
        );
    }

    #[test]
    fn the_busiest_threads_at_rest_come_from_the_first_phase() {
        let (current, _) = demo::pair();
        assert_eq!(
            busiest_at_rest(&current),
            [
                (
                    "host".to_owned(),
                    vec![
                        "cursor-tracking 20/s".to_owned(),
                        "main 12/s".to_owned(),
                        "clock 4/s".to_owned()
                    ]
                ),
                (
                    "core".to_owned(),
                    vec![
                        "loof-systray 22/s".to_owned(),
                        "loof-taskbar-hider 18/s".to_owned(),
                        "loof-window-watch 14/s".to_owned()
                    ]
                ),
            ]
        );
        assert!(
            busiest_at_rest(&Journal {
                phases: vec![],
                ..current
            })
            .is_empty()
        );
    }

    #[test]
    fn numbers_are_spaced_and_deltas_signed() {
        assert_eq!(spaced(4_720), "4\u{a0}720");
        assert_eq!(spaced(999), "999");
        assert_eq!(spaced(1_234_567), "1\u{a0}234\u{a0}567");
        assert_eq!(signed(3.06, 1).as_deref(), Some("+3.1"));
        assert_eq!(signed(-4.5, 1).as_deref(), Some("\u{2212}4.5"));
        assert_eq!(signed(0.04, 1), None);
        assert_eq!(signed(-61.4, 0).as_deref(), Some("\u{2212}61"));
    }
}
