//! Hiding the native taskbar.
//!
//! Two complementary mechanisms, neither sufficient on its own:
//!
//! - **auto-hide** (`SHAppBarMessage(ABM_SETSTATE, ABS_AUTOHIDE)`) normally gives the *work area*
//!   back to maximized windows; Windows 11's new side positions additionally require a null AppBar
//!   strip as long as their auto-hide is not supported;
//! - **`SW_HIDE`** removes the pixels and the reappearance when hovering the edge — it is the only one
//!   that makes the bar disappear.
//!
//! **Mandatory guard.** Our systray spy window **also** carries the `Shell_TrayWnd` class and
//! therefore comes out of `FindWindowEx`. Without a filter on the owning process,
//! `SW_HIDE`/`SW_SHOW` would apply to loof itself. Every function of this module only touches
//! windows belonging to `explorer.exe`.
//!
//! **Escape hatch.** A `SW_HIDE` does not survive an explorer restart: if the core dies leaving the
//! taskbar hidden, restarting Windows Explorer brings it back.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect, MonitorFromWindow,
};
use windows::Win32::UI::Shell::{
    ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP, ABM_GETSTATE, ABM_QUERYPOS, ABM_SETPOS, ABM_SETSTATE,
    ABM_WINDOWPOSCHANGED, APPBARDATA, SHAppBarMessage,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetWindowRect, IsWindow, IsWindowVisible, SW_HIDE, SW_SHOW, ShowWindow,
};
use windows::core::{PCWSTR, w};

use crate::filter::exe_of;

/// `ABS_AUTOHIDE` — the taskbar retracts and gives the work area back.
const ABS_AUTOHIDE: usize = 0x01;

/// The process that owns the real bars. The **only** owner this module agrees to touch.
const EXPLORER: &str = "explorer.exe";

#[derive(Clone, Copy)]
struct TaskbarPlacement {
    edge: u32,
    rect: RECT,
    monitor: RECT,
    work_before: RECT,
    confirmation_checks: u8,
    confirmed: bool,
    /// Once confirmed: the work area the null band is known to give, `None` for one turn after the
    /// band was re-applied, until the shell has settled.
    held_work: Option<RECT>,
    /// Upkeep turns since the band was last applied.
    turns_since_apply: u32,
}

/// A confirmed null band is re-applied anyway after this many upkeep turns without a visible
/// change (10 s at the core's 500 ms cadence): a bound on any reclaim the work area would not show.
const HELD_BAND_REFRESH_TURNS: u32 = 20;

/// What an upkeep turn does with a null band that is confirmed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HeldBand {
    /// The work area is the one the band gives: no AppBar message.
    Keep,
    /// The band was just re-applied: the work area seen now becomes the reference.
    Settle,
    /// The work area changed (Explorer took its strip back, a monitor or another AppBar moved), it
    /// cannot be read, or the refresh is due: `ABM_QUERYPOS` + `ABM_SETPOS` again.
    Reapply,
}

/// The decision for a confirmed band, apart from any native call. Before, every turn re-applied
/// it: two AppBar messages per released taskbar every 500 ms, each relayed by the systray spy.
fn held_band_step(held_work: Option<RECT>, work_now: Option<RECT>, turns: u32) -> HeldBand {
    let Some(work_now) = work_now else {
        return HeldBand::Reapply;
    };
    if turns >= HELD_BAND_REFRESH_TURNS {
        return HeldBand::Reapply;
    }
    match held_work {
        None => HeldBand::Settle,
        Some(held) if held == work_now => HeldBand::Keep,
        Some(_) => HeldBand::Reapply,
    }
}

