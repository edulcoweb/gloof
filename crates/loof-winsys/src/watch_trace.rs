//! Diagnostic of the core's waking threads (`LOOF_TRACE_FRAMES`): every 5 s, for each traced
//! thread, its CPU time, what woke it up, and the share of each kind of work, in CPU cycles of the
//! thread.
//!
//! First written for the window-tracking thread, which is woken up by the WinEvent callbacks
//! (delivered inside `GetMessageW`) and by the messages `GetMessageW` returns: the drain of the
//! callbacks' mailbox, the reconciliation and removal timers, anything else. The other threads of
//! the rest map use the same tally: a thread names itself ([`name_thread`]), counts its own
//! wake-ups by cause ([`tick`]) and what reaches it without a wake-up of its own, such as a sent
//! message or a callback ([`note`]), then calls [`report_if_due`] on its regular path. The work is
//! counted by [`measure`]: a label that starts with `· ` runs inside another measured stretch and is
//! shown, not added to the total. Everything is thread-local: a line describes the thread that
//! writes it, `[winsys::<name>] thread: …`. [`spawn_thread_census`] adds every 5 s the context
//! switches of every thread of the process, by name. Nothing is counted, and no clock is read, while
//! the tracer is off.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// How often a thread writes its line.
const REPORT_EVERY: Duration = Duration::from_secs(5);

/// What `GetMessageW` returned to the pump of the window-tracking thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wake {
    /// The mailbox of the WinEvent callbacks is drained.
    Drain,
    /// The reconciliation timer of the tracked windows.
    Reconcile,
    /// The debounce timer of the removals.
    Removal,
    /// Any other message, by its id.
    Other(u32),
}

#[derive(Default)]
struct Tally {
    since: Option<(Instant, u64)>,
    drains: u32,
    reconciles: u32,
    removals: u32,
    others: HashMap<u32, u32>,
    kept_events: u32,
    dropped_events: u32,
    drained_events: u32,
    /// Label, cycles, count.
    work: Vec<(&'static str, u64, u32)>,
    /// Wake-ups by named cause ([`tick`]).
    ticks: Vec<(&'static str, u32)>,
    /// What reached the thread without a wake-up of its own ([`note`]).
    notes: Vec<(&'static str, u32)>,
}

thread_local! {
    static TALLY: RefCell<Tally> = RefCell::new(Tally::default());
    static PER_MS: std::cell::OnceCell<f64> = const { std::cell::OnceCell::new() };
    /// The name of the line this thread writes.
    static NAME: std::cell::Cell<&'static str> = const { std::cell::Cell::new("watch") };
}

/// Is the tracer on (`LOOF_TRACE_FRAMES`)?
pub fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("LOOF_TRACE_FRAMES").is_some())
}

/// Names the line of the calling thread (`[winsys::<name>] thread: …`).
pub fn name_thread(name: &'static str) {
    NAME.with(|cell| cell.set(name));
}

/// Runs `work`, counted under `label` on this thread when the tracer is on.
pub fn measure<T>(label: &'static str, work: impl FnOnce() -> T) -> T {
    if !enabled() {
        return work();
    }
    TALLY.with_borrow_mut(Tally::started);
    let start = thread_cycles();
    let result = work();
    let spent = thread_cycles().saturating_sub(start);
    TALLY.with_borrow_mut(|tally| {
        match tally.work.iter_mut().find(|(known, ..)| *known == label) {
            Some((_, cycles, count)) => {
                *cycles += spent;
                *count += 1;
            }
            None => tally.work.push((label, spent, 1)),
        }
    });
    result
}

/// Counts a message `GetMessageW` returned to the window-tracking thread.
pub(crate) fn wake(cause: Wake) {
    if !enabled() {
        return;
    }
    TALLY.with_borrow_mut(|tally| {
        tally.started();
        match cause {
            Wake::Drain => tally.drains += 1,
            Wake::Reconcile => tally.reconciles += 1,
            Wake::Removal => tally.removals += 1,
            Wake::Other(id) => *tally.others.entry(id).or_default() += 1,
        }
    });
}

/// Counts a wake-up of the calling thread by `cause` (a timer, a tick of its loop, a drain).
pub fn tick(cause: &'static str) {
    count(cause, |tally| &mut tally.ticks);
}

/// Counts what reached the calling thread without a wake-up of its own: a message sent to one of
/// its windows, a hook callback, a call it made to another thread.
pub fn note(what: &'static str) {
    count(what, |tally| &mut tally.notes);
}

fn count(key: &'static str, list: impl FnOnce(&mut Tally) -> &mut Vec<(&'static str, u32)>) {
    if !enabled() {
        return;
    }
    // `try_with`: a callback may arrive while the thread's locals are torn down.
    let _ = TALLY.try_with(|tally| {
        if let Ok(mut tally) = tally.try_borrow_mut() {
            tally.started();
            let counts = list(&mut tally);
            match counts.iter_mut().find(|(known, _)| *known == key) {
                Some((_, count)) => *count += 1,
                None => counts.push((key, 1)),
            }
        }
    });
}

