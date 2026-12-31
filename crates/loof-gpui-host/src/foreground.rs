//! Full-screen application tracked without polling: two out-of-context WinEvent hooks,
//! delivered by the UI thread's message loop. The first signals each change of the foreground
//! window; the second, re-armed on that window's process, its moves and resizes (a browser's
//! F11, a game switching to borderless full screen). At each signal, each tracked surface knows
//! whether a full-screen window covers its screen, and the task waiting for it is woken. At rest,
//! nothing runs.
//!
//! A full screen stays retained on its screen when the foreground moves to another screen; a third
//! hook, on its process, signals its closing or minimizing.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::task::{Poll, Waker};

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    CHILDID_SELF, EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, EVENT_OBJECT_LOCATIONCHANGE,
    EVENT_OBJECT_SHOW, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZESTART, GetForegroundWindow,
    GetWindowThreadProcessId, OBJID_WINDOW, WINEVENT_OUTOFCONTEXT,
};

/// State of a tracked surface: covered or not, generation and waiting task.
#[derive(Default)]
struct Watch {
    covered: bool,
    generation: u64,
    waker: Option<Waker>,
}

/// Installed hooks: foreground, moves of the foreground process, and closing or hiding of the
/// retained full screens when the foreground is elsewhere.
#[derive(Default)]
struct Hooks {
    foreground: Option<HWINEVENTHOOK>,
    location: Option<(HWINEVENTHOOK, u32)>,
    held: Vec<(HWINEVENTHOOK, u32)>,
}

/// Borderless full-screen window retained on a screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Held {
    pub window: isize,
    pub monitor: isize,
}

/// Full screens retained after a signal. The foreground one prevails on its screen. A full screen
/// already retained stays so as long as it is still a full screen (`still`: open, visible, not
/// minimized, on the same screen) and the foreground has not moved to another window of its
/// screen: a click on another screen (chat, browser) does not put the Bar and the Dock back over
/// the game. `foreground_monitor` is `None` for a foreground window that occupies no screen
/// (the `ForegroundStaging` of an Alt+Tab).
pub fn hold(
    previous: &[Held],
    foreground: Option<Held>,
    foreground_monitor: Option<isize>,
    still: impl Fn(Held) -> bool,
) -> Vec<Held> {
    let mut held: Vec<Held> = foreground.into_iter().collect();
    for &kept in previous {
        let replaced = held
            .iter()
            .any(|current| current.monitor == kept.monitor || current.window == kept.window);
        let displaced = foreground_monitor == Some(kept.monitor);
        if !replaced && !displaced && still(kept) {
            held.push(kept);
        }
    }
    held
}

/// Realignments already done per full-screen window: bounds a window that would reposition itself
/// onto the work area at each move.
const MAX_ALIGNMENTS: u8 = 3;

/// Surfaces that a full-screen application does not cover, as long as it is in the foreground:
/// `fullscreen_saving` setting. Those of its screen sleep, whatever this setting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Saving {
    /// No difference.
    Normal,
    /// Glass recomputed at low frequency.
    #[default]
    Economy,
    /// Glass frozen on its last frame; the modules stay up to date.
    Standby,
}

impl Saving {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "normal" => Some(Self::Normal),
            "economy" => Some(Self::Economy),
            "standby" => Some(Self::Standby),
            _ => None,
        }
    }
}

thread_local! {
    static SAVING: Cell<Saving> = const { Cell::new(Saving::Economy) };
    /// Retained borderless full screens, at most one per screen.
    static HELD: RefCell<Vec<Held>> = const { RefCell::new(Vec::new()) };
    /// Realignments done per retained full-screen window.
    static ALIGNED: RefCell<HashMap<isize, u8>> = RefCell::new(HashMap::new());
    static WATCHED: RefCell<HashMap<isize, Watch>> = RefCell::new(HashMap::new());
    /// Surfaces hidden for lack of a screen: covered, hence at rest (`presence`).
    static ABSENT: RefCell<std::collections::HashSet<isize>> =
        RefCell::new(std::collections::HashSet::new());
    static HOOKS: RefCell<Hooks> = RefCell::new(Hooks::default());
    /// Changes of all the surfaces combined, and the tasks waiting for them.
    static CHANGES: RefCell<(u64, Vec<Waker>)> = const { RefCell::new((0, Vec::new())) };
    /// Surfaces that sit under the windows by choice: a Dock with `on_top = false` (decided
    /// on 2026-11-20). They are not topmost, and that never reads as a full screen in front.
    static UNDER: RefCell<std::collections::HashSet<isize>> =
        RefCell::new(std::collections::HashSet::new());
    /// Those held above the windows for now: all of them while the veil of `Select on desktop`
    /// shows, and the Docks the editor brings out.
    static RAISED: RefCell<(bool, std::collections::HashSet<isize>)> =
        RefCell::new((false, std::collections::HashSet::new()));
}

