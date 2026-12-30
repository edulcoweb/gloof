//! Self-exclusion of our own processes by **subtree**.
//!
//! The windows of our surfaces were only excluded **by luck** (`WS_EX_TOOLWINDOW`): the web runtime
//! embedded by the former host created top-level `Chrome_WidgetWin_1` windows titled with
//! the browsed URL — if one was born visible before the tool window style was set, its `SHOW` made
//! it eligible and the dock displayed itself. Exclusion by exact pid is not enough for such
//! processes: they are not ours, they are **descendants** of the UI host.
//!
//! Hence this registry: **subtree roots** (the UI host's pid, re-declared by the core on every
//! watchdog restart); a window is excluded if its process's identity — PID **and** creation time —
//! is a root or descends from one. A Toolhelp snapshot provides the parentage and `GetProcessTimes`
//! prevents a recycled PID from inheriting the verdict of its former holder.
//!
//! The core, for its part, excludes itself by **exact** pid (`exclude_pids`) and must **never** be
//! a root: the apps it launches through `ShellExecuteExW` are its direct children — a
//! subtree of the core would make them vanish from the dock they are meant to populate.
//!
//! The snapshot and its verdicts are bounded and expire: dead processes disappear from the cache,
//! while a burst of window enumeration pays for a single snapshot only.

use std::collections::HashMap;
use std::sync::RwLock;
use std::time::{Duration, Instant};

use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};

use crate::commands::process_start_time;

const SNAPSHOT_TTL: Duration = Duration::from_secs(5);
const MAX_SNAPSHOT_PROCESSES: usize = 16_384;
const MAX_VERDICTS: usize = 4_096;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct ProcessIdentity {
    pid: u32,
    started: u64,
}

#[derive(Clone, Copy, Debug)]
struct ProcessNode {
    identity: ProcessIdentity,
    parent_pid: u32,
}

struct SnapshotCache {
    captured_at: Instant,
    processes: HashMap<u32, ProcessNode>,
    verdicts: HashMap<ProcessIdentity, bool>,
}

/// Live roots of the excluded subtrees. Re-declared on every UI host restart.
static ROOTS: RwLock<Vec<ProcessIdentity>> = RwLock::new(Vec::new());
static SNAPSHOT: RwLock<Option<SnapshotCache>> = RwLock::new(None);

/// Declares the subtree roots to exclude (typically: the UI host's pid, on every (re)spawn). An
/// inaccessible root is ignored: a partial identity would be vulnerable to PID recycling. Replaces
/// the previous ones and invalidates the snapshot.
pub fn set_roots(pids: Vec<u32>) {
    let roots = pids
        .into_iter()
        .filter_map(|pid| process_start_time(pid).map(|started| ProcessIdentity { pid, started }))
        .collect();
    if let Ok(mut current) = ROOTS.write() {
        *current = roots;
    }
    if let Ok(mut snapshot) = SNAPSHOT.write() {
        *snapshot = None;
    }
}

/// Is the process an excluded root, or a descendant of a root?
pub(crate) fn is_ours(pid: u32) -> bool {
    let Some(started) = process_start_time(pid) else {
        return false;
    };
    let identity = ProcessIdentity { pid, started };
    let roots = match ROOTS.read() {
        Ok(roots) if !roots.is_empty() => roots.clone(),
        _ => return false,
    };
    if roots.contains(&identity) {
        return true;
    }
    let mut snapshot = SNAPSHOT
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    verdict_from(&mut snapshot, identity, &roots, Instant::now(), |now| {
        crate::watch_trace::measure("· exclusion snapshot", || build_snapshot(now))
    })
}