/// Counts a WinEvent callback: `kept` when it targets a window body and goes to the mailbox.
pub(crate) fn winevent(kept: bool) {
    if !enabled() {
        return;
    }
    // `try_with`: a callback may arrive while the thread's locals are torn down.
    let _ = TALLY.try_with(|tally| {
        if let Ok(mut tally) = tally.try_borrow_mut() {
            if kept {
                tally.kept_events += 1;
            } else {
                tally.dropped_events += 1;
            }
        }
    });
}

/// Counts the events one drain hands to the tracking.
pub(crate) fn drained(events: usize) {
    if !enabled() {
        return;
    }
    TALLY.with_borrow_mut(|tally| {
        tally.drained_events = tally.drained_events.saturating_add(events as u32)
    });
}

/// Writes the line of the calling thread once [`REPORT_EVERY`] has passed since the last one.
pub fn report_if_due() {
    if !enabled() {
        return;
    }
    let per_ms = PER_MS.with(|cell| *cell.get_or_init(cycles_per_ms));
    let line = TALLY.with_borrow_mut(|tally| {
        tally.started();
        let (since, cycles_then) = tally.since?;
        let elapsed = since.elapsed();
        if elapsed < REPORT_EVERY {
            return None;
        }
        let cycles_now = thread_cycles();
        let line = tally.line(
            elapsed.as_secs_f64(),
            cycles_now.saturating_sub(cycles_then),
            per_ms,
        );
        *tally = Tally {
            since: Some((Instant::now(), cycles_now)),
            ..Tally::default()
        };
        Some(line)
    });
    if let Some(line) = line {
        eprintln!(
            "[winsys::{}] thread: {line}",
            NAME.with(std::cell::Cell::get)
        );
    }
}

impl Tally {
    fn started(&mut self) {
        if self.since.is_none() {
            self.since = Some((Instant::now(), thread_cycles()));
        }
    }