/// Whether the surface `hwnd` sits under the windows now: by choice, and not held above them.
pub fn is_under(hwnd: isize) -> bool {
    UNDER.with_borrow(|under| under.contains(&hwnd))
        && RAISED.with_borrow(|(all, some)| !*all && !some.contains(&hwnd))
}

/// The surface `hwnd` stays above the windows (`true`, every Bar and the default Dock) or sits under
/// them, just above the desktop, where any window covers it. Applied at once to a surface on screen;
/// a surface covered by a full screen takes its place when it comes back.
pub fn set_on_top(hwnd: isize, on_top: bool) {
    let changed = UNDER.with_borrow_mut(|under| {
        if on_top {
            under.remove(&hwnd)
        } else {
            under.insert(hwnd)
        }
    });
    if changed {
        eprintln!(
            "[loof-gpui-host] surface {hwnd:#x} {}",
            if on_top {
                "stays above the windows"
            } else {
                "sits under the windows"
            }
        );
        take_level(hwnd);
    }
}

/// While the veil of `Select on desktop` shows, every surface under the windows is held above them
/// (topmost), so that it stands above the veil like the others; it goes back under at the end.
pub fn raise_all_under(on: bool) {
    let changed = RAISED.with_borrow_mut(|(all, _)| std::mem::replace(all, on) != on);
    if changed {
        let under: Vec<isize> = UNDER.with_borrow(|under| under.iter().copied().collect());
        under.into_iter().for_each(take_level);
    }
}

/// The editor brings out the surface `hwnd` (`on`), or no more: a surface under the windows is held
/// above them meanwhile, then goes back under.
pub fn hold_up(hwnd: isize, on: bool) {
    let changed = RAISED.with_borrow_mut(|(_, some)| {
        if on {
            some.insert(hwnd)
        } else {
            some.remove(&hwnd)
        }
    });
    if changed && UNDER.with_borrow(|under| under.contains(&hwnd)) {
        take_level(hwnd);
    }
}

/// The surface `hwnd` takes the level it has now, unless a full screen covers it (it stays under
/// it, and takes its level when it comes back) or it is not tracked yet (it takes it then).
fn take_level(hwnd: isize) {
    let tracked = WATCHED.with_borrow(|watched| watched.contains_key(&hwnd));
    if tracked && !is_covered(hwnd) && !ABSENT.with_borrow(|set| set.contains(&hwnd)) {
        crate::fullscreen::yield_to_fullscreen(hwnd, false);
    }
}

/// `fullscreen_saving` setting, at launch and when the core announces another (see [`change_saving`]).
pub fn set_saving(saving: Saving) {
    SAVING.with(|mode| mode.set(saving));
}

/// `fullscreen_saving` setting changed while the shell runs: what follows the mode (the glass
/// of the surfaces, Gloofy, the hidden popups) is woken if the mode that applies now is another.
pub fn change_saving(saving: Saving) {
    let before = self::saving();
    set_saving(saving);
    // The foreground tracking only runs for a mode that needs it.
    watch_saving();
    if self::saving() != before {
        bump();
    }
}

/// Mode to apply now to the uncovered surfaces: `Normal` without a retained full-screen
/// application. Tracked by [`changed`].
pub fn saving() -> Saving {
    if HELD.with_borrow(|held| !held.is_empty()) {
        SAVING.with(Cell::get)
    } else {
        Saving::Normal
    }
}

/// Installs the foreground tracking without a surface to yield: the saving mode alone depends on
/// it.
pub fn watch_saving() {
    if SAVING.with(Cell::get) != Saving::Normal {
        install();
        refresh();
    }
}

/// Is the `hwnd` surface covered by a full-screen application?
pub fn is_covered(hwnd: isize) -> bool {
    WATCHED.with_borrow(|watched| watched.get(&hwnd).is_some_and(|watch| watch.covered))
}

/// Current generation of the changes, all surfaces combined.
pub fn generation() -> u64 {
    CHANGES.with_borrow(|changes| changes.0)
}