/// The current work area of the monitor at `monitor`, without any message to another process.
fn work_area_of(monitor: &RECT) -> Option<RECT> {
    let handle = unsafe { MonitorFromRect(monitor, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe { GetMonitorInfoW(handle, &mut info) }
        .as_bool()
        .then_some(info.rcWork)
}

/// A release that did not take: Explorer kept its strip after every counter-check.
#[derive(Clone, Copy, Debug, PartialEq)]
struct GivenBack {
    /// The taskbar's rectangle and the monitor's work area when it was given back.
    rect: RECT,
    work: RECT,
    /// Upkeep turns since.
    turns: u32,
}

/// A release given back is tried again after this many upkeep turns (60 s at the core's 500 ms
/// cadence) while nothing moves: each attempt costs ten AppBar messages relayed to Explorer, and
/// one that failed fails again until the taskbar, a monitor or another AppBar changes.
const GIVEN_BACK_RETRY_TURNS: u32 = 120;

/// Whether to start a release again for a taskbar at `rect` on a monitor whose work area is
/// `work`, after `given_back`.
fn release_due(given_back: Option<GivenBack>, rect: RECT, work: RECT) -> bool {
    given_back.is_none_or(|given_back| {
        given_back.rect != rect
            || given_back.work != work
            || given_back.turns >= GIVEN_BACK_RETRY_TURNS
    })
}

static GIVEN_BACK: OnceLock<Mutex<HashMap<isize, GivenBack>>> = OnceLock::new();

fn given_back() -> &'static Mutex<HashMap<isize, GivenBack>> {
    GIVEN_BACK.get_or_init(|| Mutex::new(HashMap::new()))
}

static TASKBAR_PLACEMENTS: OnceLock<Mutex<HashMap<isize, TaskbarPlacement>>> = OnceLock::new();

fn taskbar_placements() -> &'static Mutex<HashMap<isize, TaskbarPlacement>> {
    TASKBAR_PLACEMENTS.get_or_init(|| Mutex::new(HashMap::new()))
}

// The marker's place is `loof_profile::Profile::taskbar_recovery_marker`; its format
// is the contract below.
pub fn encode_recovery_state(previous: usize) -> String {
    format!("version=1\nprevious_abm_state={previous}\n")
}

pub fn parse_recovery_state(contents: &str) -> Option<usize> {
    let mut version = None;
    let mut previous = None;
    for line in contents.lines() {
        let (key, value) = line.split_once('=')?;
        match key {
            "version" => version = value.parse::<u32>().ok(),
            "previous_abm_state" => previous = value.parse::<usize>().ok(),
            _ => {}
        }
    }
    (version == Some(1)).then_some(previous).flatten()
}

/// All the top-level windows of a class, in `FindWindowEx` order.
fn find_all(class: PCWSTR) -> Vec<HWND> {
    let mut out = Vec::new();
    let mut after: Option<HWND> = None;
    // Hard limit: `FindWindowEx` must never trap us if the shell misbehaves.
    for _ in 0..16 {
        // SAFETY: standard Win32 search; we stop on Err or a null HWND.
        let Ok(h) = (unsafe { FindWindowExW(None, after, class, PCWSTR::null()) }) else {
            break;
        };
        if h.0.is_null() {
            break;
        }
        out.push(h);
        after = Some(h);
    }
    out
}

/// `true` if the window belongs to `explorer.exe` — this module's **guard**.
fn owned_by_explorer(hwnd: HWND) -> bool {
    exe_of(hwnd)
        .map(|p| p.to_lowercase().ends_with(EXPLORER))
        .unwrap_or(false)
}

/// Explorer's bars: the main one (`Shell_TrayWnd`) and those of the secondary monitors
/// (`Shell_SecondaryTrayWnd`). **Never** our spy window.
fn explorer_trays() -> Vec<HWND> {
    find_all(w!("Shell_TrayWnd"))
        .into_iter()
        .chain(find_all(w!("Shell_SecondaryTrayWnd")))
        .filter(|&h| owned_by_explorer(h))
        .collect()
}

/// Sets auto-hide if it is missing, and returns the **previous** ABM state — to be handed back on
/// shutdown.
///
/// **Why auto-hide is necessary**: `SW_HIDE` alone **does not free the work area** (measured: 1304
/// px with or without hiding, versus 1352 with auto-hide). Explorer's appbar stays registered, so
/// the maximized windows keep a dead strip.
///
/// **Why we hand it back**: the ABM state **persists across reboots**. Leaving it behind us would
/// violate the "no persistent state" criterion. `None` = auto-hide was
/// **already** there, it is the user's setting: nothing to undo.
pub fn autohide_state_to_restore() -> Option<usize> {
    let state = app_bar_state();
    if state & ABS_AUTOHIDE != 0 {
        return None; // already in auto-hide: it is not us, we will not touch it
    }
    explorer_trays().into_iter().next()?;
    Some(state)
}

