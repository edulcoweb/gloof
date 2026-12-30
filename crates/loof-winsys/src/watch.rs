//! Event-driven window state tracking.
//!
//! `SetWinEventHook` runs in `WINEVENT_OUTOFCONTEXT` mode (no injected DLL) on a message-pump
//! thread. A **current state** (`id → title` for eligible windows) is maintained by **diff** (no
//! rescan); each WinEvent revalidates eligibility and emits a normalized
//! [`WindowEvent`]. **Coalescing**: removals use a short debounce, absorbing modern apps' HIDE→SHOW
//! churn.
//! Eligibility properties that WinEvent does not expose (notably late extended-style changes) are
//! reconciled on already-tracked HWNDs only; window discovery remains event-driven.
//!
//! Minimizing Store/UWP apps *cloaks* the frame, and cloaking **precedes**
//! `IsIconic`. Distinguishing “minimized” from “on another desktop/suspended” from
//! `DWMWA_CLOAKED` alone is difficult (komorebi-style heuristics remain to be added). Classic Win32
//! windows (iconic when hidden) are handled; UWP windows are removed/re-added when minimized.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};

use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;

use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, EVENT_OBJECT_CLOAKED, EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE,
    EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_SHOW,
    EVENT_OBJECT_UNCLOAKED, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND,
    EVENT_SYSTEM_MINIMIZESTART, GA_ROOT, GetAncestor, GetForegroundWindow, GetMessageW, KillTimer,
    MSG, PostThreadMessageW, SetTimer, TranslateMessage, WINEVENT_OUTOFCONTEXT, WM_APP, WM_TIMER,
};

use crate::filter::{
    classify, is_iconic, is_zoomed, tracked_window_decision, window_decision, window_text,
};
use crate::watch_trace::{self, Wake};
use crate::{Decision, WindowInfo};

/// `WinEvent.idObject` for the window body (not a child control).
const OBJID_WINDOW: i32 = 0;
/// `WinEvent.idChild`: the object itself.
const CHILDID_SELF: i32 = 0;
/// Removal debounce delay (ms).
const REMOVE_DEBOUNCE_MS: u32 = 70;
/// Revalidation cadence for properties that WinEvent does not report (extended styles in
/// particular). This scans only already-tracked HWNDs, never `EnumWindows`.
const RECONCILE_INTERVAL_MS: u32 = 250;
/// One reconciliation tick in 16 (4 s) runs the full eligibility decision on every window.
const RECONCILE_FULL_EVERY: u32 = 16;
/// Two consecutive misses prevent a one-tick transient style from dropping a legitimate window.
const RECONCILE_MISSES_REQUIRED: u8 = 2;
/// Stable thread-timer ID (`LOOF` in ASCII) used to distinguish reconciliation from debounce.
const RECONCILE_TIMER_ID: usize = 0x4C4F_4F46;
const WM_WINEVENT_DRAIN: u32 = WM_APP + 0x32;
const WINEVENT_MAILBOX_CAPACITY: usize = 512;

#[derive(Clone, Copy)]
struct RawWinEvent {
    event: u32,
    hwnd: i64,
}

struct WinEventMailbox {
    events: VecDeque<RawWinEvent>,
    overflowed: bool,
    wake_posted: bool,
}

impl WinEventMailbox {
    fn new() -> Self {
        Self {
            events: VecDeque::with_capacity(WINEVENT_MAILBOX_CAPACITY),
            overflowed: false,
            wake_posted: false,
        }
    }