    fn line(&self, seconds: f64, cycles: u64, per_ms: f64) -> String {
        let seconds = seconds.max(0.001);
        let rate = |n: u32| n as f64 / seconds;
        let ms_per_s = |cycles: u64| cycles as f64 / per_ms / seconds;
        let mut others: Vec<_> = self.others.iter().collect();
        others.sort_by(|a, b| b.1.cmp(a.1));
        let other_total: u32 = others.iter().map(|(_, n)| **n).sum();
        let other_ids: Vec<String> = others
            .iter()
            .take(3)
            .map(|(id, n)| format!("{id:#06x} {:.1}/s", rate(**n)))
            .collect();
        let mut work = self.work.clone();
        work.sort_by(|a, b| b.1.cmp(&a.1));
        let tracked: u64 = work
            .iter()
            .filter(|(label, ..)| !label.starts_with("· "))
            .map(|(_, cycles, _)| *cycles)
            .sum();
        let work: Vec<String> = work
            .iter()
            .map(|(label, cycles, count)| {
                format!(
                    "{label} {:.1} ms/s ({:.1}/s)",
                    ms_per_s(*cycles),
                    rate(*count)
                )
            })
            .collect();
        let named = |counts: &[(&'static str, u32)]| {
            let mut counts = counts.to_vec();
            counts.sort_by(|a, b| b.1.cmp(&a.1));
            counts
                .iter()
                .map(|(key, n)| format!("{key} {:.1}", rate(*n)))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let mut line = format!(
            "cpu {:.1} ms/s (measured {:.1}); messages/s: drain {:.1}, reconcile {:.1}, removal {:.1}, \
             other {:.1} [{}]; winevents/s: kept {:.1}, dropped {:.1}, drained {:.1}; work: {}",
            ms_per_s(cycles),
            ms_per_s(tracked),
            rate(self.drains),
            rate(self.reconciles),
            rate(self.removals),
            rate(other_total),
            other_ids.join(", "),
            rate(self.kept_events),
            rate(self.dropped_events),
            rate(self.drained_events),
            work.join(" ; ")
        );
        if !self.ticks.is_empty() {
            line.push_str(&format!("; wake-ups/s: {}", named(&self.ticks)));
        }
        if !self.notes.is_empty() {
            line.push_str(&format!("; received/s: {}", named(&self.notes)));
        }
        line
    }
}

/// Context switches and CPU time (100 ns units) of each thread, by id.
type Counters = HashMap<u32, (u32, u64)>;

/// Starts, when the tracer is on, a thread that writes every 5 s the context switches (the
/// wake-ups the performance recipe counts) and the CPU time of every thread of this process, by
/// name, busiest first: `[winsys::threads] wake-ups/s: …`. Its own five-second wake-up is in the
/// line, under its name. Does nothing while the tracer is off.
pub fn spawn_thread_census() {
    if !enabled() {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("loof-trace-threads".into())
        .spawn(|| {
            let pid = std::process::id();
            let mut names: HashMap<u32, String> = HashMap::new();
            let mut last: Option<(Instant, Counters)> = None;
            loop {
                let Ok(processes) = crate::perf::snapshot(&[pid]) else {
                    return;
                };
                let now = Instant::now();
                let threads: HashMap<u32, (u32, u64)> = processes
                    .into_iter()
                    .flat_map(|process| process.threads)
                    .map(|thread| (thread.tid, (thread.context_switches, thread.cpu_100ns)))
                    .collect();
                if let Some((then, before)) = &last {
                    for tid in threads.keys() {
                        names.entry(*tid).or_insert_with(|| {
                            crate::perf::thread_name(*tid).unwrap_or_else(|| format!("tid {tid}"))
                        });
                    }
                    names.retain(|tid, _| threads.contains_key(tid));
                    let rows = census_rows(&names, before, &threads, now.duration_since(*then));
                    eprintln!("[winsys::threads] wake-ups/s: {}", rows.join(", "));
                }
                last = Some((now, threads));
                std::thread::sleep(REPORT_EVERY);
            }
        });
    if let Err(error) = spawned {
        eprintln!("[winsys::threads] census unavailable ({error})");
    }
}

/// The census line's rows: per thread present at both samples, its wake-ups and CPU per second,
/// threads of the same name summed (the connections' writers, the pools), busiest first, quiet
/// ones (under 0.5/s) left out.
fn census_rows(
    names: &HashMap<u32, String>,
    before: &HashMap<u32, (u32, u64)>,
    after: &HashMap<u32, (u32, u64)>,
    elapsed: Duration,
) -> Vec<String> {
    let seconds = elapsed.as_secs_f64().max(0.001);
    let mut by_name: Vec<(String, f64, f64, u32)> = Vec::new();
    for (tid, (switches, cpu)) in after {
        let Some((switches_then, cpu_then)) = before.get(tid) else {
            continue;
        };
        let name = names
            .get(tid)
            .cloned()
            .unwrap_or_else(|| format!("tid {tid}"));
        let wakes = switches.wrapping_sub(*switches_then) as f64 / seconds;
        let cpu_ms = cpu.saturating_sub(*cpu_then) as f64 / 10_000.0 / seconds;
        match by_name.iter_mut().find(|(known, ..)| *known == name) {
            Some((_, w, c, n)) => {
                *w += wakes;
                *c += cpu_ms;
                *n += 1;
            }
            None => by_name.push((name, wakes, cpu_ms, 1)),
        }
    }
    by_name.sort_by(|a, b| b.1.total_cmp(&a.1));
    by_name
        .into_iter()
        .filter(|(_, wakes, ..)| *wakes >= 0.5)
        .map(|(name, wakes, cpu, count)| {
            let name = if count > 1 {
                format!("{name} ×{count}")
            } else {
                name
            };
            format!("{name} {wakes:.1} ({cpu:.1} ms)")
        })
        .collect()
}

/// CPU cycles of the calling thread: precise, where its CPU times move by steps of 15.6 ms.
fn thread_cycles() -> u64 {
    use windows::Win32::System::Threading::GetCurrentThread;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn QueryThreadCycleTime(thread: *mut core::ffi::c_void, cycles: *mut u64) -> i32;
    }
    let mut cycles = 0u64;
    // SAFETY: cycle count of the current thread's pseudo handle into a local.
    let _ = unsafe { QueryThreadCycleTime(GetCurrentThread().0, &mut cycles) };
    cycles
}

/// Cycles of this thread per millisecond, measured once on a short spin of the calling thread.
fn cycles_per_ms() -> f64 {
    let (start, cycles) = (Instant::now(), thread_cycles());
    while start.elapsed() < Duration::from_millis(20) {
        std::hint::spin_loop();
    }
    let spent = thread_cycles().saturating_sub(cycles) as f64;
    (spent / (start.elapsed().as_secs_f64() * 1000.0)).max(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The line gives rates per second and keeps nested stretches out of the measured total.
    #[test]
    fn the_line_reads_per_second_and_nests() {
        let tally = Tally {
            drains: 40,
            reconciles: 20,
            others: HashMap::from([(0x0113, 5)]),
            kept_events: 100,
            dropped_events: 10,
            drained_events: 90,
            work: vec![
                ("drain", 5_000_000, 40),
                ("· exclusion snapshot", 4_000_000, 40),
            ],
            ..Tally::default()
        };
        // 1 000 cycles per ms over 5 s: 5 000 000 cycles are 5 000 ms, 1 000 ms/s.
        let line = tally.line(5.0, 6_000_000, 1_000.0);
        assert!(
            line.starts_with("cpu 1200.0 ms/s (measured 1000.0)"),
            "{line}"
        );
        assert!(
            line.contains("drain 8.0, reconcile 4.0, removal 0.0"),
            "{line}"
        );
        assert!(line.contains("other 1.0 [0x0113 1.0/s]"), "{line}");
        assert!(
            line.contains("kept 20.0, dropped 2.0, drained 18.0"),
            "{line}"
        );
        assert!(line.contains("drain 1000.0 ms/s (8.0/s) ; · exclusion snapshot 800.0 ms/s"));
        // Without named causes, the window-tracking line keeps its shape.
        assert!(!line.contains("wake-ups/s") && !line.contains("received/s"));
    }

    /// The other threads' named wake-ups and what reached them, busiest first.
    #[test]
    fn named_causes_and_receptions_are_rates_busiest_first() {
        let tally = Tally {
            ticks: vec![("timer", 10), ("drain", 40)],
            notes: vec![("copydata appbar", 80), ("copydata tray", 5)],
            ..Tally::default()
        };
        let line = tally.line(5.0, 0, 1_000.0);
        assert!(line.ends_with("; wake-ups/s: drain 8.0, timer 2.0; received/s: copydata appbar 16.0, copydata tray 1.0"), "{line}");
    }

    /// The census sums the threads of one name, sorts them and leaves the quiet ones out.
    #[test]
    fn the_census_sums_by_name_and_leaves_quiet_threads_out() {
        let names = HashMap::from([
            (1, "loof-systray".to_owned()),
            (2, "loof-ws-1".to_owned()),
            (3, "loof-ws-1".to_owned()),
            (4, "loof-quiet".to_owned()),
        ]);
        let before = HashMap::from([(1, (100, 0)), (2, (10, 0)), (3, (20, 0)), (4, (5, 0))]);
        let after = HashMap::from([
            (1, (100 + 135, 50_000)),
            (2, (10 + 10, 0)),
            (3, (20 + 10, 0)),
            (4, (5 + 1, 0)),
            (5, (999, 0)),
        ]);
        let rows = census_rows(&names, &before, &after, Duration::from_secs(5));
        assert_eq!(
            rows,
            ["loof-systray 27.0 (1.0 ms)", "loof-ws-1 ×2 4.0 (0.0 ms)"]
        );
    }
}