/// Current ABM state to record before any taskbar mutation, including when auto-hide already
/// belongs to the user. The durable marker thus also covers the AppBar geometry.
pub fn recovery_state_to_restore() -> Option<usize> {
    explorer_trays().into_iter().next()?;
    Some(app_bar_state())
}

/// Apply auto-hide after the caller durably recorded the state returned above.
pub fn enable_autohide() -> bool {
    let Some(tray) = explorer_trays().into_iter().next() else {
        return false;
    };
    set_app_bar_state(tray, app_bar_state() | ABS_AUTOHIDE);
    true
}

/// Hands back an ABM state memorized by [`autohide_state_to_restore`].
pub fn restore_autohide(previous: usize) -> bool {
    let Some(tray) = explorer_trays().into_iter().next() else {
        return false;
    };
    set_app_bar_state(tray, previous);
    true
}

/// State of the system appbar (`ABS_*`).
fn app_bar_state() -> usize {
    let mut abd = APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        ..Default::default()
    };
    // SAFETY: `ABM_GETSTATE` only reads `cbSize`.
    unsafe { SHAppBarMessage(ABM_GETSTATE, &mut abd) }
}

fn set_app_bar_state(tray: HWND, state: usize) {
    let mut abd = APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: tray,
        lParam: LPARAM(state as isize),
        ..Default::default()
    };
    // SAFETY: sized APPBARDATA, hWnd of an existing appbar (the taskbar itself).
    unsafe { SHAppBarMessage(ABM_SETSTATE, &mut abd) };
}

fn taskbar_edge(rect: RECT, monitor: RECT) -> Option<u32> {
    let width = rect.right.saturating_sub(rect.left);
    let height = rect.bottom.saturating_sub(rect.top);
    if width <= 0 || height <= 0 {
        return None;
    }
    Some(if height > width {
        if rect.left.abs_diff(monitor.left) <= rect.right.abs_diff(monitor.right) {
            ABE_LEFT
        } else {
            ABE_RIGHT
        }
    } else if rect.top.abs_diff(monitor.top) <= rect.bottom.abs_diff(monitor.bottom) {
        ABE_TOP
    } else {
        ABE_BOTTOM
    })
}

fn native_reservation_present(edge: u32, monitor: RECT, work: RECT) -> bool {
    match edge {
        ABE_LEFT => work.left > monitor.left,
        ABE_RIGHT => work.right < monitor.right,
        ABE_TOP => work.top > monitor.top,
        ABE_BOTTOM => work.bottom < monitor.bottom,
        _ => false,
    }
}

fn work_area_expanded(edge: u32, before: RECT, after: RECT) -> bool {
    match edge {
        ABE_LEFT => after.left < before.left,
        ABE_RIGHT => after.right > before.right,
        ABE_TOP => after.top < before.top,
        ABE_BOTTOM => after.bottom > before.bottom,
        _ => false,
    }
}

fn zero_thickness_band(edge: u32, monitor: RECT) -> RECT {
    match edge {
        ABE_LEFT => RECT {
            left: monitor.left,
            top: monitor.top,
            right: monitor.left,
            bottom: monitor.bottom,
        },
        ABE_RIGHT => RECT {
            left: monitor.right,
            top: monitor.top,
            right: monitor.right,
            bottom: monitor.bottom,
        },
        ABE_TOP => RECT {
            left: monitor.left,
            top: monitor.top,
            right: monitor.right,
            bottom: monitor.top,
        },
        _ => RECT {
            left: monitor.left,
            top: monitor.bottom,
            right: monitor.right,
            bottom: monitor.bottom,
        },
    }
}