/// The verdict of `identity`, from the snapshot in `cache` while it is younger than
/// [`SNAPSHOT_TTL`], else from a new one that `build` takes and that replaces it.
///
/// A fresh snapshot answers for every process it lists, and keeps each verdict it gives: the
/// window events of several applications interleave, and a snapshot taken again for each change of
/// process listed the whole process table at each of them. A process the snapshot does not
/// list (born after it) takes a new one, once: its verdict is kept with it.
fn verdict_from(
    cache: &mut Option<SnapshotCache>,
    identity: ProcessIdentity,
    roots: &[ProcessIdentity],
    now: Instant,
    build: impl FnOnce(Instant) -> SnapshotCache,
) -> bool {
    if let Some(fresh) = cache
        .as_mut()
        .filter(|cache| now.duration_since(cache.captured_at) < SNAPSHOT_TTL)
    {
        if let Some(verdict) = fresh.verdicts.get(&identity) {
            return *verdict;
        }
        if fresh
            .processes
            .get(&identity.pid)
            .is_some_and(|node| node.identity == identity)
        {
            let verdict = descends_from(identity, &fresh.processes, roots);
            insert_bounded(&mut fresh.verdicts, identity, verdict);
            return verdict;
        }
    }
    let mut rebuilt = build(now);
    let verdict = rebuilt
        .processes
        .get(&identity.pid)
        .filter(|node| node.identity == identity)
        .is_some_and(|_| descends_from(identity, &rebuilt.processes, roots));
    insert_bounded(&mut rebuilt.verdicts, identity, verdict);
    *cache = Some(rebuilt);
    verdict
}

fn insert_bounded(
    verdicts: &mut HashMap<ProcessIdentity, bool>,
    identity: ProcessIdentity,
    verdict: bool,
) {
    if verdicts.len() >= MAX_VERDICTS
        && !verdicts.contains_key(&identity)
        && let Some(key) = verdicts.keys().next().copied()
    {
        verdicts.remove(&key);
    }
    verdicts.insert(identity, verdict);
}

/// Walks `pid → ppid`. Each link must keep the identity observed in the snapshot and a parent
/// cannot have been created after its child; these two rules close the PID-recycling races.
fn descends_from(
    identity: ProcessIdentity,
    processes: &HashMap<u32, ProcessNode>,
    roots: &[ProcessIdentity],
) -> bool {
    let mut current = identity;
    for _ in 0..64 {
        let Some(node) = processes.get(&current.pid) else {
            return false;
        };
        if node.identity != current || node.parent_pid == 0 || node.parent_pid == current.pid {
            return false;
        }
        let Some(parent) = processes.get(&node.parent_pid) else {
            return false;
        };
        if parent.identity.started > current.started {
            return false;
        }
        if roots.contains(&parent.identity) {
            return true;
        }
        current = parent.identity;
    }
    false
}