/// Waits for a change of any surface after the `seen` generation.
pub fn changed(seen: u64) -> impl std::future::Future<Output = u64> {
    std::future::poll_fn(move |cx| {
        CHANGES.with_borrow_mut(|(generation, wakers)| {
            if *generation != seen {
                Poll::Ready(*generation)
            } else {
                wakers.push(cx.waker().clone());
                Poll::Pending
            }
        })
    })
}

/// Surface hidden for lack of a screen (`presence`): it counts as covered.
pub fn set_absent(hwnd: isize, absent: bool) {
    let changed = ABSENT.with_borrow_mut(|set| {
        if absent {
            set.insert(hwnd)
        } else {
            set.remove(&hwnd)
        }
    });
    if changed {
        refresh();
    }
}

/// Tracks the `hwnd` surface: its state is computed at once, then at each signal.
pub fn watch(hwnd: isize) {
    install();
    WATCHED.with_borrow_mut(|watched| {
        watched.entry(hwnd).or_default();
    });
    refresh();
}

/// Stops tracking the `hwnd` surface, whose window goes: a surface a preview brought leaves
/// while the host runs, and Windows may give its handle to a later window, which must not inherit
/// its state (absent, under the windows, held up). The task waiting on it wakes and reads `None`.
pub fn forget(hwnd: isize) {
    let waker = WATCHED
        .with_borrow_mut(|watched| watched.remove(&hwnd))
        .and_then(|watch| watch.waker);
    ABSENT.with_borrow_mut(|set| set.remove(&hwnd));
    UNDER.with_borrow_mut(|under| under.remove(&hwnd));
    RAISED.with_borrow_mut(|(_, some)| some.remove(&hwnd));
    if let Some(waker) = waker {
        waker.wake();
    }
}

/// Waits for a change of the state of the `hwnd` surface after the `seen` generation; returns the
/// state (covered by a full-screen application) and its generation, or `None` once the surface is
/// no longer tracked ([`forget`]).
pub fn covered_changed(
    hwnd: isize,
    seen: u64,
) -> impl std::future::Future<Output = Option<(bool, u64)>> {
    std::future::poll_fn(move |cx| {
        WATCHED.with_borrow_mut(|watched| {
            let Some(watch) = watched.get_mut(&hwnd) else {
                return Poll::Ready(None);
            };
            if watch.generation != seen {
                Poll::Ready(Some((watch.covered, watch.generation)))
            } else {
                watch.waker = Some(cx.waker().clone());
                Poll::Pending
            }
        })
    })
}

/// Wakes the tasks waiting for a change, all surfaces combined.
fn bump() {
    let wakers = CHANGES.with_borrow_mut(|(generation, wakers)| {
        *generation += 1;
        std::mem::take(wakers)
    });
    wakers.into_iter().for_each(Waker::wake);
}

/// New state of the `hwnd` surface: the task waiting for it is woken if it changes. Returns
/// `true` if it changed.
fn set(hwnd: isize, covered: bool) -> bool {
    let (changed, waker) = WATCHED.with_borrow_mut(|watched| {
        let watch = watched.entry(hwnd).or_default();
        if watch.covered == covered {
            return (false, None);
        }
        watch.covered = covered;
        watch.generation += 1;
        (true, watch.waker.take())
    });
    if let Some(waker) = waker {
        waker.wake();
    }
    if changed {
        bump();
    }
    changed
}

/// Realigns once more, within the [`MAX_ALIGNMENTS`] limit, the foreground full screen
/// offset by a reservation.
fn align(window: isize, detected: &crate::fullscreen::Detected) {
    let Some((dx, dy)) = detected.geometry.origin_correction() else {
        return;
    };
    let count = ALIGNED.with_borrow(|aligned| aligned.get(&window).copied().unwrap_or(0));
    if count >= MAX_ALIGNMENTS {
        log_once(
            window,
            format!("alignment abandoned after {MAX_ALIGNMENTS} attempts ({dx:+},{dy:+})"),
        );
        return;
    }
    let geometry = &detected.geometry;
    match crate::fullscreen::align_to_monitor(window, detected) {
        Some(_) => {
            ALIGNED.with_borrow_mut(|aligned| aligned.insert(window, count + 1));
            eprintln!(
                "[loof-gpui-host] offset fullscreen window: moved back to the origin of its monitor \
                 ({dx:+},{dy:+}); monitor {}, work area {} ({})",
                crate::fullscreen::show_rect(geometry.monitor),
                crate::fullscreen::show_rect(geometry.work_area),
                crate::fullscreen::describe_foreground()
            );
        }
        None => log_once(
            window,
            format!("alignment refused by Windows ({dx:+},{dy:+}): elevated process?"),
        ),
    }
}