fn set_app_bar_position(hwnd: HWND, edge: u32, rect: RECT) {
    let thickness = if matches!(edge, ABE_LEFT | ABE_RIGHT) {
        rect.right.saturating_sub(rect.left)
    } else {
        rect.bottom.saturating_sub(rect.top)
    };
    let mut data = APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: hwnd,
        uEdge: edge,
        rc: rect,
        ..Default::default()
    };
    // Documented AppBar protocol: the query lets Windows resolve the other reservations, then the
    // client reapplies its thickness before confirming the position.
    // Each is a message sent to the first `Shell_TrayWnd`, the systray spy, which relays it to
    // Explorer: two round trips across threads, counted on the caller's line.
    crate::watch_trace::note("appbar message sent");
    unsafe { SHAppBarMessage(ABM_QUERYPOS, &mut data) };
    match edge {
        ABE_LEFT => data.rc.right = data.rc.left.saturating_add(thickness),
        ABE_RIGHT => data.rc.left = data.rc.right.saturating_sub(thickness),
        ABE_TOP => data.rc.bottom = data.rc.top.saturating_add(thickness),
        _ => data.rc.top = data.rc.bottom.saturating_sub(thickness),
    }
    crate::watch_trace::note("appbar message sent");
    unsafe { SHAppBarMessage(ABM_SETPOS, &mut data) };
}

/// Repairs, after a crash, a taskbar whose null AppBar strip survived the process. This function
/// must only be called when a gloof recovery marker is present: it tightens the Explorer window
/// back onto its real edge while keeping its observed thickness.
pub fn repair_native_reservations() -> usize {
    let mut repaired = 0;
    for tray in explorer_trays() {
        let mut rect = RECT::default();
        if unsafe { GetWindowRect(tray, &mut rect) }.is_err() {
            continue;
        }
        let monitor = unsafe { MonitorFromWindow(tray, MONITOR_DEFAULTTONEAREST) };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
            continue;
        }
        let Some(edge) = taskbar_edge(rect, info.rcMonitor) else {
            continue;
        };
        let thickness = if matches!(edge, ABE_LEFT | ABE_RIGHT) {
            rect.right.saturating_sub(rect.left)
        } else {
            rect.bottom.saturating_sub(rect.top)
        };
        if thickness <= 0 {
            continue;
        }
        set_app_bar_position(tray, edge, rect);
        repaired += 1;
    }
    repaired
}