    fn push(&mut self, event: RawWinEvent) {
        if self.events.len() < WINEVENT_MAILBOX_CAPACITY {
            self.events.push_back(event);
            return;
        }
        if let Some(slot) = self
            .events
            .iter_mut()
            .find(|queued| queued.hwnd == event.hwnd && queued.event == event.event)
        {
            *slot = event;
        } else {
            self.overflowed = true;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DepartureAction {
    Keep,
    Minimized,
    Remove,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ForegroundTransition {
    Select,
    Preserve,
    Clear,
}

/// Normalized event emitted to the subscriber (the core, which maps it to IPC).
#[derive(Debug, Clone)]
pub enum WindowEvent {
    /// An eligible window appeared.
    Added(WindowInfo),
    /// A tracked window disappeared (emitted **after** debounce).
    Removed { id: i64, title: String },
    /// Focus moved to a tracked window.
    Focused { id: i64, title: String },
    /// Focus moved outside the eligible taskbar-window set.
    FocusCleared,
    /// A tracked window's title changed.
    TitleChanged { id: i64, old: String, new: String },
    /// Minimized (`true`) or restored (`false`).
    Minimized { id: i64, minimized: bool },
    /// Maximized (`true`) or restored to a non-maximized state (`false`).
    Maximized { id: i64, maximized: bool },
    /// The window moved to another monitor (device name). Emitted **only** when tracking is enabled
    /// (`track_monitors`) and the monitor actually changes; moving within one monitor emits nothing.
    MonitorChanged { id: i64, monitor: String },
}

type EventSink = Box<dyn FnMut(WindowEvent)>;

thread_local! {
    /// Current state: `id → last known title`, eligible windows only.
    static STATE: RefCell<HashMap<i64, String>> = RefCell::new(HashMap::new());
    /// `id → known monitor` for tracked windows. Empty when tracking is disabled.
    static MONITORS: RefCell<HashMap<i64, String>> = RefCell::new(HashMap::new());
    /// `id → maximized` for tracked windows. Geometry events update this without polling.
    static MAXIMIZED: RefCell<HashMap<i64, bool>> = RefCell::new(HashMap::new());
    /// Whether to track each window's monitor. If no dock requests it, no `MonitorFromWindow` calls
    /// are made during moves, so the default case pays nothing.
    static TRACK_MONITORS: Cell<bool> = const { Cell::new(false) };
    /// Deferred removals (`id → (title, deadline tick)`), canceled if the window reappears before its
    /// deadline. Each entry carries its OWN deadline so a removal deferred just before a shared timer
    /// fires still gets the full debounce instead of being flushed with ~0 ms.
    static PENDING_REMOVED: RefCell<HashMap<i64, (String, Instant)>> = RefCell::new(HashMap::new());
    /// Consecutive reconciliation misses per tracked HWND. Raycast changes `TOOLWINDOW` silently
    /// after use; requiring two misses filters that change without reacting to a transient tick.
    static RECONCILE_MISSES: RefCell<HashMap<i64, u8>> = RefCell::new(HashMap::new());
    /// Armed debounce timer ID (0 = none).
    static TIMER: Cell<usize> = const { Cell::new(0) };
    /// PIDs of our own surfaces to ignore (never listed).
    static EXCLUDE: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
    /// Event sink installed by [`run`].
    static SINK: RefCell<Option<EventSink>> = const { RefCell::new(None) };
    /// Raw callback mailbox; enrichment and sink calls happen only in the pump loop.
    static MAILBOX: RefCell<WinEventMailbox> = RefCell::new(WinEventMailbox::new());
    static PUMP_THREAD_ID: Cell<u32> = const { Cell::new(0) };
}

/// Starts tracking: adopts the state seeded by the caller, installs hooks, **catches up** with
/// changes since seeding, then pumps messages **indefinitely** (run it on a dedicated core thread).
/// `on_event` receives every event on that thread.
///
/// `seed`: windows **already known to the caller** from its initial enumeration. Tracking does not
/// independently enumerate a competing state. Historically it did, so a window appearing between
/// the two enumerations (initialization can spend **seconds** extracting cold icons exactly while
/// apps start in bursts at session boot) was **silently absorbed**: known to tracking, unknown to
/// the dock, never emitted as `Added`, and focus could not repair it because `ensure_present`
/// believed it was present. One shared reference state closes that gap; the post-hook
/// **catch-up** below closes the other gap (a window appearing before hook installation, whose
/// `SHOW` was lost).
///
/// `track_monitors`: track each window's monitor and emit [`WindowEvent::MonitorChanged`]. The
/// hooks already receive `EVENT_OBJECT_LOCATIONCHANGE` (`0x800B`) for the maximized state, so
/// tracking adds no hook, only one `MonitorFromWindow` call per tracked window move. It remains optional: without a `this_monitor` dock, even that call is skipped
/// during drags.
pub fn run(
    exclude_pids: &[u32],
    track_monitors: bool,
    seed: &[crate::WindowInfo],
    on_event: impl FnMut(WindowEvent) + 'static,
    should_stop: impl Fn() -> bool,
    mut on_tick: impl FnMut(),
) {
    PUMP_THREAD_ID.with(|thread| thread.set(unsafe { GetCurrentThreadId() }));
    EXCLUDE.with(|e| *e.borrow_mut() = exclude_pids.to_vec());
    TRACK_MONITORS.with(|t| t.set(track_monitors));
    STATE.with(|s| {
        MONITORS.with(|m| {
            let mut map = s.borrow_mut();
            let mut mons = m.borrow_mut();
            for w in seed {
                if track_monitors {
                    mons.insert(w.id, w.monitor.clone());
                }
                map.insert(w.id, w.title.clone());
            }
        });
    });
    MAXIMIZED.with(|states| {
        *states.borrow_mut() = seed
            .iter()
            .map(|window| (window.id, window.maximized))
            .collect();
    });
    SINK.with(|s| *s.borrow_mut() = Some(Box::new(on_event)));

    // SAFETY: `WINEVENT_OUTOFCONTEXT` invokes the callback in our process on this thread; hmod=None.
    // Only the handled events: every out-of-context event wakes this thread, and the full
    // `0x8001..=0x8018` range also carried value, state, focus and selection changes from every
    // app, dropped right after the wake-up.
    let hooks: Vec<HWINEVENTHOOK> = HOOKED_EVENTS
        .iter()
        .map(|&(min, max)| unsafe {
            SetWinEventHook(
                min,
                max,
                None,
                Some(win_event_proc),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        })
        .collect();

    // Catch-up: hooks are installed, so enumerate ONCE and emit the difference from the seed. A
    // window that appeared between caller seeding and now emits `Added` (its `SHOW` preceded the
    // hooks); a disappeared window emits `Removed`. A window appearing DURING catch-up is observed
    // twice (enumeration + queued `SHOW`), but `ensure_present` is idempotent and absorbs it.
    crate::watch_trace::measure("catch-up", || catch_up(exclude_pids, track_monitors));

    // WinEvent has no notification for every eligibility property. Raycast, for example, becomes
    // an ordinary window while in use and silently restores `TOOLWINDOW` afterward. A lightweight
    // reconciliation of tracked HWNDs is therefore the only generic convergence mechanism.
    // SAFETY: thread timer (hwnd None), serviced by the message pump below.
    let reconcile_timer =
        unsafe { SetTimer(None, RECONCILE_TIMER_ID, RECONCILE_INTERVAL_MS, None) };

    // SAFETY: standard message pump; WinEvents arrive through the callback and debounce deadlines
    // through `WM_TIMER` (thread timer).
    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.message == WM_WINEVENT_DRAIN {
                watch_trace::wake(Wake::Drain);
                watch_trace::measure("drain", drain_winevents);
                continue;
            }
            if msg.message == WM_TIMER {
                on_tick();
                if should_stop() {
                    break;
                }
                if reconcile_timer != 0 && msg.wParam.0 == reconcile_timer {
                    watch_trace::wake(Wake::Reconcile);
                    watch_trace::measure("reconcile", reconcile_tracked_windows);
                } else if TIMER.with(Cell::get) == msg.wParam.0 {
                    watch_trace::wake(Wake::Removal);
                    watch_trace::measure("removal flush", flush_pending_removals);
                } else {
                    watch_trace::wake(Wake::Other(msg.message));
                }
                watch_trace::report_if_due();
                continue;
            }
            watch_trace::wake(Wake::Other(msg.message));
            watch_trace::measure("other messages", || {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            });
        }
        if reconcile_timer != 0 {
            let _ = KillTimer(None, reconcile_timer);
        }
        for hook in hooks {
            let _ = UnhookWinEvent(hook);
        }
    }
    SINK.with(|sink| *sink.borrow_mut() = None);
    STATE.with(|state| state.borrow_mut().clear());
    MONITORS.with(|monitors| monitors.borrow_mut().clear());
    MAXIMIZED.with(|states| states.borrow_mut().clear());
}

/// Reconciles state with a fresh enumeration after hooks are installed (closing the startup
/// race). Emits `Added` for unknown windows and `Removed` for disappeared ones, directly and
/// without debounce: an enumeration is an observation, not HIDE→SHOW churn to absorb.
fn catch_up(exclude_pids: &[u32], track_monitors: bool) {
    let fresh = crate::taskbar_windows(exclude_pids);
    let mut events = Vec::new();
    STATE.with(|s| {
        MONITORS.with(|m| {
            let mut map = s.borrow_mut();
            let mut mons = m.borrow_mut();
            let alive: std::collections::HashSet<i64> = fresh.iter().map(|w| w.id).collect();
            map.retain(|id, title| {
                let keep = alive.contains(id);
                if !keep {
                    mons.remove(id);
                    MAXIMIZED.with(|states| {
                        states.borrow_mut().remove(id);
                    });
                    events.push(WindowEvent::Removed {
                        id: *id,
                        title: title.clone(),
                    });
                }
                keep
            });
            for w in fresh {
                match map.entry(w.id) {
                    std::collections::hash_map::Entry::Vacant(entry) => {
                        if track_monitors {
                            mons.insert(w.id, w.monitor.clone());
                        }
                        entry.insert(w.title.clone());
                        MAXIMIZED.with(|states| {
                            states.borrow_mut().insert(w.id, w.maximized);
                        });
                        events.push(WindowEvent::Added(w));
                    }
                    std::collections::hash_map::Entry::Occupied(mut entry) => {
                        if entry.get() != &w.title {
                            events.push(WindowEvent::TitleChanged {
                                id: w.id,
                                old: entry.get().clone(),
                                new: w.title.clone(),
                            });
                            entry.insert(w.title.clone());
                        }
                        if track_monitors
                            && mons.get(&w.id).is_none_or(|monitor| monitor != &w.monitor)
                        {
                            mons.insert(w.id, w.monitor.clone());
                            events.push(WindowEvent::MonitorChanged {
                                id: w.id,
                                monitor: w.monitor.clone(),
                            });
                        }
                        events.push(WindowEvent::Minimized {
                            id: w.id,
                            minimized: w.minimized,
                        });
                        let maximized_changed = MAXIMIZED.with(|states| {
                            states.borrow_mut().insert(w.id, w.maximized) != Some(w.maximized)
                        });
                        if maximized_changed {
                            events.push(WindowEvent::Maximized {
                                id: w.id,
                                maximized: w.maximized,
                            });
                        }
                        if w.focused {
                            events.push(WindowEvent::Focused {
                                id: w.id,
                                title: w.title.clone(),
                            });
                        }
                    }
                }
            }
        });
    });
    emit(events);
}

/// Event ranges handled by [`diff`], each hooked separately.
const HOOKED_EVENTS: [(u32, u32); 5] = [
    (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
    (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
    (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE),
    (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_NAMECHANGE),
    (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
];

extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    let kept = id_object == OBJID_WINDOW && id_child == CHILDID_SELF && !hwnd.0.is_null();
    // Only the tracer reads (and empties) this census: counted without it, the map grew for as long
    // as the core ran. `try_with`/`try_borrow_mut`: a callback never panics, whatever the state of
    // the thread.
    if !kept && trace_frames_enabled() {
        let _ = DROPPED.try_with(|dropped| {
            if let Ok(mut dropped) = dropped.try_borrow_mut() {
                let count = dropped.entry((event, hwnd.0 as i64)).or_default();
                *count = count.saturating_add(1);
            }
        });
    }
    watch_trace::winevent(kept);
    if !kept {
        return;
    }
    // Every minimize flies into the application's icon, whoever asked for it: the flight
    // starts here, ahead of the queue, as the window has just gone.
    match event {
        EVENT_SYSTEM_MINIMIZESTART => crate::flight::minimized(hwnd.0 as i64),
        EVENT_SYSTEM_MINIMIZEEND => crate::flight::restored(hwnd.0 as i64),
        _ => {}
    }
    let should_wake = MAILBOX
        .try_with(|mailbox| {
            if let Ok(mut mailbox) = mailbox.try_borrow_mut() {
                mailbox.push(RawWinEvent {
                    event,
                    hwnd: hwnd.0 as i64,
                });
                let should_wake = !mailbox.wake_posted;
                mailbox.wake_posted = true;
                should_wake
            } else {
                false
            }
        })
        .unwrap_or(false);
    let thread = PUMP_THREAD_ID.try_with(Cell::get).unwrap_or(0);
    if should_wake && thread != 0 {
        let _ = unsafe {
            PostThreadMessageW(
                thread,
                WM_WINEVENT_DRAIN,
                Default::default(),
                Default::default(),
            )
        };
    }
}

thread_local! {
    static RECONCILE_TICK: Cell<u32> = const { Cell::new(0) };
    /// Diagnostic: events discarded at the hook's entry, by type and object.
    static DROPPED: RefCell<HashMap<(u32, i64), u32>> = RefCell::new(HashMap::new());
}

/// Whether the event census of [`trace_events`] runs (`LOOF_TRACE_FRAMES`).
fn trace_frames_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("LOOF_TRACE_FRAMES").is_some())
}

/// Diagnostic (`LOOF_TRACE_FRAMES`): every 5 s, events received by type and root
/// window, most frequent first.
fn trace_events(events: &[RawWinEvent]) {
    type Counts = (Option<Instant>, HashMap<(u32, i64), u32>);
    thread_local! {
        static COUNTS: RefCell<Counts> = RefCell::new((None, HashMap::new()));
    }
    if !trace_frames_enabled() {
        return;
    }
    COUNTS.with(|counts| {
        let mut counts = counts.borrow_mut();
        for raw in events {
            *counts.1.entry((raw.event, raw.hwnd)).or_default() += 1;
        }
        let since = *counts.0.get_or_insert_with(Instant::now);
        if since.elapsed() < Duration::from_secs(5) {
            return;
        }
        let mut top: Vec<_> = counts.1.drain().collect();
        top.sort_by(|a, b| b.1.cmp(&a.1));
        let top: Vec<String> = top
            .iter()
            .take(6)
            .map(|((event, hwnd), n)| {
                let window = HWND(*hwnd as *mut core::ffi::c_void);
                let title = window_text(window);
                let pid = crate::filter::pid_of(window);
                format!(
                    "{event:#06x} {hwnd:#x} pid {pid} \"{title}\" {:.1}/s",
                    *n as f32 / 5.0
                )
            })
            .collect();
        eprintln!("[winsys::watch] events: {}", top.join(" ; "));
        let mut dropped: Vec<_> = DROPPED.with(|d| d.borrow_mut().drain().collect());
        let total = dropped.iter().map(|(_, n)| *n).sum::<u32>() as f32 / 5.0;
        dropped.sort_by(|a, b| b.1.cmp(&a.1));
        let dropped: Vec<String> = dropped
            .iter()
            .take(6)
            .map(|((event, hwnd), n)| {
                let root = unsafe { GetAncestor(HWND(*hwnd as *mut core::ffi::c_void), GA_ROOT) };
                format!(
                    "{event:#06x} {hwnd:#x} \"{}\" {:.1}/s",
                    window_text(root),
                    *n as f32 / 5.0
                )
            })
            .collect();
        eprintln!(
            "[winsys::watch] discarded ({total:.1}/s): {}",
            dropped.join(" ; ")
        );
        counts.0 = Some(Instant::now());
    });
}

fn drain_winevents() {
    let (events, overflowed) = MAILBOX.with(|mailbox| {
        let mut mailbox = mailbox.borrow_mut();
        let events = mailbox.events.drain(..).collect::<Vec<_>>();
        let overflowed = std::mem::take(&mut mailbox.overflowed);
        mailbox.wake_posted = false;
        (events, overflowed)
    });
    trace_events(&events);
    watch_trace::drained(events.len());
    for raw in events {
        let raw_hwnd = HWND(raw.hwnd as *mut core::ffi::c_void);
        // Normalize outside the callback. For a destroyed window `GA_ROOT` may return NULL, so keep
        // the copied raw HWND. Preserve whether the event targeted that root: Chromium/Steam can
        // destroy a child while the live root remains fully eligible, and normalizing first would
        // otherwise turn that child event into a false root departure.
        let top = unsafe { GetAncestor(raw_hwnd, GA_ROOT) };
        let event_targets_root = top.0.is_null() || top == raw_hwnd;
        let hwnd = if top.0.is_null() { raw_hwnd } else { top };
        emit(diff(raw.event, hwnd, event_targets_root));
    }
    if overflowed {
        let exclude = EXCLUDE.with(|exclude| exclude.borrow().clone());
        let track_monitors = TRACK_MONITORS.with(Cell::get);
        watch_trace::measure("· catch-up (mailbox full)", || {
            catch_up(&exclude, track_monitors)
        });
        eprintln!("[winsys::watch] mailbox full → full reconciliation done");
    }
}

fn diff(event: u32, hwnd: HWND, event_targets_root: bool) -> Vec<WindowEvent> {
    let key = hwnd.0 as i64;
    let exclude = EXCLUDE.with(|e| e.borrow().clone());
    let decision = watch_trace::measure("· decision", || window_decision(hwnd, &exclude));
    let eligible = decision.is_included();
    let foreground = foreground_transition(&decision);
    if !should_reconcile_remove(&decision) {
        clear_reconcile_miss(key);
    }
    let mut out = Vec::new();
    if event == EVENT_SYSTEM_FOREGROUND && foreground == ForegroundTransition::Clear {
        out.push(WindowEvent::FocusCleared);
    }

    STATE.with(|s| {
        let mut map = s.borrow_mut();
        // Continuous re-evaluation (T17ter): a LISTED window that becomes ineligible enters deferred
        // removal on any event that exposes it. Apps change styles after the fact (Raycast restores
        // `WS_EX_TOOLWINDOW`/`NOACTIVATE` when dismissed; without this, its dock entry remained
        // forever). Departure events (HIDE/CLOAKED/DESTROY) keep their own minimize/removal logic,
        // and cloaking alone does not remove a window: a minimized packaged app is cloaked (the
        // gray area) and must remain listed. Debounce absorbs transient states.
        if map.contains_key(&key)
            && !matches!(
                event,
                EVENT_OBJECT_HIDE | EVENT_OBJECT_CLOAKED | EVENT_OBJECT_DESTROY
            )
            && matches!(&decision, Decision::Exclude(r) if *r != "cloaked")
        {
            let title = map[&key].clone();
            defer_removal(key, title);
            return;
        }
        match event {
            EVENT_SYSTEM_FOREGROUND => {
                if foreground == ForegroundTransition::Select {
                    cancel_pending_removal(key);
                    ensure_present(&mut map, hwnd, key, &exclude, &mut out);
                    if let Some(title) = map.get(&key) {
                        out.push(WindowEvent::Focused {
                            id: key,
                            title: title.clone(),
                        });
                    }
                }
            }
            EVENT_OBJECT_SHOW | EVENT_OBJECT_UNCLOAKED | EVENT_SYSTEM_MINIMIZEEND => {
                if eligible {
                    cancel_pending_removal(key);
                    ensure_present(&mut map, hwnd, key, &exclude, &mut out);
                    if event == EVENT_SYSTEM_MINIMIZEEND {
                        out.push(WindowEvent::Minimized {
                            id: key,
                            minimized: false,
                        });
                        // Windows keeps a minimized window as foreground: restoring it raises no
                        // new `EVENT_SYSTEM_FOREGROUND`, while the core cleared its focus when it
                        // was minimized. Without this, its next Dock click focuses instead of
                        // minimizing it again.
                        // SAFETY: read-only queries on the current foreground window.
                        let foreground = unsafe { GetAncestor(GetForegroundWindow(), GA_ROOT) };
                        if foreground == hwnd
                            && let Some(title) = map.get(&key)
                        {
                            out.push(WindowEvent::Focused {
                                id: key,
                                title: title.clone(),
                            });
                        }
                    }
                }
            }
            EVENT_OBJECT_HIDE | EVENT_OBJECT_CLOAKED | EVENT_OBJECT_DESTROY => {
                if map.contains_key(&key) {
                    let iconic = event != EVENT_OBJECT_DESTROY && is_iconic(hwnd);
                    match departure_action(event, eligible, iconic, event_targets_root) {
                        DepartureAction::Keep => cancel_pending_removal(key),
                        DepartureAction::Minimized => out.push(WindowEvent::Minimized {
                            id: key,
                            minimized: true,
                        }),
                        DepartureAction::Remove => {
                            let title = map[&key].clone();
                            defer_removal(key, title);
                        }
                    }
                }
            }
            EVENT_SYSTEM_MINIMIZESTART => {
                if map.contains_key(&key) {
                    out.push(WindowEvent::Minimized {
                        id: key,
                        minimized: true,
                    });
                }
            }
            EVENT_OBJECT_NAMECHANGE => {
                if eligible && map.contains_key(&key) {
                    cancel_pending_removal(key);
                    let new = window_text(hwnd);
                    if let Some(old) = map.get_mut(&key)
                        && *old != new
                    {
                        out.push(WindowEvent::TitleChanged {
                            id: key,
                            old: old.clone(),
                            new: new.clone(),
                        });
                        *old = new;
                    }
                }
            }
            // Move/resize. **Very frequent** (one event per drag step): emit only when maximized
            // state or monitor actually changes, otherwise a simple move would republish the
            // complete snapshot at every pixel.
            EVENT_OBJECT_LOCATIONCHANGE => {
                if map.contains_key(&key) {
                    let maximized = is_zoomed(hwnd);
                    let maximized_changed = MAXIMIZED.with(|states| {
                        states.borrow_mut().insert(key, maximized) != Some(maximized)
                    });
                    if maximized_changed {
                        out.push(WindowEvent::Maximized { id: key, maximized });
                    }
                    if TRACK_MONITORS.with(Cell::get) {
                        let now = crate::monitors::device_of_window(key);
                        MONITORS.with(|m| {
                            let mut mons = m.borrow_mut();
                            let changed = mons.get(&key).map(|old| *old != now).unwrap_or(true);
                            if changed && !now.is_empty() {
                                mons.insert(key, now.clone());
                                out.push(WindowEvent::MonitorChanged {
                                    id: key,
                                    monitor: now,
                                });
                            }
                        });
                    }
                }
            }
            _ => {}
        }
    });

    out
}

fn departure_action(
    event: u32,
    eligible: bool,
    iconic: bool,
    event_targets_root: bool,
) -> DepartureAction {
    if event == EVENT_OBJECT_DESTROY {
        return if event_targets_root {
            DepartureAction::Remove
        } else {
            DepartureAction::Keep
        };
    }
    // Chromium may hide a child rendering HWND when its top-level window becomes occluded. The
    // callback normalizes that child to the tracked root. If the root is still eligible, the event
    // does not describe a taskbar-window departure and must not remove its dock entry.
    if eligible {
        return DepartureAction::Keep;
    }
    if iconic {
        return DepartureAction::Minimized;
    }
    DepartureAction::Remove
}

fn ensure_present(
    map: &mut HashMap<i64, String>,
    hwnd: HWND,
    key: i64,
    exclude: &[u32],
    out: &mut Vec<WindowEvent>,
) {
    if map.contains_key(&key) {
        return;
    }
    let info = watch_trace::measure("· classify", || classify(hwnd, exclude));
    if TRACK_MONITORS.with(Cell::get) {
        // Initial monitor; without it the first move would look like a monitor change.
        MONITORS.with(|m| m.borrow_mut().insert(key, info.monitor.clone()));
    }
    MAXIMIZED.with(|states| {
        states.borrow_mut().insert(key, info.maximized);
    });
    map.insert(key, info.title.clone());
    clear_reconcile_miss(key);
    out.push(WindowEvent::Added(info));
}

fn defer_removal(key: i64, title: String) {
    clear_reconcile_miss(key);
    let deadline = Instant::now() + Duration::from_millis(REMOVE_DEBOUNCE_MS as u64);
    PENDING_REMOVED.with(|p| p.borrow_mut().insert(key, (title, deadline)));
    arm_timer();
}

fn arm_timer() {
    TIMER.with(|t| {
        if t.get() == 0 {
            // SAFETY: thread timer (hwnd None); the deadline arrives through `WM_TIMER`.
            let id = unsafe { SetTimer(None, 0, REMOVE_DEBOUNCE_MS, None) };
            t.set(id);
        }
    });
}

fn cancel_pending_removal(key: i64) {
    PENDING_REMOVED.with(|p| p.borrow_mut().remove(&key));
    clear_reconcile_miss(key);
}

fn flush_pending_removals() {
    let now = Instant::now();
    let mut events = Vec::new();
    let mut next_delay: Option<u32> = None;
    STATE.with(|s| {
        PENDING_REMOVED.with(|p| {
            MONITORS.with(|m| {
                let mut map = s.borrow_mut();
                let mut mons = m.borrow_mut();
                // Flush only entries whose own deadline has passed; keep the rest and re-arm for the
                // earliest one so each removal gets its full debounce.
                p.borrow_mut().retain(|key, (title, deadline)| {
                    if now >= *deadline {
                        map.remove(key);
                        mons.remove(key); // prevent the monitor map growing after each closed window
                        MAXIMIZED.with(|states| {
                            states.borrow_mut().remove(key);
                        });
                        clear_reconcile_miss(*key);
                        events.push(WindowEvent::Removed {
                            id: *key,
                            title: title.clone(),
                        });
                        false
                    } else {
                        let remaining =
                            (*deadline - now).as_millis().clamp(1, u32::MAX as u128) as u32;
                        next_delay = Some(next_delay.map_or(remaining, |d: u32| d.min(remaining)));
                        true
                    }
                });
            });
        });
    });
    TIMER.with(|t| {
        let id = t.get();
        if id != 0 {
            // SAFETY: `id` is the timer armed by `defer_removal`.
            let _ = unsafe { KillTimer(None, id) };
            t.set(0);
        }
        // Re-arm for the earliest still-pending deadline, if any.
        if let Some(delay) = next_delay {
            // SAFETY: thread timer (hwnd None); the deadline arrives through `WM_TIMER`.
            let new_id = unsafe { SetTimer(None, 0, delay, None) };
            t.set(new_id);
        }
    });
    emit(events);
}

fn should_reconcile_remove(decision: &Decision) -> bool {
    matches!(decision, Decision::Exclude(reason) if *reason != "cloaked")
}

fn foreground_transition(decision: &Decision) -> ForegroundTransition {
    match decision {
        Decision::Include => ForegroundTransition::Select,
        Decision::ExcludeShell => ForegroundTransition::Preserve,
        Decision::Exclude(_) => ForegroundTransition::Clear,
    }
}

fn clear_reconcile_miss(key: i64) {
    RECONCILE_MISSES.with(|m| m.borrow_mut().remove(&key));
}

fn record_reconcile_decision(misses: &mut HashMap<i64, u8>, key: i64, should_remove: bool) -> bool {
    if !should_remove {
        misses.remove(&key);
        return false;
    }
    let count = misses.entry(key).or_default();
    *count = count.saturating_add(1);
    if *count < RECONCILE_MISSES_REQUIRED {
        return false;
    }
    misses.remove(&key);
    true
}

/// Revalidates only HWNDs already held in `STATE`; this is not an `EnumWindows` discovery poll.
/// Two consecutive misses are required because some apps briefly toggle extended styles during
/// legitimate transitions. Raycast's post-use `TOOLWINDOW` state persists and is removed within
/// at most two ticks.
fn reconcile_tracked_windows() {
    let tracked: Vec<(i64, String)> =
        STATE.with(|s| s.borrow().iter().map(|(k, v)| (*k, v.clone())).collect());
    let known: HashSet<i64> = tracked.iter().map(|(key, _)| *key).collect();
    let mut removals = Vec::new();

    // Each tick only reads visibility and extended styles locally; the full decision queries DWM
    // and sometimes the window itself (cross-process), so it runs on doubt or every few seconds.
    let full = RECONCILE_TICK.with(|tick| {
        let next = tick.get().wrapping_add(1);
        tick.set(next);
        next % RECONCILE_FULL_EVERY == 0
    });
    RECONCILE_MISSES.with(|m| {
        let mut misses = m.borrow_mut();
        misses.retain(|key, _| known.contains(key));
        for (key, title) in tracked {
            let hwnd = HWND(key as *mut core::ffi::c_void);
            let decision = if full || crate::filter::may_have_become_ineligible(hwnd) {
                tracked_window_decision(hwnd)
            } else {
                Decision::Include
            };
            if record_reconcile_decision(&mut misses, key, should_reconcile_remove(&decision)) {
                removals.push((key, title));
            }
        }
    });

    if removals.is_empty() {
        return;
    }
    let mut events = Vec::with_capacity(removals.len());
    STATE.with(|s| {
        MONITORS.with(|m| {
            PENDING_REMOVED.with(|p| {
                let mut map = s.borrow_mut();
                let mut mons = m.borrow_mut();
                let mut pending = p.borrow_mut();
                for (key, _fallback_title) in removals {
                    if let Some(title) = map.remove(&key) {
                        mons.remove(&key);
                        MAXIMIZED.with(|states| {
                            states.borrow_mut().remove(&key);
                        });
                        pending.remove(&key);
                        events.push(WindowEvent::Removed { id: key, title });
                    }
                    // If absent, the event path won on this same thread; do not emit twice.
                }
            });
        });
    });
    emit(events);
}

fn emit(events: Vec<WindowEvent>) {
    if events.is_empty() {
        return;
    }
    SINK.with(|s| {
        if let Some(sink) = s.borrow_mut().as_mut() {
            for ev in events {
                watch_trace::measure("· sink", || sink(ev));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The WinEvent callback never panics: not while its thread holds the mailbox and the
    /// census (a reentrant call), and it only counts discarded events for the tracer, which empties
    /// the census; otherwise the map grew for as long as the core ran.
    #[test]
    fn the_win_event_callback_neither_panics_nor_keeps_what_nobody_reads() {
        const OBJID_CURSOR: i32 = -9;
        let discarded = |count: u32| {
            for _ in 0..count {
                win_event_proc(
                    HWINEVENTHOOK::default(),
                    EVENT_OBJECT_LOCATIONCHANGE,
                    HWND::default(),
                    OBJID_CURSOR,
                    CHILDID_SELF,
                    0,
                    0,
                );
            }
        };
        discarded(3);
        let counted = DROPPED.with(|dropped| dropped.borrow().values().sum::<u32>());
        assert_eq!(counted, if trace_frames_enabled() { 3 } else { 0 });

        // A window event while the thread holds the mailbox and the census: dropped, no panic, and
        // no wake-up posted (the pump thread is not this one).
        let window = HWND(0x1234 as *mut core::ffi::c_void);
        MAILBOX.with(|mailbox| {
            DROPPED.with(|dropped| {
                let _mailbox = mailbox.borrow_mut();
                let _dropped = dropped.borrow_mut();
                discarded(1);
                win_event_proc(
                    HWINEVENTHOOK::default(),
                    EVENT_OBJECT_SHOW,
                    window,
                    OBJID_WINDOW,
                    CHILDID_SELF,
                    0,
                    0,
                );
            })
        });
        assert!(MAILBOX.with(|mailbox| mailbox.borrow().events.is_empty()));
    }

    #[test]
    fn reconciliation_removes_silent_style_changes_but_keeps_cloaked_windows() {
        assert!(!should_reconcile_remove(&Decision::Include));
        assert!(!should_reconcile_remove(&Decision::ExcludeShell));
        assert!(!should_reconcile_remove(&Decision::Exclude("cloaked")));
        assert!(should_reconcile_remove(&Decision::Exclude("tool window")));
        assert!(should_reconcile_remove(&Decision::Exclude("invisible")));
    }

    #[test]
    fn shell_foreground_preserves_the_active_application() {
        assert_eq!(
            foreground_transition(&Decision::Include),
            ForegroundTransition::Select
        );
        assert_eq!(
            foreground_transition(&Decision::ExcludeShell),
            ForegroundTransition::Preserve
        );
        assert_eq!(
            foreground_transition(&Decision::Exclude("desktop")),
            ForegroundTransition::Clear
        );
    }

    #[test]
    fn reconciliation_requires_two_consecutive_misses() {
        let mut misses = HashMap::new();
        assert!(!record_reconcile_decision(&mut misses, 42, true));
        assert!(!record_reconcile_decision(&mut misses, 42, false));
        assert!(!record_reconcile_decision(&mut misses, 42, true));
        assert!(record_reconcile_decision(&mut misses, 42, true));
        assert!(!misses.contains_key(&42));
    }

    #[test]
    fn child_departures_keep_the_root_but_real_root_departures_remove() {
        assert_eq!(
            departure_action(EVENT_OBJECT_HIDE, true, false, true),
            DepartureAction::Keep
        );
        assert_eq!(
            departure_action(EVENT_OBJECT_HIDE, false, true, true),
            DepartureAction::Minimized
        );
        assert_eq!(
            departure_action(EVENT_OBJECT_HIDE, false, false, true),
            DepartureAction::Remove
        );
        assert_eq!(
            departure_action(EVENT_OBJECT_DESTROY, true, false, false),
            DepartureAction::Keep
        );
        assert_eq!(
            departure_action(EVENT_OBJECT_DESTROY, true, false, true),
            DepartureAction::Remove
        );
    }

    #[test]
    fn raw_winevent_mailbox_is_bounded_and_coalesces_duplicate_noise() {
        let mut mailbox = WinEventMailbox::new();
        for hwnd in 0..WINEVENT_MAILBOX_CAPACITY as i64 {
            mailbox.push(RawWinEvent {
                event: EVENT_OBJECT_LOCATIONCHANGE,
                hwnd: hwnd + 1,
            });
        }
        mailbox.push(RawWinEvent {
            event: EVENT_OBJECT_LOCATIONCHANGE,
            hwnd: 1,
        });
        assert_eq!(mailbox.events.len(), WINEVENT_MAILBOX_CAPACITY);
        assert!(!mailbox.overflowed);

        mailbox.push(RawWinEvent {
            event: EVENT_OBJECT_SHOW,
            hwnd: 20_000,
        });
        assert_eq!(mailbox.events.len(), WINEVENT_MAILBOX_CAPACITY);
        assert!(mailbox.overflowed);
    }
}