thread_local! {
    /// Last diagnostic line written per foreground window: the same decision is only logged once,
    /// without repeating at each move.
    static LOGGED: RefCell<Option<(isize, String)>> = const { RefCell::new(None) };
}

/// Diagnostic line on the `window` foreground window, written only if it changes.
fn log_once(window: isize, decision: String) {
    let fresh = LOGGED.with_borrow_mut(|logged| {
        let entry = Some((window, decision.clone()));
        if *logged == entry {
            false
        } else {
            *logged = entry;
            true
        }
    });
    if fresh {
        eprintln!(
            "[loof-gpui-host] foreground {window:#x}: {decision} ({})",
            crate::fullscreen::describe_foreground()
        );
    }
}

/// Candidate full screen discarded: one line, with the reason and the geometry read, to settle
/// the next attempt.
fn log_rejection(
    window: isize,
    rejection: crate::fullscreen::Rejection,
    geometry: Option<crate::fullscreen::Geometry>,
) {
    use crate::fullscreen::show_rect;
    let Some(geometry) = geometry else {
        // Invisible, minimized or unreadable window: only if it was retained just before.
        if is_held(window) {
            log_once(
                window,
                format!("fullscreen rejected: {}", rejection.describe()),
            );
        }
        return;
    };
    if !crate::fullscreen::worth_logging(&geometry) {
        return;
    }
    log_once(
        window,
        format!(
            "fullscreen candidate rejected: {}; frame {}, monitor {}, work area {}",
            rejection.describe(),
            show_rect(geometry.frame),
            show_rect(geometry.monitor),
            show_rect(geometry.work_area)
        ),
    );
}

/// Recomputes the state of each tracked surface from the foreground window and the retained full
/// screens.
fn refresh() {
    use crate::fullscreen::Foreground;
    let foreground = match crate::fullscreen::foreground_verdict() {
        Foreground::Fullscreen(window, detected) => {
            use crate::fullscreen::show_rect;
            let geometry = &detected.geometry;
            log_once(
                window,
                format!(
                    "fullscreen recognized; frame {}, monitor {}, work area {}",
                    show_rect(geometry.frame),
                    show_rect(geometry.monitor),
                    show_rect(geometry.work_area)
                ),
            );
            align(window, &detected);
            Some(Held {
                window,
                monitor: detected.monitor.0 as isize,
            })
        }
        Foreground::Rejected(window, rejection, geometry) => {
            log_rejection(window, rejection, geometry);
            None
        }
        Foreground::None => None,
    };
    let previous = HELD.with_borrow(Clone::clone);
    let held = hold(
        &previous,
        foreground,
        crate::fullscreen::foreground_monitor(),
        |kept| {
            crate::fullscreen::window_fullscreen(kept.window)
                .is_some_and(|now| now.monitor.0 as isize == kept.monitor)
        },
    );
    if held != previous {
        ALIGNED.with_borrow_mut(|aligned| {
            aligned.retain(|window, _| held.iter().any(|kept| kept.window == *window))
        });
        HELD.with_borrow_mut(|current| current.clone_from(&held));
        follow_held(&held);
        bump();
        eprintln!(
            "[loof-gpui-host] fullscreen windows held: {} ({})",
            if held.is_empty() {
                "none".to_owned()
            } else {
                held.iter()
                    .map(|kept| format!("{:#x} on monitor {:#x}", kept.window, kept.monitor))
                    .collect::<Vec<_>>()
                    .join(", ")
            },
            crate::fullscreen::describe_foreground()
        );
    }
    let surfaces: Vec<isize> = WATCHED.with_borrow(|watched| watched.keys().copied().collect());
    for hwnd in surfaces {
        let absent = ABSENT.with_borrow(|set| set.contains(&hwnd));
        let monitor = crate::fullscreen::monitor_of(hwnd).0 as isize;
        let covered = absent || held.iter().any(|kept| kept.monitor == monitor);
        if set(hwnd, covered) {
            eprintln!(
                "[loof-gpui-host] surface {hwnd:#x} {} ({})",
                match (covered, absent) {
                    (true, true) => "idle: monitor absent",
                    (true, false) => "yields the foreground to the fullscreen",
                    (false, _) => "takes the foreground back",
                },
                crate::fullscreen::describe_foreground()
            );
        } else if !covered && is_under(hwnd) {
            // Under the windows by choice: it rides on the desktop, which `Show desktop` raises.
            crate::fullscreen::yield_to_fullscreen(hwnd, false);
        } else if !covered && let Some(lost) = crate::fullscreen::ensure_topmost(hwnd) {
            log_restored(hwnd, lost);
        } else if covered && !absent && crate::fullscreen::ensure_yielded(hwnd) {
            eprintln!(
                "[loof-gpui-host] surface {hwnd:#x} raised over the fullscreen: yields again ({})",
                crate::fullscreen::describe_foreground()
            );
        }
    }
}