/// Frees the residual reservation of a hidden Windows 11 taskbar. The alternative positions do not
/// support auto-hide yet; build 28020 may also announce the state without immediately giving the
/// bottom strip back. An edge whose work area is already free is left untouched.
pub fn release_native_reservations() -> usize {
    let mut placements = taskbar_placements()
        .lock()
        .expect("lateral taskbar placement mutex poisoned");
    placements.retain(|raw, _| unsafe { IsWindow(Some(HWND(*raw as *mut _))).as_bool() });
    let mut given_back = given_back()
        .lock()
        .expect("given back taskbar mutex poisoned");
    given_back.retain(|raw, _| unsafe { IsWindow(Some(HWND(*raw as *mut _))).as_bool() });

    let mut newly_released = 0;
    for tray in explorer_trays() {
        let key = tray.0 as isize;
        if let Some(mut saved) = placements.get(&key).copied() {
            if saved.confirmed {
                // Re-applied only when the work area moved away from what the band gives.
                let work_now = work_area_of(&saved.monitor);
                match held_band_step(saved.held_work, work_now, saved.turns_since_apply) {
                    HeldBand::Keep => {
                        crate::watch_trace::note("tray released, band held");
                        saved.turns_since_apply = saved.turns_since_apply.saturating_add(1);
                    }
                    HeldBand::Settle => {
                        saved.held_work = work_now;
                        saved.turns_since_apply = saved.turns_since_apply.saturating_add(1);
                    }
                    HeldBand::Reapply => {
                        crate::watch_trace::note("tray released, band re-applied");
                        set_app_bar_position(
                            tray,
                            saved.edge,
                            zero_thickness_band(saved.edge, saved.monitor),
                        );
                        saved.held_work = None;
                        saved.turns_since_apply = 0;
                    }
                }
                placements.insert(key, saved);
                continue;
            }

            let work_now = work_area_of(&saved.monitor);
            if let Some(work_now) =
                work_now.filter(|work| work_area_expanded(saved.edge, saved.work_before, *work))
            {
                saved.confirmed = true;
                saved.held_work = Some(work_now);
                saved.turns_since_apply = 0;
                placements.insert(key, saved);
                newly_released += 1;
            } else if saved.confirmation_checks > 1 {
                crate::watch_trace::note("tray release, counter-check");
                saved.confirmation_checks -= 1;
                placements.insert(key, saved);
                set_app_bar_position(
                    tray,
                    saved.edge,
                    zero_thickness_band(saved.edge, saved.monitor),
                );
            } else {
                // The removal came from another AppBar on the same edge: give the Explorer geometry
                // back after four counter-checks spaced out by the upkeep loop.
                crate::watch_trace::note("tray release given back");
                set_app_bar_position(tray, saved.edge, saved.rect);
                placements.remove(&key);
                given_back.insert(
                    key,
                    GivenBack {
                        rect: saved.rect,
                        work: saved.work_before,
                        turns: 0,
                    },
                );
            }
            continue;
        }

        let mut rect = RECT::default();
        if unsafe { GetWindowRect(tray, &mut rect) }.is_err() {
            continue;
        }
        let monitor = unsafe { MonitorFromWindow(tray, MONITOR_DEFAULTTONEAREST) };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
            continue;
        }
        let Some(edge) = taskbar_edge(rect, info.rcMonitor) else {
            continue;
        };
        if !native_reservation_present(edge, info.rcMonitor, info.rcWork) {
            continue;
        }
        if !release_due(given_back.get(&key).copied(), rect, info.rcWork) {
            if let Some(waiting) = given_back.get_mut(&key) {
                waiting.turns = waiting.turns.saturating_add(1);
            }
            crate::watch_trace::note("tray release waiting after give-back");
            continue;
        }
        given_back.remove(&key);
        let placement = TaskbarPlacement {
            edge,
            rect,
            monitor: info.rcMonitor,
            work_before: info.rcWork,
            confirmation_checks: 4,
            confirmed: false,
            held_work: None,
            turns_since_apply: 0,
        };
        crate::watch_trace::note("tray release started");
        set_app_bar_position(tray, edge, zero_thickness_band(edge, info.rcMonitor));
        placements.insert(key, placement);
    }
    newly_released
}

/// Restores exactly the side rectangles replaced during this run.
pub fn restore_native_reservations() -> usize {
    given_back()
        .lock()
        .expect("given back taskbar mutex poisoned")
        .clear();
    let saved = {
        let mut placements = taskbar_placements()
            .lock()
            .expect("lateral taskbar placement mutex poisoned");
        std::mem::take(&mut *placements)
    };
    let mut restored = 0;
    for (raw, placement) in saved {
        let hwnd = HWND(raw as *mut _);
        if unsafe { IsWindow(Some(hwnd)).as_bool() } {
            set_app_bar_position(hwnd, placement.edge, placement.rect);
            restored += 1;
        }
    }
    restored
}

/// Hides the explorer bars that are still visible. **Idempotent** and cheap: designed to be
/// replayed in a loop (an already hidden bar only costs an `IsWindowVisible`). Returns the number
/// of **newly** hidden bars.
pub fn hide_native() -> usize {
    let mut n = 0;
    for class in [w!("Shell_TrayWnd"), w!("Shell_SecondaryTrayWnd")] {
        for h in find_all(class) {
            // Already hidden (or invisible window like our spy) → nothing to do, and above all no
            // exe resolution: this test is what makes the upkeep loop cheap.
            // SAFETY: valid HWND.
            if !unsafe { IsWindowVisible(h).as_bool() } || !owned_by_explorer(h) {
                continue;
            }
            // SAFETY: valid HWND; a cross-process `ShowWindow` is legal at equal integrity.
            let _ = unsafe { ShowWindow(h, SW_HIDE) };
            n += 1;
        }
    }
    n
}