/// Bounded snapshot of the live processes. Protected/inaccessible processes are omitted: the
/// classification then fails closed instead of fabricating a partial identity.
fn build_snapshot(captured_at: Instant) -> SnapshotCache {
    let mut processes = HashMap::new();
    // SAFETY: snapshot handle closed at the end of the function; the iteration follows the
    // Process32FirstW/NextW contract with `dwSize` filled in.
    unsafe {
        if let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            let mut entry = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            if Process32FirstW(snapshot, &mut entry).is_ok() {
                loop {
                    if processes.len() >= MAX_SNAPSHOT_PROCESSES {
                        break;
                    }
                    if let Some(started) = process_start_time(entry.th32ProcessID) {
                        let identity = ProcessIdentity {
                            pid: entry.th32ProcessID,
                            started,
                        };
                        processes.insert(
                            identity.pid,
                            ProcessNode {
                                identity,
                                parent_pid: entry.th32ParentProcessID,
                            },
                        );
                    }
                    if Process32NextW(snapshot, &mut entry).is_err() {
                        break;
                    }
                }
            }
            let _ = windows::Win32::Foundation::CloseHandle(snapshot);
        }
    }
    SnapshotCache {
        captured_at,
        processes,
        verdicts: HashMap::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_aware_ancestry_rejects_pid_reuse() {
        let root = ProcessIdentity {
            pid: 10,
            started: 100,
        };
        let child = ProcessIdentity {
            pid: 20,
            started: 200,
        };
        let mut processes = HashMap::from([
            (
                10,
                ProcessNode {
                    identity: root,
                    parent_pid: 1,
                },
            ),
            (
                20,
                ProcessNode {
                    identity: child,
                    parent_pid: 10,
                },
            ),
        ]);
        assert!(descends_from(child, &processes, &[root]));

        let recycled_root = ProcessIdentity {
            pid: 10,
            started: 300,
        };
        processes.get_mut(&10).unwrap().identity = recycled_root;
        assert!(!descends_from(child, &processes, &[root]));
        assert!(!descends_from(child, &processes, &[recycled_root]));
    }

    /// The cost of one snapshot of the process table on this machine, for the record:
    /// `cargo test -p loof-winsys snapshot_cost -- --ignored --nocapture`.
    #[test]
    #[ignore = "measure, not a check"]
    fn snapshot_cost() {
        let rounds = 20;
        let start = Instant::now();
        let mut listed = 0;
        for _ in 0..rounds {
            listed = build_snapshot(Instant::now()).processes.len();
        }
        let each = start.elapsed() / rounds;
        println!("one snapshot of {listed} processes: {each:?}");
    }

    /// What the enumeration of the catch-up costs once a root is declared: it asks for every
    /// top-level window of the desktop, in z-order, so the processes interleave. A snapshot taken at
    /// each change of process cost one per change; one snapshot now answers for the enumeration.
    /// `cargo test -p loof-winsys catch_up_enumeration_cost -- --ignored --nocapture`.
    #[test]
    #[ignore = "measure, not a check; reads the windows of the desktop"]
    fn catch_up_enumeration_cost() {
        let pids: Vec<u32> = crate::windows(&[])
            .iter()
            .map(|window| window.pid)
            .filter(|pid| *pid != 0)
            .collect();
        let changes = pids.windows(2).filter(|pair| pair[0] != pair[1]).count() + 1;
        let start = Instant::now();
        let _ = build_snapshot(Instant::now());
        let snapshot = start.elapsed();

        set_roots(vec![std::process::id()]);
        let start = Instant::now();
        let listed = crate::windows(&[]).len();
        let enumeration = start.elapsed();
        set_roots(Vec::new());
        let start = Instant::now();
        let _ = crate::windows(&[]);
        let without_roots = start.elapsed();
        println!(
            "{listed} top-level windows, {changes} changes of process: one snapshot per change \
             would cost ~{:?} ({snapshot:?} each); enumeration with a root {enumeration:?}, \
             without {without_roots:?}",
            snapshot * changes as u32
        );
    }

    /// The window events of two applications interleave: one snapshot answers for both until it
    /// expires, instead of one per change of process. A process born after the snapshot takes
    /// a new one, once.
    #[test]
    fn interleaved_processes_share_one_snapshot() {
        let identity = |pid, started| ProcessIdentity { pid, started };
        let (root, child, stranger) = (identity(10, 100), identity(20, 200), identity(30, 150));
        let newcomer = identity(40, 300);
        let node = |identity, parent_pid| ProcessNode {
            identity,
            parent_pid,
        };
        let table = HashMap::from([
            (10, node(root, 1)),
            (20, node(child, 10)),
            (30, node(stranger, 1)),
        ]);
        let builds = std::cell::Cell::new(0);
        let build = |at: Instant| {
            builds.set(builds.get() + 1);
            SnapshotCache {
                captured_at: at,
                processes: table.clone(),
                verdicts: HashMap::new(),
            }
        };
        let start = Instant::now();
        let mut cache = None;
        for step in 0..100u64 {
            let asked = if step % 2 == 0 { child } else { stranger };
            let at = start + Duration::from_millis(step * 10);
            assert_eq!(
                verdict_from(&mut cache, asked, &[root], at, build),
                asked == child
            );
        }
        assert_eq!(builds.get(), 1, "one snapshot for 100 interleaved events");

        let expired = start + SNAPSHOT_TTL + Duration::from_millis(1);
        assert!(verdict_from(&mut cache, child, &[root], expired, build));
        assert_eq!(builds.get(), 2, "an expired snapshot is taken again");

        assert!(!verdict_from(&mut cache, newcomer, &[root], expired, build));
        assert!(!verdict_from(&mut cache, newcomer, &[root], expired, build));
        assert_eq!(
            builds.get(),
            3,
            "a process born after the snapshot takes one, once"
        );
    }

    /// The registry is global: this single test covers the opt-in, the exact root, a real descent,
    /// the absence of kinship and the invalidation when the roots change.
    #[test]
    fn subtree_exclusion_lifecycle() {
        set_roots(Vec::new());
        assert!(!is_ours(std::process::id()));
        assert!(!is_ours(4));
        assert!(!is_ours(0));

        set_roots(vec![std::process::id()]);
        assert!(
            is_ours(std::process::id()),
            "root excluded by exact identity"
        );
        let mut child = std::process::Command::new("cmd")
            .args(["/c", "ping", "-n", "4", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("spawn cmd");
        let pid = child.id();
        let verdict = is_ours(pid);
        let _ = child.kill();
        let _ = child.wait();
        assert!(verdict, "the direct child descends from the root");
        assert!(!is_ours(4), "System is not ours");

        set_roots(Vec::new());
        assert!(!is_ours(pid));
    }
}