/// The pointer entered an uncovered surface: whatever buried it since the last foreground signal,
/// the user is reaching for it, so it takes the foreground back.
pub fn pointer_entered(hwnd: isize) {
    let tracked = WATCHED.with_borrow(|watched| watched.contains_key(&hwnd));
    if !tracked
        || is_covered(hwnd)
        || is_under(hwnd)
        || ABSENT.with_borrow(|set| set.contains(&hwnd))
    {
        return;
    }
    if let Some(lost) = crate::fullscreen::ensure_topmost(hwnd) {
        log_restored(hwnd, lost);
    }
}

fn log_restored(hwnd: isize, lost: crate::fullscreen::Lost) {
    use crate::fullscreen::Lost;
    let cause = match lost {
        Lost::Topmost => "no longer topmost".to_owned(),
        Lost::Buried(window) => {
            let mut class = [0u16; 128];
            // SAFETY: class read of a window that may vanish meanwhile (empty name then).
            let length = unsafe {
                windows::Win32::UI::WindowsAndMessaging::GetClassNameW(
                    windows::Win32::Foundation::HWND(window as *mut _),
                    &mut class,
                )
            }
            .max(0) as usize;
            format!(
                "topmost but under window {window:#x} [{}] pid {}",
                String::from_utf16_lossy(&class[..length]),
                crate::fullscreen::process_of(window)
            )
        }
    };
    eprintln!(
        "[loof-gpui-host] surface {hwnd:#x} was no longer in the foreground ({cause}): {} ({})",
        if crate::native::is_topmost(hwnd) {
            "restored"
        } else {
            "still out of it"
        },
        crate::fullscreen::describe_foreground()
    );
}

/// Session unlocked, resume from sleep, screen changed: the foreground signal may have been
/// missed (secure desktop, lock screen). The state of each surface is recomputed.
pub fn recheck(reason: &str) {
    if HOOKS.with_borrow(|hooks| hooks.foreground.is_none()) {
        return;
    }
    eprintln!("[loof-gpui-host] foreground rechecked: {reason}");
    follow_foreground_process();
    refresh();
}

fn install() {
    HOOKS.with_borrow_mut(|hooks| {
        if hooks.foreground.is_none() {
            // SAFETY: out-of-context hook, called back on this thread by its message loop.
            let hook = unsafe {
                SetWinEventHook(
                    EVENT_SYSTEM_FOREGROUND,
                    EVENT_SYSTEM_FOREGROUND,
                    None,
                    Some(on_event),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT,
                )
            };
            hooks.foreground = (!hook.is_invalid()).then_some(hook);
        }
    });
    follow_foreground_process();
}

/// Re-arms the moves hook on the process of the foreground window: the other windows of the
/// system do not wake the host.
fn follow_foreground_process() {
    // SAFETY: Win32 state reads.
    let pid = unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
        pid
    };
    HOOKS.with_borrow_mut(|hooks| {
        if hooks.location.is_some_and(|(_, current)| current == pid) {
            return;
        }
        if let Some((hook, _)) = hooks.location.take() {
            // SAFETY: hook installed by this module.
            let _ = unsafe { UnhookWinEvent(hook) };
        }
        if pid == 0 {
            return;
        }
        // SAFETY: out-of-context hook limited to the `pid` process.
        let hook = unsafe {
            SetWinEventHook(
                EVENT_OBJECT_LOCATIONCHANGE,
                EVENT_OBJECT_LOCATIONCHANGE,
                None,
                Some(on_event),
                pid,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        };
        if !hook.is_invalid() {
            hooks.location = Some((hook, pid));
        }
    });
}