/// Shows the explorer bars again. **Does not touch auto-hide.** Returns the number of restored
/// bars. It is the **safety net**: to be called on the core's clean shutdown.
pub fn show_native() -> usize {
    let mut n = 0;
    for h in explorer_trays() {
        // SAFETY: valid HWND.
        if unsafe { IsWindowVisible(h).as_bool() } {
            continue;
        }
        // SAFETY: valid HWND.
        let _ = unsafe { ShowWindow(h, SW_SHOW) };
        n += 1;
    }
    n
}

/// Crash-handler path: only enumerate the two well-known classes and show them. It deliberately
/// skips process inspection and allocation-heavy bookkeeping; showing loof's tray spy while the core
/// is terminating is harmless, while failing to show Explorer would strand the user.
pub fn emergency_show_native() -> usize {
    let mut shown = 0;
    for class in [w!("Shell_TrayWnd"), w!("Shell_SecondaryTrayWnd")] {
        let mut after = None;
        for _ in 0..16 {
            let Ok(hwnd) = (unsafe { FindWindowExW(None, after, class, PCWSTR::null()) }) else {
                break;
            };
            if hwnd.0.is_null() {
                break;
            }
            if !unsafe { IsWindowVisible(hwnd).as_bool() } {
                let _ = unsafe { ShowWindow(hwnd, SW_SHOW) };
                shown += 1;
            }
            after = Some(hwnd);
        }
    }
    shown
}

/// Ask the shell to recompute appbar layout after rescue killed orphaned loof UI windows.
pub fn refresh_layout() {
    let Some(tray) = explorer_trays().into_iter().next() else {
        return;
    };
    let mut data = APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: tray,
        ..Default::default()
    };
    unsafe { SHAppBarMessage(ABM_WINDOWPOSCHANGED, &mut data) };
}