/// Re-arms the close, hide and minimize hooks on the processes of the retained full screens:
/// closed from another screen, the game gives the room back without waiting for a change of
/// foreground.
fn follow_held(held: &[Held]) {
    let mut pids: Vec<u32> = held
        .iter()
        .map(|kept| crate::fullscreen::process_of(kept.window))
        .filter(|pid| *pid != 0)
        .collect();
    pids.sort_unstable();
    pids.dedup();
    HOOKS.with_borrow_mut(|hooks| {
        let mut current: Vec<u32> = hooks.held.iter().map(|(_, pid)| *pid).collect();
        current.sort_unstable();
        current.dedup();
        if current == pids {
            return;
        }
        for (hook, _) in hooks.held.drain(..) {
            // SAFETY: hook installed by this module.
            let _ = unsafe { UnhookWinEvent(hook) };
        }
        for pid in pids {
            for (min, max) in [
                (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE),
                (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZESTART),
            ] {
                // SAFETY: out-of-context hook limited to the `pid` process.
                let hook = unsafe {
                    SetWinEventHook(
                        min,
                        max,
                        None,
                        Some(on_event),
                        pid,
                        0,
                        WINEVENT_OUTOFCONTEXT,
                    )
                };
                if !hook.is_invalid() {
                    hooks.held.push((hook, pid));
                }
            }
        }
    });
}

/// Window retained as a full screen.
fn is_held(hwnd: isize) -> bool {
    HELD.with_borrow(|held| held.iter().any(|kept| kept.window == hwnd))
}

unsafe extern "system" fn on_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    _thread: u32,
    _time: u32,
) {
    let held_event = matches!(
        event,
        EVENT_OBJECT_DESTROY | EVENT_OBJECT_SHOW | EVENT_OBJECT_HIDE | EVENT_SYSTEM_MINIMIZESTART
    );
    if held_event {
        // Retained window closed, hidden or minimized; everything else in the process is ignored.
        if object == OBJID_WINDOW.0
            && child == CHILDID_SELF as i32
            && event != EVENT_OBJECT_SHOW
            && is_held(hwnd.0 as isize)
        {
            crate::frame_trace::wake("held fullscreen closed");
            refresh();
        }
        return;
    }
    crate::frame_trace::wake(if event == EVENT_SYSTEM_FOREGROUND {
        "foreground"
    } else {
        "foreground move"
    });
    if event == EVENT_SYSTEM_FOREGROUND {
        follow_foreground_process();
    } else if object != OBJID_WINDOW.0
        || child != CHILDID_SELF as i32
        // SAFETY: Win32 state read.
        || hwnd != unsafe { GetForegroundWindow() }
    {
        // Cursor, caret or background window of the same process: no effect.
        return;
    }
    refresh();
}

/// WinEvent hooks in place, for the tracer's census.
pub fn hook_count() -> usize {
    HOOKS.with_borrow(|hooks| {
        usize::from(hooks.foreground.is_some())
            + usize::from(hooks.location.is_some())
            + hooks.held.len()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Dock that sits under the windows by choice is held above them while the veil of
    /// `Select on desktop` shows or while the editor brings it out, and goes back under after; a
    /// surface on top is never under. (No window here: nothing is tracked, nothing moves.)
    #[test]
    fn a_dock_under_the_windows_is_held_above_them_while_edited() {
        const DOCK: isize = 0x51;
        const OTHER: isize = 0x52;
        assert!(!is_under(DOCK), "on top by default");
        set_on_top(DOCK, false);
        set_on_top(OTHER, false);
        assert!(is_under(DOCK) && is_under(OTHER));
        // The editor brings this one out.
        hold_up(DOCK, true);
        assert!(!is_under(DOCK) && is_under(OTHER));
        // The veil holds every one above the windows.
        raise_all_under(true);
        assert!(!is_under(DOCK) && !is_under(OTHER));
        raise_all_under(false);
        assert!(!is_under(DOCK) && is_under(OTHER));
        hold_up(DOCK, false);
        assert!(is_under(DOCK));
        // Back on top: never under, held or not.
        set_on_top(DOCK, true);
        assert!(!is_under(DOCK));
        set_on_top(OTHER, true);
    }

    #[test]
    fn a_surface_wakes_only_when_its_state_changes() {
        use std::future::Future;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::task::{Context, Wake};
        struct Count(AtomicUsize);
        impl Wake for Count {
            fn wake(self: Arc<Self>) {
                self.0.fetch_add(1, Ordering::SeqCst);
            }
        }
        let count = Arc::new(Count(AtomicUsize::new(0)));
        let waker = Waker::from(count.clone());
        let mut context = Context::from_waker(&waker);
        let hwnd = 0x5eed;
        track(hwnd);
        let mut waiting = Box::pin(covered_changed(hwnd, 0));
        assert!(waiting.as_mut().poll(&mut context).is_pending());
        // Same state: no wake-up.
        set(hwnd, false);
        assert_eq!(count.0.load(Ordering::SeqCst), 0);
        set(hwnd, true);
        assert_eq!(count.0.load(Ordering::SeqCst), 1);
        assert_eq!(
            waiting.as_mut().poll(&mut context),
            Poll::Ready(Some((true, 1)))
        );
        let mut next = Box::pin(covered_changed(hwnd, 1));
        assert!(next.as_mut().poll(&mut context).is_pending());
        set(hwnd, false);
        assert_eq!(
            next.as_mut().poll(&mut context),
            Poll::Ready(Some((false, 2)))
        );
    }

    /// Tracks `hwnd` like [`watch`], without the WinEvent hooks.
    fn track(hwnd: isize) {
        WATCHED.with_borrow_mut(|watched| {
            watched.entry(hwnd).or_default();
        });
    }

    /// A surface a preview brought leaves with its handle; nothing of it stays tracked, the
    /// task waiting on it wakes and ends, and a later window given the same handle starts clean.
    #[test]
    fn a_departed_surface_leaves_nothing_tracked_under_its_handle() {
        use std::future::Future;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::task::{Context, Wake};
        struct Count(AtomicUsize);
        impl Wake for Count {
            fn wake(self: Arc<Self>) {
                self.0.fetch_add(1, Ordering::SeqCst);
            }
        }
        let count = Arc::new(Count(AtomicUsize::new(0)));
        let waker = Waker::from(count.clone());
        let mut context = Context::from_waker(&waker);
        let size = || WATCHED.with_borrow(|watched| watched.len());
        let before = size();
        for hwnd in 0x7140..0x7140 + 64 {
            track(hwnd);
            // What `presence`, a Dock under the windows and the editor leave on it (without the
            // foreground's refresh, which reads the real desktop).
            ABSENT.with_borrow_mut(|set| set.insert(hwnd));
            UNDER.with_borrow_mut(|under| under.insert(hwnd));
            RAISED.with_borrow_mut(|(_, some)| some.insert(hwnd));
            set(hwnd, true);
            let mut waiting = Box::pin(covered_changed(hwnd, 0));
            // Covered: the change is there already.
            assert_eq!(
                waiting.as_mut().poll(&mut context),
                Poll::Ready(Some((true, 1)))
            );
            let mut waiting = Box::pin(covered_changed(hwnd, 1));
            assert!(waiting.as_mut().poll(&mut context).is_pending());
            let woken = count.0.load(Ordering::SeqCst);
            forget(hwnd);
            assert_eq!(count.0.load(Ordering::SeqCst), woken + 1, "the task wakes");
            assert_eq!(waiting.as_mut().poll(&mut context), Poll::Ready(None));
            assert!(!ABSENT.with_borrow(|set| set.contains(&hwnd)));
            assert!(!is_under(hwnd) && !is_covered(hwnd));
            assert!(!RAISED.with_borrow(|(_, some)| some.contains(&hwnd)));
        }
        assert_eq!(size(), before, "64 surfaces came and went");
    }

    const GAME: Held = Held {
        window: 0x42144,
        monitor: 1,
    };

    /// Retained on screen 1: a click on screen 2 (chat, browser) leaves the Bar and the Dock under
    /// the game; a window of screen 1 in the foreground, or the game closed or minimized, gives
    /// them back.
    #[test]
    fn a_fullscreen_stays_held_while_the_foreground_is_on_another_monitor() {
        let alive = |_: Held| true;
        // The game in the foreground is retained.
        let held = hold(&[], Some(GAME), Some(1), alive);
        assert_eq!(held, vec![GAME]);
        // Foreground on screen 2: the game stays retained.
        assert_eq!(hold(&held, None, Some(2), alive), vec![GAME]);
        // `ForegroundStaging` of an Alt+Tab, which occupies no screen: retained too.
        assert_eq!(hold(&held, None, None, alive), vec![GAME]);
        // Another window of screen 1 comes to the foreground: it no longer is.
        assert!(hold(&held, None, Some(1), alive).is_empty());
        // Closed, minimized or out of full screen while the foreground is elsewhere.
        assert!(hold(&held, None, Some(2), |_| false).is_empty());
    }

    /// Replays the real sequence of Rocket League, main screen 2560 × 1440, 34 px Bar
    /// at the top and Dock reserving 48 px at the bottom: borderless launch window on the monitor,
    /// then real `WS_POPUP` window on the origin of the work area, then offset by two bands
    /// (capture of October 6, 10:40), foreground passed for a moment to a notification of the
    /// screen, then to a chat on screen 2. At each step: retained or not, and realignment
    /// requested.
    #[test]
    fn the_rocket_league_sequence_is_held_and_moved_back_to_the_monitor_origin() {
        use crate::fullscreen::Geometry;
        use windows::Win32::Foundation::RECT;
        let rect = |left, top, right, bottom| RECT {
            left,
            top,
            right,
            bottom,
        };
        let screen = rect(0, 0, 2560, 1440);
        let work = rect(0, 34, 2560, 1392);
        let game = |top: i32, framed: bool| Geometry {
            frame: rect(0, top, 2560, top + 1440),
            monitor: screen,
            work_area: work,
            maximized: false,
            framed,
        };
        // One `refresh` turn: foreground full screen, retained ones and realignment requested.
        let step = |previous: &[Held], window: isize, geometry: Option<Geometry>, on: isize| {
            let detected = geometry.filter(|geometry| geometry.classify().is_ok());
            let correction = detected.and_then(|geometry| geometry.origin_correction());
            let foreground = detected.map(|_| Held { window, monitor: 1 });
            (hold(previous, foreground, Some(on), |_| true), correction)
        };
        let window = GAME.window;
        // Launch window (style 0x14000000) on the monitor: retained, nothing to realign.
        let (held, correction) = step(&[], window, Some(game(0, false)), 1);
        assert_eq!((held.clone(), correction), (vec![GAME], None));
        // Real window (0x94000000) on the origin of the work area: retained and moved up by 34 px.
        let (held, correction) = step(&held, window, Some(game(34, false)), 1);
        assert_eq!((held.clone(), correction), (vec![GAME], Some((0, -34))));
        // Offset by two bands: still retained, moved up by 68 px.
        let (held, correction) = step(&held, window, Some(game(68, false)), 1);
        assert_eq!((held.clone(), correction), (vec![GAME], Some((0, -68))));
        // The same window with a classic frame is never moved nor taken at this offset.
        assert_eq!(
            game(68, true).classify(),
            Err(crate::fullscreen::Rejection::Position)
        );
        // A notification on screen 1 takes the foreground: the game is released...
        let (released, _) = step(&held, 0x5a5a, None, 1);
        assert!(released.is_empty());
        // ... then taken back as soon as it returns to the foreground, on the monitor this time.
        let (held, correction) = step(&released, window, Some(game(0, false)), 1);
        assert_eq!((held.clone(), correction), (vec![GAME], None));
        // Chat on screen 2 in the foreground: the game stays retained, Bar and Dock stay below.
        let (held, _) = step(&held, 0x140d70, None, 2);
        assert_eq!(held, vec![GAME]);
    }

    #[test]
    fn each_monitor_holds_its_own_fullscreen() {
        let alive = |_: Held| true;
        let other = Held {
            window: 0x777,
            monitor: 2,
        };
        // Two full screens on two screens: the second in the foreground, the first stays retained.
        let held = hold(&[GAME], Some(other), Some(2), alive);
        assert_eq!(held, vec![other, GAME]);
        // A new full screen on screen 1 replaces the old one.
        let newer = Held {
            window: 0x999,
            monitor: 1,
        };
        assert_eq!(hold(&held, Some(newer), Some(1), alive), vec![newer, other]);
        // The same game moved to screen 2 is retained only once.
        let moved = Held {
            window: GAME.window,
            monitor: 2,
        };
        assert_eq!(hold(&[GAME], Some(moved), Some(2), alive), vec![moved]);
    }

    #[test]
    fn any_surface_change_wakes_the_global_waiters() {
        use std::future::Future;
        use std::task::Context;
        let waker = Waker::noop();
        let mut context = Context::from_waker(waker);
        let seen = generation();
        let mut waiting = Box::pin(changed(seen));
        assert!(waiting.as_mut().poll(&mut context).is_pending());
        set(0xabc, true);
        assert!(is_covered(0xabc));
        assert!(matches!(waiting.as_mut().poll(&mut context), Poll::Ready(g) if g > seen));
        set(0xabc, false);
        assert!(!is_covered(0xabc));
    }
}