/// `true` if no explorer bar is visible.
pub fn native_hidden() -> bool {
    let trays = explorer_trays();
    // SAFETY: valid HWNDs.
    !trays.is_empty()
        && trays
            .iter()
            .all(|&h| !unsafe { IsWindowVisible(h).as_bool() })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The guard is the module's invariant: nothing but explorer comes out of `explorer_trays`.
    /// On a real machine, our spy (class `Shell_TrayWnd`, loof process) must be **absent** from it;
    /// in headless CI the list is empty and the test passes trivially.
    #[test]
    fn explorer_trays_only_yields_explorer_windows() {
        for h in explorer_trays() {
            let exe = exe_of(h).unwrap_or_default().to_lowercase();
            assert!(
                exe.ends_with(EXPLORER),
                "a non-explorer window got past the guard: {exe}"
            );
        }
    }

    /// `find_all` returns at least as many `Shell_TrayWnd` as `explorer_trays`: the guard can only
    /// remove some. Checks that we do not invent windows.
    #[test]
    fn guard_never_adds_windows() {
        let raw =
            find_all(w!("Shell_TrayWnd")).len() + find_all(w!("Shell_SecondaryTrayWnd")).len();
        assert!(explorer_trays().len() <= raw);
    }

    #[test]
    fn recovery_state_is_versioned_and_strictly_parsed() {
        assert_eq!(parse_recovery_state(&encode_recovery_state(7)), Some(7));
        assert_eq!(
            parse_recovery_state("version=2\nprevious_abm_state=7\n"),
            None
        );
        assert_eq!(parse_recovery_state("version=1\n"), None);
    }

    #[test]
    fn taskbar_geometry_resolves_every_monitor_edge() {
        let monitor = RECT {
            left: 100,
            top: -900,
            right: 1700,
            bottom: 0,
        };
        assert_eq!(
            taskbar_edge(
                RECT {
                    left: 100,
                    top: -900,
                    right: 148,
                    bottom: 0,
                },
                monitor
            ),
            Some(ABE_LEFT)
        );
        assert_eq!(
            taskbar_edge(
                RECT {
                    left: 1652,
                    top: -900,
                    right: 1700,
                    bottom: 0,
                },
                monitor
            ),
            Some(ABE_RIGHT)
        );
        assert_eq!(
            taskbar_edge(
                RECT {
                    left: 100,
                    top: -48,
                    right: 1700,
                    bottom: 0,
                },
                monitor
            ),
            Some(ABE_BOTTOM)
        );
    }

    /// A release Explorer refused is not started again every 2.5 s while nothing moves; it
    /// is, at once, when the taskbar or the work area changes, and after a minute anyway.
    #[test]
    fn a_release_given_back_waits_until_something_moves() {
        let rect = RECT {
            left: 0,
            top: 0,
            right: 48,
            bottom: 1440,
        };
        let work = RECT {
            left: 48,
            top: 36,
            right: 2560,
            bottom: 1390,
        };
        let given_back = |turns| Some(GivenBack { rect, work, turns });
        assert!(release_due(None, rect, work));
        assert!(!release_due(given_back(1), rect, work));
        assert!(!release_due(
            given_back(GIVEN_BACK_RETRY_TURNS - 1),
            rect,
            work
        ));
        assert!(release_due(given_back(GIVEN_BACK_RETRY_TURNS), rect, work));
        let moved = RECT { right: 60, ..rect };
        assert!(release_due(given_back(1), moved, work));
        let freed = RECT { left: 0, ..work };
        assert!(release_due(given_back(1), rect, freed));
    }

    /// A confirmed band costs no AppBar message while the work area stays the one it gives,
    /// and is re-applied as soon as that area moves, cannot be read, or the refresh is due.
    #[test]
    fn a_held_band_is_re_applied_only_when_the_work_area_moves() {
        let released = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let reclaimed = RECT {
            bottom: 1032,
            ..released
        };
        assert_eq!(
            held_band_step(Some(released), Some(released), 1),
            HeldBand::Keep
        );
        assert_eq!(
            held_band_step(Some(released), Some(reclaimed), 1),
            HeldBand::Reapply
        );
        assert_eq!(held_band_step(Some(released), None, 1), HeldBand::Reapply);
        assert_eq!(held_band_step(None, Some(reclaimed), 0), HeldBand::Settle);
        assert_eq!(
            held_band_step(Some(released), Some(released), HELD_BAND_REFRESH_TURNS),
            HeldBand::Reapply
        );

        // A minute at rest: one refresh every ten seconds instead of 120 re-applications.
        let (mut held, mut turns, mut applied) = (Some(released), 0u32, 0);
        for _ in 0..120 {
            match held_band_step(held, Some(released), turns) {
                HeldBand::Keep => turns += 1,
                HeldBand::Settle => {
                    held = Some(released);
                    turns += 1;
                }
                HeldBand::Reapply => {
                    applied += 1;
                    held = None;
                    turns = 0;
                }
            }
        }
        assert!(
            applied <= 6,
            "{applied} re-applications in a minute at rest"
        );
    }

    #[test]
    fn zero_band_preserves_axis_and_signed_origin() {
        let monitor = RECT {
            left: -1600,
            top: -900,
            right: 0,
            bottom: 0,
        };
        let left = zero_thickness_band(ABE_LEFT, monitor);
        assert_eq!(
            (left.left, left.right, left.top, left.bottom),
            (-1600, -1600, -900, 0)
        );
        let right = zero_thickness_band(ABE_RIGHT, monitor);
        assert_eq!(
            (right.left, right.right, right.top, right.bottom),
            (0, 0, -900, 0)
        );
        let bottom = zero_thickness_band(ABE_BOTTOM, monitor);
        assert_eq!(
            (bottom.left, bottom.right, bottom.top, bottom.bottom),
            (-1600, 0, 0, 0)
        );
        assert!(native_reservation_present(
            ABE_LEFT,
            monitor,
            RECT {
                left: -1552,
                ..monitor
            }
        ));
        assert!(work_area_expanded(
            ABE_BOTTOM,
            RECT {
                bottom: -102,
                ..monitor
            },
            RECT {
                bottom: -54,
                ..monitor
            }
        ));
        assert!(!work_area_expanded(
            ABE_BOTTOM,
            RECT {
                bottom: -54,
                ..monitor
            },
            RECT {
                bottom: -54,
                ..monitor
            }
        ));
    }
}
