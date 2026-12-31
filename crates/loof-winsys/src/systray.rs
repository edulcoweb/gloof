//! Systray: **`Shell_TrayWnd` spy host**, without injection.
//!
//! `Shell_NotifyIcon` addresses a **`WM_COPYDATA`** (`dwData == 1`, `SHELLTRAYDATA` signed
//! `0x34753423`) to the window returned by `FindWindow("Shell_TrayWnd")`. We create **our own**
//! **topmost** `Shell_TrayWnd` window (found first → shell32 addresses the message to us),
//! broadcast **`TaskbarCreated`** (the apps re-add their icons), **diff** the state and emit
//! normalized [`SystrayEvent`]s, then **relay** to explorer's real tray (coexistence). The classic
//! mirror (`ToolbarWindow32`) is dead on recent Win11 — this is the only path without injection.
//!
//! The module runs on a **dedicated thread with a message pump** (like [`watch`](crate::watch)).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{LazyLock, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFOEXW, MonitorFromPoint,
};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumWindows, FindWindowExW,
    GWL_STYLE, GetClassNameW, GetCursorPos, GetMessageW, GetPropW, GetWindowLongPtrW,
    GetWindowRect, GetWindowThreadProcessId, HWND_BROADCAST, HWND_TOPMOST, IsWindow,
    IsWindowVisible, KillTimer, MSG, PostMessageW, RegisterClassW, RegisterWindowMessageW,
    RemovePropW, SMTO_ABORTIFHUNG, SMTO_BLOCK, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SendMessageTimeoutW, SendNotifyMessageW,
    SetForegroundWindow, SetPropW, SetTimer, SetWindowPos, TranslateMessage, WM_APP, WM_COPYDATA,
    WM_TIMER, WNDCLASSW, WS_CAPTION, WS_EX_TOPMOST, WS_POPUP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    WM_CONTEXTMENU, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_RBUTTONDOWN, WM_RBUTTONUP,
};
use windows::core::{BOOL, PCWSTR, w};

use crate::{AppIdentity, identity};

/// Signature of a `SHELLTRAYDATA` (`WM_COPYDATA` from `Shell_NotifyIcon`).
const NI_SIGNATURE: u32 = 0x3475_3423;
/// `dwData` of a tray `WM_COPYDATA` (vs appbar, etc.).
const TRAY_DWDATA: usize = 1;
/// Internal `Shell_NotifyIconGetRect` request addressed to the first `Shell_TrayWnd`.
///
/// This message is not documented by Microsoft; its envelope is measured and locked.
/// Operations 1 and 2 respectively ask for the icon's origin and size.
const TRAY_RECT_DWDATA: usize = 3;
const TRAY_RECT_POSITION: u32 = 1;
const TRAY_RECT_SIZE: u32 = 2;
const VIRTUAL_ICON_SIZE: i32 = 16;
const VIRTUAL_RECT_TTL: Duration = Duration::from_secs(3);
/// Work is drained by the message-pump loop before dispatch, never from `wndproc`.
const WM_TRAY_DRAIN: u32 = WM_APP + 0x31;
const TRAY_MAILBOX_CAPACITY: usize = 256;
const MAX_TRAY_COPYDATA: usize = 4 * 1024;
const EXPLORER_RELAY_TIMEOUT_MS: u32 = 250;
const DELAYED_RECAPTURE_TICKS: u8 = 4;
/// Ticks between two registration requests to the owner of an icon without a callback.
const REPAIR_INTERVAL_TICKS: u8 = 4;
/// An app that never declares a callback is left alone after this many requests.
const MAX_REPAIR_ATTEMPTS: u8 = 3;
const MENU_ANCHOR_GAP: i32 = 8;
const MENU_WATCH_DURATION: Duration = Duration::from_millis(800);
const MENU_WATCH_INTERVAL: Duration = Duration::from_millis(8);
const MAX_MENU_DIMENSION: i32 = 1_600;

#[derive(Debug, Clone, Copy)]
struct VirtualIconRect {
    rect: RECT,
    updated: Instant,
}

static VIRTUAL_ICON_RECTS: LazyLock<Mutex<HashMap<(i64, u32), VirtualIconRect>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

// Operation codes (`dwMessage` of the `SHELLTRAYDATA`) = the `NIM_*`.
const NIM_ADD: u32 = 0;
const NIM_MODIFY: u32 = 1;
const NIM_DELETE: u32 = 2;
const NIM_SETVERSION: u32 = 4;
const NOTIFYICON_VERSION: u32 = 3;
const NOTIFYICON_VERSION_4: u32 = 4;

// Valid fields of `NOTIFYICONDATA::uFlags`. A `NIM_MODIFY` is a partial update: the members whose
// bit is absent must never overwrite the state already captured.
const NIF_MESSAGE: u32 = 0x0000_0001;
const NIF_ICON: u32 = 0x0000_0002;
const NIF_TIP: u32 = 0x0000_0004;

/// `NIN_SELECT` (`WM_USER + 0`) — conclusion of a **left click** in `NOTIFYICON_VERSION_4`, exact
/// counterpart of `WM_CONTEXTMENU` for the right click. Without it, a v4 app ignores the left
/// click.
const NIN_SELECT: u32 = 0x0400;

/// Offset, **in the `WM_COPYDATA` buffer**, of the `uTimeout`/`uVersion` union of the marshaled
/// NID.
///
/// The count, WCHAR by WCHAR — this is where we went wrong once: `szInfo` is **256 WCHAR**,
/// that is **512 bytes**, not 256.
///
/// ```text
/// dwMagic  @0      dwMessage @4     (SHELLTRAYDATA header)
/// cbSize   @8      hWnd      @12    uID @16   uFlags @20   uCallbackMessage @24   hIcon @28
/// szTip[128]   @32   → 256 B →  @288
/// dwState      @288  dwStateMask @292
/// szInfo[256]  @296  → 512 B →  @808   ← uTimeout/uVersion union
/// ```
///
/// Verified in production (`cbSize = 956`: 800 + 4 + szInfoTitle[64] 128 + dwInfoFlags 4 +
/// guidItem 16 + hBalloonIcon 4). Reading anywhere else returns 0 → every icon passed for the
/// classic protocol, and apps in `NOTIFYICON_VERSION_4` (Teams, Webex, Discord…) silently ignored
/// our clicks.
const OFF_UVERSION: usize = 808;

/// An icon of the notification area. The stable key is `(owner, uid)` (like the real taskbar).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayItem {
    /// Owner HWND (exposed as an `i64`) — target of the click forwarding.
    pub owner: i64,
    /// Identifier of the icon at the owner.
    pub uid: u32,
    /// Callback message to send back to the owner for the interaction (mouse).
    pub callback: u32,
    /// `hIcon` (marshaled 32-bit, exposed as an `i64`) — 0 if absent.
    pub icon: i64,
    /// Version of the callback contract (`NIM_SETVERSION`): decides the click semantics.
    pub version: u32,
    /// Tooltip (often the app's readable name).
    pub tooltip: String,
    /// Path of the **owning** exe (resolved at capture): STABLE identity (the `(owner, uid)`
    /// changes when the app restarts) for pinning, the ordering baseline and the icon fallback.
    /// `None` if inaccessible.
    pub exe: Option<String>,
}

impl TrayItem {
    /// Stable grouping key.
    pub fn key(&self) -> (i64, u32) {
        (self.owner, self.uid)
    }
}

/// Exact identity of the process that owns a systray HWND.
///
/// The PID alone is reusable. The PID + creation time pair lets the core restore an item during a
/// handoff without ever applying it to a new instance that would have picked up the same PID or the
/// same HWND.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayOwnerIdentity {
    pub pid: u32,
    pub started: u64,
    pub exe: Option<String>,
}

pub fn owner_identity(owner: i64) -> Option<TrayOwnerIdentity> {
    if !owner_is_live(owner) {
        return None;
    }
    let hwnd = HWND(owner as *mut core::ffi::c_void);
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    let started = crate::commands::process_start_time(pid)?;
    Some(TrayOwnerIdentity {
        pid,
        started,
        exe: crate::filter::exe_of(hwnd),
    })
}

/// Normalized event emitted to the subscriber (the core, which maps it to the IPC).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SystrayEvent {
    /// New icon.
    Added(TrayItem),
    /// Existing icon updated (icon, tooltip, version…).
    Modified(TrayItem),
    /// Icon removed.
    Removed { owner: i64, uid: u32 },
}

type EventSink = Box<dyn FnMut(SystrayEvent)>;

struct RawTrayEvent {
    op: u32,
    flags: u32,
    item: TrayItem,
    sender: i64,
    bytes: u32,
}

struct TrayMailbox {
    events: VecDeque<RawTrayEvent>,
    overflowed: bool,
    wake_posted: bool,
}

impl TrayMailbox {
    fn new() -> Self {
        Self {
            events: VecDeque::with_capacity(TRAY_MAILBOX_CAPACITY),
            overflowed: false,
            wake_posted: false,
        }
    }

    fn push(&mut self, event: RawTrayEvent) {
        if self.events.len() < TRAY_MAILBOX_CAPACITY {
            self.events.push_back(event);
            return;
        }
        if let Some(slot) = self
            .events
            .iter_mut()
            .find(|queued| queued.item.key() == event.item.key() && queued.op == event.op)
        {
            *slot = event;
        } else {
            self.overflowed = true;
        }
    }
}

thread_local! {
    /// Current state: `(owner, uid) → item`.
    static STATE: RefCell<HashMap<(i64, u32), TrayItem>> = RefCell::new(HashMap::new());
    /// Event sink installed by [`run`].
    static SINK: RefCell<Option<EventSink>> = const { RefCell::new(None) };
    /// HWND of our spy window (so as not to relay to ourselves).
    static SELF_HWND: Cell<isize> = const { Cell::new(0) };
    /// HWND of the **real** `Shell_TrayWnd` (explorer) to relay to, 0 if unknown.
    static REAL_TRAY: Cell<isize> = const { Cell::new(0) };
    /// Bounded raw-event mailbox. `wndproc` is only a producer; the pump loop is the consumer.
    static MAILBOX: RefCell<TrayMailbox> = RefCell::new(TrayMailbox::new());
    /// Registration requests already sent for the icons without a callback.
    static REPAIRS: RefCell<HashMap<(i64, u32), u8>> = RefCell::new(HashMap::new());
}

/// Puts the spy back in front of Explorer's tray. `FindWindow("Shell_TrayWnd")` returns the first
/// one in Z order, so the icon messages only reach us from there.
fn raise_spy(spy: HWND) {
    // SAFETY: Z-order change of our own window, without activation.
    let _ = unsafe {
        SetWindowPos(
            spy,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
    };
}

/// Starts the spy host: creates the topmost `Shell_TrayWnd` window, broadcasts `TaskbarCreated`,
/// then pumps messages **indefinitely** (to be launched on a dedicated core thread). `on_event`
/// receives every [`SystrayEvent`], on this thread.
pub fn run(
    initial_items: Vec<TrayItem>,
    on_event: impl FnMut(SystrayEvent) + 'static,
    should_stop: impl Fn() -> bool,
    mut on_tick: impl FnMut(),
) {
    SINK.with(|s| *s.borrow_mut() = Some(Box::new(on_event)));
    STATE.with(|state| state.borrow_mut().clear());
    MAILBOX.with(|mailbox| *mailbox.borrow_mut() = TrayMailbox::new());
    REPAIRS.with(|repairs| repairs.borrow_mut().clear());
    crate::watch_trace::name_thread("systray");

    for mut item in initial_items {
        if owner_is_live(item.owner) {
            if valid_contract_version(item.version) {
                remember_contract_version(item.owner, item.uid, item.version);
            } else {
                item.version = remembered_contract_version(item.owner, item.uid);
            }
            STATE.with(|state| {
                state.borrow_mut().insert(item.key(), item.clone());
            });
            emit(SystrayEvent::Added(item));
        }
    }

    // SAFETY: standard Win32 sequence (class → topmost window → pump). Failures → logs, no panic.
    unsafe {
        let hinstance = match GetModuleHandleW(None) {
            Ok(h) => h,
            Err(e) => return eprintln!("[systray] GetModuleHandleW: {e}"),
        };
        let class = w!("Shell_TrayWnd");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinstance.into(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassW(&wc); // ATOM 0 possible if the class already exists locally — harmless.

        let hwnd = match CreateWindowExW(
            WS_EX_TOPMOST,
            class,
            w!("gloof systray host"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinstance.into()),
            None,
        ) {
            Ok(h) => h,
            Err(e) => return eprintln!("[systray] CreateWindowExW: {e}"),
        };
        SELF_HWND.with(|c| c.set(hwnd.0 as isize));

        // Topmost: `FindWindow("Shell_TrayWnd")` returns the first one in Z order → we must come
        // BEFORE explorer's to intercept the tray's WM_COPYDATA.
        raise_spy(hwnd);
        REAL_TRAY.with(|c| c.set(find_real_tray(hwnd)));

        // Broadcasts TaskbarCreated → the apps re-add their icons (we capture the initial state).
        let taskbar_created = RegisterWindowMessageW(w!("TaskbarCreated"));
        let _ = SendNotifyMessageW(HWND_BROADCAST, taskbar_created, WPARAM(0), LPARAM(0));
        eprintln!("[systray] spy host active (TaskbarCreated broadcast sent)");

        // Thread timer (500 ms): we **re-assert topmost** continuously to remain the window that
        // `FindWindow("Shell_TrayWnd")` returns FIRST (otherwise explorer raises its taskbar again
        // → we would stop capturing additions/updates). Without this, we freeze on the initial
        // capture. `hwnd=None` → `WM_TIMER` arrives in the loop (null msg.hwnd), not in the
        // wndproc.
        let timer = SetTimer(None, 1, 500, None);
        let mut recapture_ticks = DELAYED_RECAPTURE_TICKS;
        let mut repair_ticks = REPAIR_INTERVAL_TICKS;

        let mut msg = MSG::default();
        loop {
            let ret = GetMessageW(&mut msg, None, 0, 0).0;
            if ret <= 0 {
                eprintln!("[systray] message loop ended (GetMessage ret={ret})");
                break;
            }
            if msg.message == WM_TIMER {
                crate::watch_trace::tick("timer");
                crate::watch_trace::report_if_due();
                on_tick();
                if should_stop() {
                    break;
                }
                raise_spy(hwnd);
                // Purge of dead owners: same continuous validation as the real taskbar. One
                // `IsWindow` per icon every 500 ms — negligible.
                purge_dead_owners();
                // The first broadcast follows the creation of the spy immediately. During the
                // burst, each synchronous relay can put Explorer back in front of us before the
                // mailbox re-asserts topmost; some apps (Teams) then escape the capture. A single
                // deferred recapture, after four stable ticks, covers this race without turning
                // TaskbarCreated into polling.
                if recapture_ticks > 0 {
                    recapture_ticks -= 1;
                    if recapture_ticks == 0 {
                        let _ = SendNotifyMessageW(
                            HWND_BROADCAST,
                            taskbar_created,
                            WPARAM(0),
                            LPARAM(0),
                        );
                        eprintln!(
                            "[systray] TaskbarCreated recapture deferred until topmost settles"
                        );
                    }
                } else if repair_ticks > 0 {
                    repair_ticks -= 1;
                } else {
                    repair_ticks = REPAIR_INTERVAL_TICKS;
                    request_missing_callbacks(taskbar_created);
                }
                continue;
            }
            if msg.message == WM_TRAY_DRAIN {
                crate::watch_trace::tick("drain");
                crate::watch_trace::measure("drain", drain_mailbox);
                continue;
            }
            crate::watch_trace::tick("other message");
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if timer != 0 {
            let _ = KillTimer(None, timer);
        }
        let _ = DestroyWindow(hwnd);
        SELF_HWND.with(|cell| cell.set(0));
        SINK.with(|sink| *sink.borrow_mut() = None);
    }
}

/// Gesture performed on a tray icon. Some apps listen **only** to the double click (SteelSeries
/// GG): the taskbar relays the gesture, it is up to the app to react to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    /// Second click of a left double click (the first one has already been relayed as
    /// [`Button::Left`], exactly as Windows does).
    LeftDouble,
}

/// Resolves the application identity of a tray icon's owner without exposing any `HWND`.
///
/// Packaged applications may register their icon from a `*.Root.exe` stub (WhatsApp in particular).
/// That stub's path only carries a generic placeholder; the process AUMID lets the icon cache query
/// `AppsFolder` and obtain the real logo.
///
/// The calling thread must have initialized COM for the window property to be readable. The
/// per-process resolution and the `exe` fallback remain available without COM.
pub fn app_identity(owner: i64, exe: Option<&str>) -> AppIdentity {
    let exe = exe.map(str::to_owned);
    identity::identify(HWND(owner as *mut core::ffi::c_void), "", &exe)
}

/// The **conclusion** event that the real taskbar emits after the raw mouse messages, and that many
/// `NOTIFYICON_VERSION_4` apps listen to **instead**: `NIN_SELECT` on left click, `WM_CONTEXTMENU`
/// on right click. In the classic protocol there is none: `WM_LBUTTONUP` / `WM_RBUTTONUP` are
/// authoritative.
///
/// This is the key to the "right click ok, left click inert" symptom: we only posted the right-hand
/// counterpart. The double click has no `NIN_*` — `WM_LBUTTONDBLCLK` **is** its event.
fn finish_event(button: Button, version: u32) -> Option<u32> {
    if version < 4 {
        return None;
    }
    match button {
        Button::Left => Some(NIN_SELECT),
        Button::Right => Some(WM_CONTEXTMENU),
        Button::LeftDouble => None,
    }
}

/// The sequence of messages the real taskbar posts for this gesture, in order.
///
/// The second click of a double click is **not** a new `WM_LBUTTONDOWN`: Windows substitutes
/// `WM_LBUTTONDBLCLK`. An app that only listens to it (SteelSeries GG) stays deaf to everything
/// else.
fn click_sequence(button: Button, version: u32) -> Vec<u32> {
    let mut msgs = match button {
        Button::Left => vec![WM_LBUTTONDOWN, WM_LBUTTONUP],
        Button::Right => vec![WM_RBUTTONDOWN, WM_RBUTTONUP],
        Button::LeftDouble => vec![WM_LBUTTONDBLCLK, WM_LBUTTONUP],
    };
    msgs.extend(finish_event(button, version));
    msgs
}

/// Explorer-owned notification icons implement the documented v4 replacement events literally:
/// `NIN_SELECT` replaces the left-button release and `WM_CONTEXTMENU` replaces the right-button
/// release. Sending both releases toggles some system flyouts twice, so they appear to do nothing.
fn shell_click_sequence(button: Button, version: u32) -> Vec<u32> {
    if version < 4 {
        return click_sequence(button, version);
    }
    match button {
        Button::Left => vec![WM_LBUTTONDOWN, NIN_SELECT],
        Button::Right => vec![WM_RBUTTONDOWN, WM_CONTEXTMENU],
        Button::LeftDouble => vec![WM_LBUTTONDBLCLK, WM_LBUTTONUP],
    }
}

fn centered_icon_rect(point: POINT, bounds: RECT) -> RECT {
    let max_left = (bounds.right - VIRTUAL_ICON_SIZE).max(bounds.left);
    let max_top = (bounds.bottom - VIRTUAL_ICON_SIZE).max(bounds.top);
    let left = (point.x - VIRTUAL_ICON_SIZE / 2).clamp(bounds.left, max_left);
    let top = (point.y - VIRTUAL_ICON_SIZE / 2).clamp(bounds.top, max_top);
    RECT {
        left,
        top,
        right: left + VIRTUAL_ICON_SIZE,
        bottom: top + VIRTUAL_ICON_SIZE,
    }
}

fn virtual_icon_rect(point: POINT) -> RECT {
    let monitor = unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) };
    let mut info: MONITORINFOEXW = unsafe { std::mem::zeroed() };
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if unsafe { GetMonitorInfoW(monitor, &mut info.monitorInfo) }.as_bool() {
        centered_icon_rect(point, info.monitorInfo.rcMonitor)
    } else {
        centered_icon_rect(
            point,
            RECT {
                left: i16::MIN as i32,
                top: i16::MIN as i32,
                right: i16::MAX as i32,
                bottom: i16::MAX as i32,
            },
        )
    }
}

fn remember_virtual_icon_rect(owner: i64, uid: u32, point: POINT) {
    let rect = virtual_icon_rect(point);
    let updated = Instant::now();
    if let Ok(mut rects) = VIRTUAL_ICON_RECTS.lock() {
        rects.retain(|_, value| value.updated.elapsed() <= VIRTUAL_RECT_TTL);
        rects.insert((owner, uid), VirtualIconRect { rect, updated });
    }
}

fn forget_virtual_icon_rect(owner: i64, uid: u32) {
    if let Ok(mut rects) = VIRTUAL_ICON_RECTS.lock() {
        rects.remove(&(owner, uid));
    }
}

fn pack_signed_pair(x: i32, y: i32) -> isize {
    let low = u32::from(x as i16 as u16);
    let high = u32::from(y as i16 as u16) << 16;
    (low | high) as isize
}

fn tray_rect_query_reply(sender: WPARAM, copy: &COPYDATASTRUCT) -> Option<LRESULT> {
    if copy.dwData != TRAY_RECT_DWDATA || copy.lpData.is_null() || copy.cbData < 28 {
        return None;
    }
    // SAFETY: `copy` is valid during the synchronous `WM_COPYDATA` and `cbData` bounds the read.
    let bytes =
        unsafe { std::slice::from_raw_parts(copy.lpData as *const u8, copy.cbData as usize) };
    if rd_u32(bytes, 0)? != NI_SIGNATURE {
        return None;
    }
    let operation = rd_u32(bytes, 4)?;
    let uid = rd_u32(bytes, 24)?;
    let owner = sender.0 as i64;
    // WndProc: never wait on a lock held by the command thread. In case of infinitesimal
    // contention, the calling path simply relays the request to Explorer.
    let mut rects = VIRTUAL_ICON_RECTS.try_lock().ok()?;
    let value = *rects.get(&(owner, uid))?;
    if value.updated.elapsed() > VIRTUAL_RECT_TTL {
        rects.remove(&(owner, uid));
        return None;
    }
    let packed = match operation {
        TRAY_RECT_POSITION => pack_signed_pair(value.rect.left, value.rect.top),
        TRAY_RECT_SIZE => pack_signed_pair(
            value.rect.right - value.rect.left,
            value.rect.bottom - value.rect.top,
        ),
        _ => return None,
    };
    Some(LRESULT(packed))
}

struct OwnerWindows {
    pid: u32,
    visible_only: bool,
    windows: HashSet<isize>,
}

extern "system" fn collect_owner_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `EnumWindows` calls this callback synchronously while the context pointed to by
    // `lparam` remains alive and exclusively borrowed.
    let context = unsafe { &mut *(lparam.0 as *mut OwnerWindows) };
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == context.pid && (!context.visible_only || unsafe { IsWindowVisible(hwnd) }.as_bool()) {
        context.windows.insert(hwnd.0 as isize);
    }
    BOOL(1)
}

fn owner_pid(owner: HWND) -> Option<u32> {
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(owner, Some(&mut pid));
    }
    (pid != 0).then_some(pid)
}

fn visible_owner_windows(pid: u32) -> HashSet<isize> {
    owner_windows(pid, true)
}

/// Top-level windows of a process: the ones a broadcast reaches.
fn owner_windows(pid: u32, visible_only: bool) -> HashSet<isize> {
    let mut context = OwnerWindows {
        pid,
        visible_only,
        windows: HashSet::new(),
    };
    let context_ptr = &mut context as *mut OwnerWindows as isize;
    let _ = unsafe { EnumWindows(Some(collect_owner_window), LPARAM(context_ptr)) };
    context.windows
}

fn window_class(hwnd: HWND) -> String {
    let mut value = [0u16; 256];
    let len = unsafe { GetClassNameW(hwnd, &mut value) };
    String::from_utf16_lossy(&value[..len.max(0) as usize])
}

fn is_menu_popup(hwnd: HWND, rect: RECT) -> bool {
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    if width <= 0 || height <= 0 || width > MAX_MENU_DIMENSION || height > MAX_MENU_DIMENSION {
        return false;
    }
    let class = window_class(hwnd);
    if matches!(class.as_str(), "SysShadow" | "tooltips_class32") {
        return false;
    }
    if class == "#32768" || class.starts_with("WindowsForms10.Window.") {
        return true;
    }
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
    style & WS_POPUP.0 != 0 && style & WS_CAPTION.0 == 0
}

fn monitor_work_area(point: POINT) -> RECT {
    let monitor = unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) };
    let mut info: MONITORINFOEXW = unsafe { std::mem::zeroed() };
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if unsafe { GetMonitorInfoW(monitor, &mut info.monitorInfo) }.as_bool() {
        info.monitorInfo.rcWork
    } else {
        RECT {
            left: i16::MIN as i32,
            top: i16::MIN as i32,
            right: i16::MAX as i32,
            bottom: i16::MAX as i32,
        }
    }
}

fn positioned_menu_rect(anchor: POINT, work: RECT, width: i32, height: i32) -> RECT {
    let horizontal_middle = work.left + (work.right - work.left) / 2;
    let vertical_middle = work.top + (work.bottom - work.top) / 2;
    let desired_left = if anchor.x < horizontal_middle {
        anchor.x + MENU_ANCHOR_GAP
    } else {
        anchor.x - MENU_ANCHOR_GAP - width
    };
    let desired_top = if anchor.y < vertical_middle {
        anchor.y + MENU_ANCHOR_GAP
    } else {
        anchor.y - MENU_ANCHOR_GAP - height
    };
    let max_left = (work.right - width).max(work.left);
    let max_top = (work.bottom - height).max(work.top);
    let left = desired_left.clamp(work.left, max_left);
    let top = desired_top.clamp(work.top, max_top);
    RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

fn reposition_menu_after_activation(owner: HWND, anchor: POINT, baseline: HashSet<isize>) {
    let Some(pid) = owner_pid(owner) else {
        return;
    };
    thread::spawn(move || {
        let deadline = Instant::now() + MENU_WATCH_DURATION;
        while Instant::now() < deadline {
            let current = visible_owner_windows(pid);
            for raw in current.difference(&baseline) {
                let hwnd = HWND(*raw as *mut core::ffi::c_void);
                let mut rect = RECT::default();
                if unsafe { GetWindowRect(hwnd, &mut rect) }.is_err() || !is_menu_popup(hwnd, rect)
                {
                    continue;
                }
                let target = positioned_menu_rect(
                    anchor,
                    monitor_work_area(anchor),
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                );
                let result = unsafe {
                    SetWindowPos(
                        hwnd,
                        None,
                        target.left,
                        target.top,
                        0,
                        0,
                        SWP_ASYNCWINDOWPOS
                            | SWP_NOACTIVATE
                            | SWP_NOOWNERZORDER
                            | SWP_NOSIZE
                            | SWP_NOZORDER,
                    )
                };
                if result.is_ok() {
                    eprintln!(
                        "[systray] third-party menu repositioned (pid={pid}, class={}, {}x{}, anchor={},{} → {},{})",
                        window_class(hwnd),
                        rect.right - rect.left,
                        rect.bottom - rect.top,
                        anchor.x,
                        anchor.y,
                        target.left,
                        target.top
                    );
                    return;
                }
            }
            thread::sleep(MENU_WATCH_INTERVAL);
        }
    });
}

/// Sends a click back to the **owning** app of a tray icon (interaction). Reproduces the
/// callback protocol: the window is brought to the foreground (necessary for a context menu to be
/// displayed **and** to close), then its `uCallbackMessage` is **posted** to it with the gesture's
/// `click_sequence` — encoding according to the `version` (classic: `wParam=uID`,
/// `lParam=message`; `NOTIFYICON_VERSION_4`: `wParam=coords`, `lParam=(message, uID)`). Posted
/// (non-blocking), never synchronous to a third-party HWND.
pub fn activate(
    owner: i64,
    uid: u32,
    callback: u32,
    version: u32,
    button: Button,
    shell_owned: bool,
) {
    let hwnd = HWND(owner as *mut core::ffi::c_void);
    // SAFETY: POSTED messages (non-blocking) to a third-party HWND; foreground requested
    // beforehand.
    unsafe {
        let mut point = POINT::default();
        let _ = GetCursorPos(&mut point);
        let menu_baseline =
            (button == Button::Right).then(|| owner_pid(hwnd).map(visible_owner_windows));
        remember_virtual_icon_rect(owner, uid, point);
        let _ = SetForegroundWindow(hwnd);
        let sequence = if shell_owned {
            shell_click_sequence(button, version)
        } else {
            click_sequence(button, version)
        };
        for msg in sequence {
            post_callback(hwnd, callback, uid, version, msg, point);
        }
        if let Some(Some(baseline)) = menu_baseline {
            reposition_menu_after_activation(hwnd, point, baseline);
        }
    }
}

/// Posts an icon callback message, encoded according to the contract version.
unsafe fn post_callback(
    hwnd: HWND,
    callback: u32,
    uid: u32,
    version: u32,
    mouse_msg: u32,
    point: POINT,
) {
    let (wparam, lparam) = if version >= 4 {
        let wp = pack_signed_pair(point.x, point.y) as usize;
        let lp = ((mouse_msg as isize) & 0xffff) | (((uid as isize) & 0xffff) << 16);
        (wp, lp)
    } else {
        (uid as usize, mouse_msg as isize)
    };
    let _ = unsafe { PostMessageW(Some(hwnd), callback, WPARAM(wparam), LPARAM(lparam)) };
}

/// An item is only admissible if its owner window **exists**: `owner` non-null **and** alive
/// (`IsWindow`). This is the validation the real taskbar applies — a `Shell_NotifyIcon` with a null
/// or dead HWND would give a phantom icon (no callback, no exe, no icon) rendered as "•".
fn owner_is_live(owner: i64) -> bool {
    // SAFETY: read-only on an arbitrary HWND (IsWindow tolerates any value).
    owner != 0 && unsafe { IsWindow(Some(HWND(owner as *mut core::ffi::c_void))).as_bool() }
}

/// Finds explorer's `Shell_TrayWnd` (the first top-level of this class that is not ours).
unsafe fn find_real_tray(mine: HWND) -> isize {
    let class = w!("Shell_TrayWnd");
    let mut after: Option<HWND> = None;
    for _ in 0..16 {
        let Ok(h) = (unsafe { FindWindowExW(None, after, class, PCWSTR::null()) }) else {
            break;
        };
        if h.0.is_null() {
            break;
        }
        if h != mine {
            return h.0 as isize;
        }
        after = Some(h);
    }
    0
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: on WM_COPYDATA, `lparam` points to a valid COPYDATASTRUCT for the duration of the
    // call.
    unsafe {
        if msg == WM_COPYDATA && lparam.0 != 0 {
            let cds = &*(lparam.0 as *const COPYDATASTRUCT);
            // The spy is the `Shell_TrayWnd` shell32 finds first, so every AppBar message
            // of the session (`dwData` 0, the taskbar-hider's included) goes through this thread
            // before it is relayed to Explorer, like the icons' own (`dwData` 1).
            crate::watch_trace::note(copydata_kind(cds.dwData));
            if let Some(reply) = tray_rect_query_reply(wparam, cds) {
                return reply;
            }
            if cds.dwData == TRAY_DWDATA
                && !cds.lpData.is_null()
                && cds.cbData > 0
                && cds.cbData as usize <= MAX_TRAY_COPYDATA
            {
                let buf = std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize);
                if let Some((op, flags, item)) = parse(buf) {
                    enqueue_raw(
                        hwnd,
                        RawTrayEvent {
                            op,
                            flags,
                            item,
                            sender: wparam.0 as i64,
                            bytes: cds.cbData,
                        },
                    );
                }
            }
            // Relay to the real tray (safety net: if loof dies, the native taskbar keeps the
            // icons). The relay remains synchronous because `WM_COPYDATA` requires it, but it is
            // bounded: a frozen Explorer does not hold the third-party caller indefinitely. The
            // send can make Explorer rise again: see below.
            let me = SELF_HWND.try_with(Cell::get).unwrap_or(0);
            let mut real = REAL_TRAY.try_with(Cell::get).unwrap_or(0);
            // The tray HWND is resolved once at startup; if Explorer restarts (crash/update) that
            // handle dies and the safety-net relay would silently target a dead window forever.
            // Re-resolve lazily whenever the cached handle is gone.
            if real == 0 || !IsWindow(Some(HWND(real as *mut _))).as_bool() {
                real = find_real_tray(HWND(me as *mut _));
                let _ = REAL_TRAY.try_with(|c| c.set(real));
            }
            let mut relayed = None;
            if real != 0 && real != me {
                let mut relay_result = 0usize;
                let sent = crate::watch_trace::measure("· explorer relay", || {
                    SendMessageTimeoutW(
                        HWND(real as *mut _),
                        WM_COPYDATA,
                        wparam,
                        lparam,
                        SMTO_ABORTIFHUNG | SMTO_BLOCK,
                        EXPLORER_RELAY_TIMEOUT_MS,
                        Some(&mut relay_result),
                    )
                });
                if sent.0 != 0 {
                    relayed = Some(relay_result);
                }
            }
            // Back in front before the sender resumes. On `TaskbarCreated`, an app deletes its icon
            // then adds it at once: left to the pump, our return came too late and the addition
            // went to Explorer alone. The next partial update then created an icon without a
            // callback, deaf to every click (Discord).
            if cds.dwData == TRAY_DWDATA {
                raise_spy(hwnd);
            }
            return LRESULT(relay_reply(cds.dwData, relayed));
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

/// `dwData` of an AppBar message (`SHAppBarMessage`).
const APPBAR_DWDATA: usize = 0;

/// What the spy answers to a `WM_COPYDATA`, with Explorer's own answer when the relay got one.
///
/// An AppBar message and the icons' rectangle are questions: the caller reads the answer, so it
/// is Explorer's. Before, every AppBar message got 1: `ABM_GETSTATE` read "auto-hide on"
/// once the spy existed, so gloof never set it and a hidden side taskbar kept its strip of the
/// work area; `ABM_GETAUTOHIDEBAR` named a bar on every edge. An icon message is acknowledged
/// whatever Explorer says: the spy handles it, Explorer is only the safety net.
fn relay_reply(data: usize, relayed: Option<usize>) -> isize {
    match data {
        APPBAR_DWDATA | TRAY_RECT_DWDATA => relayed.unwrap_or(0) as isize,
        _ => 1,
    }
}

/// The trace's name for a `WM_COPYDATA` the spy receives, by its `dwData`.
fn copydata_kind(data: usize) -> &'static str {
    match data {
        APPBAR_DWDATA => "copydata appbar",
        TRAY_DWDATA => "copydata icon",
        TRAY_RECT_DWDATA => "copydata icon rect",
        _ => "copydata other",
    }
}

fn enqueue_raw(hwnd: HWND, event: RawTrayEvent) {
    let should_wake = MAILBOX
        .try_with(|mailbox| {
            if let Ok(mut mailbox) = mailbox.try_borrow_mut() {
                mailbox.push(event);
                let should_wake = !mailbox.wake_posted;
                mailbox.wake_posted = true;
                should_wake
            } else {
                false
            }
        })
        .unwrap_or(false);
    // A window message wakes the pump, but `run` intercepts it before `DispatchMessageW`: the
    // expensive consumer therefore never executes inside `wndproc`.
    if should_wake {
        let _ = unsafe { PostMessageW(Some(hwnd), WM_TRAY_DRAIN, WPARAM(0), LPARAM(0)) };
    }
}

fn drain_mailbox() {
    let (events, overflowed) = MAILBOX.with(|mailbox| {
        let mut mailbox = mailbox.borrow_mut();
        let events = mailbox.events.drain(..).collect::<Vec<_>>();
        let overflowed = std::mem::take(&mut mailbox.overflowed);
        mailbox.wake_posted = false;
        (events, overflowed)
    });

    if overflowed {
        reset_after_overflow();
    }
    for mut raw in events {
        if (raw.op == NIM_ADD || raw.op == NIM_MODIFY) && !owner_is_live(raw.item.owner) {
            let sender = crate::filter::exe_of(HWND(raw.sender as *mut _));
            eprintln!(
                "[systray] item without a valid owner ignored (op={}, owner=0x{:x}, cb={} B, sender={})",
                raw.op,
                raw.item.owner,
                raw.bytes,
                sender.as_deref().unwrap_or("?")
            );
            continue;
        }
        if raw.op == NIM_ADD || raw.op == NIM_MODIFY {
            raw.item.exe = crate::filter::exe_of(HWND(raw.item.owner as *mut core::ffi::c_void));
        }
        apply(raw.op, raw.flags, raw.item);
    }
    if overflowed {
        let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
        let _ =
            unsafe { SendNotifyMessageW(HWND_BROADCAST, taskbar_created, WPARAM(0), LPARAM(0)) };
        eprintln!("[systray] mailbox full → state cleared and TaskbarCreated recapture requested");
    }
    let me = SELF_HWND.with(Cell::get);
    if me != 0 {
        raise_spy(HWND(me as *mut _));
    }
}

fn reset_after_overflow() {
    let removed = STATE.with(|state| {
        state
            .borrow_mut()
            .drain()
            .map(|((owner, uid), _)| SystrayEvent::Removed { owner, uid })
            .collect::<Vec<_>>()
    });
    for event in removed {
        if let SystrayEvent::Removed { owner, uid } = &event {
            forget_virtual_icon_rect(*owner, *uid);
        }
        emit(event);
    }
}

fn valid_contract_version(version: u32) -> bool {
    matches!(version, NOTIFYICON_VERSION | NOTIFYICON_VERSION_4)
}

fn declared_contract_version(op: u32, version: u32) -> Option<u32> {
    (op == NIM_SETVERSION).then(|| {
        if valid_contract_version(version) {
            version
        } else {
            0
        }
    })
}

/// Keeps the contract version on the owner HWND, with a distinct property per `uID`.
///
/// Some applications (Teams) emit `NIM_SETVERSION` when the application starts, but answer a later
/// `TaskbarCreated` with `NIM_ADD` only. A loof restart then lost version 4 while the third-party
/// HWND stayed alive. A window property survives the loof process that set it, remains tied to this
/// exact instance of the owner and disappears automatically with the HWND. It is deliberately not
/// removed on `NIM_DELETE`: Teams may delete then re-add the same icon during a handoff without
/// repeating `NIM_SETVERSION`.
/// The name keeps its `loof` prefix, invisible to the user: the version must also
/// survive the handover from a `loof`-era core to a gloof core.
fn contract_version_property(uid: u32) -> Vec<u16> {
    format!("loof.systray.contract_version.{uid}")
        .encode_utf16()
        .chain(Some(0))
        .collect()
}

fn remember_contract_version(owner: i64, uid: u32, version: u32) {
    let hwnd = HWND(owner as *mut core::ffi::c_void);
    let property = contract_version_property(uid);
    let property = PCWSTR(property.as_ptr());
    unsafe {
        if valid_contract_version(version) {
            let value = HANDLE(version as usize as *mut core::ffi::c_void);
            let _ = SetPropW(hwnd, property, Some(value));
        } else {
            let _ = RemovePropW(hwnd, property);
        }
    }
}

fn remembered_contract_version(owner: i64, uid: u32) -> u32 {
    let hwnd = HWND(owner as *mut core::ffi::c_void);
    let property = contract_version_property(uid);
    let value = unsafe { GetPropW(hwnd, PCWSTR(property.as_ptr())) };
    let version = value.0 as usize as u32;
    if valid_contract_version(version) {
        version
    } else {
        0
    }
}

/// Applies a tray operation to the current state and emits the corresponding normalized event.
fn apply(op: u32, flags: u32, mut item: TrayItem) {
    let key = item.key();
    let event = STATE.with(|s| {
        let mut map = s.borrow_mut();
        match op {
            NIM_ADD | NIM_MODIFY => {
                // main's NIF-flag merge (richer than the audit's F25 fix: also carries the contract
                // version by HWND) supersedes it. See retain_only_flagged_fields /
                // merge_flagged_fields below.
                item = retain_only_flagged_fields(item, flags);
                let existed = map.contains_key(&key);
                if let Some(current) = map.get(&key) {
                    item = merge_flagged_fields(current, item, flags);
                } else {
                    item.version = remembered_contract_version(key.0, key.1);
                }
                map.insert(key, item.clone());
                Some(if existed {
                    SystrayEvent::Modified(item)
                } else {
                    SystrayEvent::Added(item)
                })
            }
            NIM_SETVERSION => {
                let version =
                    declared_contract_version(op, item.version).expect("NIM_SETVERSION branch");
                remember_contract_version(key.0, key.1, version);
                if let Some(cur) = map.get_mut(&key) {
                    cur.version = version;
                    Some(SystrayEvent::Modified(cur.clone()))
                } else {
                    None
                }
            }
            NIM_DELETE => {
                if map.remove(&key).is_some() {
                    forget_virtual_icon_rect(key.0, key.1);
                    Some(SystrayEvent::Removed {
                        owner: key.0,
                        uid: key.1,
                    })
                } else {
                    None
                }
            }
            _ => None, // NIM_SETFOCUS and others: ignored
        }
    });
    if let Some(event) = event {
        emit(event);
    }
}

fn retain_only_flagged_fields(mut item: TrayItem, flags: u32) -> TrayItem {
    // The version never belongs to NIM_ADD/MODIFY: the union then carries a timeout or unrelated
    // bytes. Only NIM_SETVERSION, or the restored HWND property, can define it.
    item.version = 0;
    if flags & NIF_MESSAGE == 0 {
        item.callback = 0;
    }
    if flags & NIF_ICON == 0 {
        item.icon = 0;
    }
    if flags & NIF_TIP == 0 {
        item.tooltip.clear();
    }
    item
}

/// Merges a `NIM_ADD` / `NIM_MODIFY` declaration with the current item according to `uFlags`.
///
/// The `NOTIFYICONDATA` contract makes unflagged members undefined. Many apps zero them out on an
/// isolated `NIF_TIP` or `NIF_ICON`: copying them wholesale then makes the icon inert
/// (`callback = 0`, Teams case) or makes it lose its visual/tooltip.
fn merge_flagged_fields(current: &TrayItem, mut incoming: TrayItem, flags: u32) -> TrayItem {
    if flags & NIF_MESSAGE == 0 {
        incoming.callback = current.callback;
    }
    if flags & NIF_ICON == 0 {
        incoming.icon = current.icon;
    }
    if flags & NIF_TIP == 0 {
        incoming.tooltip.clone_from(&current.tooltip);
    }
    if incoming.exe.is_none() {
        incoming.exe.clone_from(&current.exe);
    }
    // The contract version is only carried by `NIM_SETVERSION`.
    incoming.version = current.version;
    incoming
}

fn emit(event: SystrayEvent) {
    SINK.with(|s| {
        if let Some(sink) = s.borrow_mut().as_mut() {
            sink(event);
        }
    });
}

/// Purges the entries whose owner window is **dead**. An app that updates itself dies without
/// `NIM_DELETE`; its successor re-registers with a **different** HWND → without a purge, the icon
/// appears twice (Spark case). The real taskbar applies the same validation: an icon whose owner no
/// longer exists disappears. Called on the thread timer (500 ms).
fn purge_dead_owners() {
    let mut removed = Vec::new();
    STATE.with(|s| {
        s.borrow_mut().retain(|&(owner, uid), _| {
            let live = owner_is_live(owner);
            if !live {
                removed.push((owner, uid));
            }
            live
        });
    });
    // Emissions outside the STATE borrow (the sink may be arbitrary).
    for (owner, uid) in removed {
        forget_virtual_icon_rect(owner, uid);
        eprintln!("[systray] dead owner purged (owner=0x{owner:x}, uid={uid})");
        emit(SystrayEvent::Removed { owner, uid });
    }
}

/// Whether the icon belongs to Explorer, whose system icons may have no callback at all.
pub fn is_shell_owned(exe: Option<&str>) -> bool {
    exe.and_then(|path| std::path::Path::new(path).file_name())
        .is_some_and(|name| name.eq_ignore_ascii_case("explorer.exe"))
}

/// Icons to ask again, after counting this request. An icon that got its callback, or whose owner
/// died, starts afresh; one merely removed keeps its count, since the app deletes it to answer us.
fn due_repairs(
    state: &HashMap<(i64, u32), TrayItem>,
    attempts: &mut HashMap<(i64, u32), u8>,
    is_live: impl Fn(i64) -> bool,
) -> Vec<(i64, u32)> {
    attempts
        .retain(|key, _| is_live(key.0) && state.get(key).is_none_or(|item| item.callback == 0));
    state
        .values()
        .filter(|item| item.callback == 0 && !is_shell_owned(item.exe.as_deref()))
        .filter_map(|item| {
            let count = attempts.entry(item.key()).or_default();
            (*count < MAX_REPAIR_ATTEMPTS).then(|| {
                *count += 1;
                item.key()
            })
        })
        .collect()
}

/// Asks the owners of the icons without a callback to register them again.
///
/// An icon whose `NIM_ADD` escaped us is only known by its partial updates: it shows, but we have
/// nowhere to send its clicks. `TaskbarCreated` makes the app declare it in full; only the windows
/// of that process get it, so the other icons do not move.
fn request_missing_callbacks(taskbar_created: u32) {
    let due = STATE.with(|state| {
        REPAIRS
            .with(|repairs| due_repairs(&state.borrow(), &mut repairs.borrow_mut(), owner_is_live))
    });
    let mut asked = HashSet::new();
    for (owner, uid) in due {
        let Some(pid) = owner_pid(HWND(owner as *mut core::ffi::c_void)) else {
            continue;
        };
        eprintln!(
            "[systray] icon without a callback, registration requested (pid={pid}, uid={uid})"
        );
        if !asked.insert(pid) {
            continue;
        }
        for window in owner_windows(pid, false) {
            let window = HWND(window as *mut core::ffi::c_void);
            // SAFETY: message POSTED (non-blocking) to a third-party HWND.
            let _ = unsafe { PostMessageW(Some(window), taskbar_created, WPARAM(0), LPARAM(0)) };
        }
    }
}

/// Parses a tray `WM_COPYDATA` buffer into `(dwMessage, uFlags, TrayItem)`. `None` if the signature
/// is absent or the buffer too short. **Observed layout** (x64): sig `@0`, dwMessage
/// `@4`, cbSize `@8`, hWnd `@12` (32 bits), uID `@16`, uFlags `@20`, uCallbackMessage `@24`, hIcon
/// `@28`, szTip `@32`.
fn parse(buf: &[u8]) -> Option<(u32, u32, TrayItem)> {
    if buf.len() < 32 || rd_u32(buf, 0)? != NI_SIGNATURE {
        return None;
    }
    let dw_message = rd_u32(buf, 4)?;
    let flags = rd_u32(buf, 20)?;
    // Filled in on `NIM_SETVERSION` only. Bounded → 0 (classic protocol) if the buffer is short
    // (old sender) or for the other messages.
    let version = if dw_message == NIM_SETVERSION {
        rd_u32(buf, OFF_UVERSION).unwrap_or(0)
    } else {
        0
    };
    let item = TrayItem {
        owner: rd_u32(buf, 12)? as i64,
        uid: rd_u32(buf, 16)?,
        callback: rd_u32(buf, 24)?,
        icon: rd_u32(buf, 28)? as i64,
        version,
        tooltip: read_tip(buf, 32),
        exe: None, // resolved by the caller (wndproc) from the owner HWND
    };
    Some((dw_message, flags, item))
}

/// Reads a little-endian `u32` at `off`, `None` if out of bounds.
fn rd_u32(buf: &[u8], off: usize) -> Option<u32> {
    buf.get(off..off + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// Reads a NUL-terminated WCHAR string at `off`, **skipping the leading NULs** (`szTip` alignment
/// variance depending on the app) and bounded to 128 characters / the buffer size.
fn read_tip(buf: &[u8], off: usize) -> String {
    let mut chars = Vec::new();
    let mut started = false;
    for i in 0..128 {
        let p = off + i * 2;
        let Some(b) = buf.get(p..p + 2) else { break };
        let c = u16::from_le_bytes([b[0], b[1]]);
        if c == 0 {
            if started {
                break; // end of string
            }
            continue; // leading NUL → skip
        }
        started = true;
        chars.push(c);
    }
    String::from_utf16_lossy(&chars)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An AppBar question gets Explorer's answer, not 1, and nothing when the relay failed;
    /// an icon message is acknowledged whatever Explorer says.
    #[test]
    fn the_spy_answers_an_appbar_question_with_explorers_answer() {
        const ABM_GETSTATE_AUTOHIDE_OFF: usize = 0;
        assert_eq!(
            relay_reply(APPBAR_DWDATA, Some(ABM_GETSTATE_AUTOHIDE_OFF)),
            0
        );
        assert_eq!(relay_reply(APPBAR_DWDATA, Some(2)), 2);
        assert_eq!(relay_reply(APPBAR_DWDATA, None), 0);
        assert_eq!(
            relay_reply(TRAY_RECT_DWDATA, Some(0x0030_0020)),
            0x0030_0020
        );
        assert_eq!(relay_reply(TRAY_DWDATA, Some(0)), 1);
        assert_eq!(relay_reply(TRAY_DWDATA, None), 1);
    }

    #[test]
    fn app_identity_falls_back_to_the_executable_for_an_invalid_owner() {
        assert_eq!(
            app_identity(0, Some(r"C:\Apps\Example.exe")),
            AppIdentity::Exe(r"C:\Apps\Example.exe".to_string())
        );
    }

    #[test]
    fn virtual_icon_rect_is_clamped_inside_each_screen_edge() {
        let bounds = RECT {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1440,
        };
        assert_eq!(
            centered_icon_rect(POINT { x: 2, y: 3 }, bounds),
            RECT {
                left: 0,
                top: 0,
                right: 16,
                bottom: 16,
            }
        );
        assert_eq!(
            centered_icon_rect(POINT { x: 2559, y: 1439 }, bounds),
            RECT {
                left: 2544,
                top: 1424,
                right: 2560,
                bottom: 1440,
            }
        );
    }

    #[test]
    fn top_bar_menu_is_moved_inside_the_work_area_with_a_cursor_gap() {
        let rect = positioned_menu_rect(
            POINT { x: 2000, y: 17 },
            RECT {
                left: 0,
                top: 34,
                right: 2560,
                bottom: 1440,
            },
            261,
            134,
        );
        assert_eq!(
            rect,
            RECT {
                left: 1731,
                top: 34,
                right: 1992,
                bottom: 168,
            }
        );
    }

    #[test]
    fn bottom_bar_menu_is_moved_above_and_clamped_to_the_work_area() {
        let rect = positioned_menu_rect(
            POINT { x: 100, y: 1423 },
            RECT {
                left: 0,
                top: 0,
                right: 2560,
                bottom: 1406,
            },
            393,
            446,
        );
        assert_eq!(
            rect,
            RECT {
                left: 108,
                top: 960,
                right: 501,
                bottom: 1406,
            }
        );
    }

    #[test]
    fn top_monitor_menu_keeps_negative_coordinates_on_that_monitor() {
        let rect = positioned_menu_rect(
            POINT { x: 2000, y: -1423 },
            RECT {
                left: 1190,
                top: -1406,
                right: 3750,
                bottom: 0,
            },
            208,
            50,
        );
        assert_eq!(
            rect,
            RECT {
                left: 2008,
                top: -1406,
                right: 2216,
                bottom: -1356,
            }
        );
    }

    #[test]
    fn signed_pair_preserves_negative_monitor_coordinates() {
        assert_eq!(pack_signed_pair(-8, -1440) as u32, 0xfa60_fff8);
    }

    #[test]
    fn get_rect_query_returns_the_recent_virtual_position_and_size() {
        let owner = 0x1234i64;
        let uid = 7u32;
        VIRTUAL_ICON_RECTS.lock().unwrap().insert(
            (owner, uid),
            VirtualIconRect {
                rect: RECT {
                    left: -20,
                    top: 30,
                    right: -4,
                    bottom: 46,
                },
                updated: Instant::now(),
            },
        );
        let mut bytes = vec![0u8; 40];
        bytes[0..4].copy_from_slice(&NI_SIGNATURE.to_le_bytes());
        bytes[4..8].copy_from_slice(&TRAY_RECT_POSITION.to_le_bytes());
        bytes[24..28].copy_from_slice(&uid.to_le_bytes());
        let mut copy = COPYDATASTRUCT {
            dwData: TRAY_RECT_DWDATA,
            cbData: bytes.len() as u32,
            lpData: bytes.as_mut_ptr().cast(),
        };
        assert_eq!(
            tray_rect_query_reply(WPARAM(owner as usize), &copy),
            Some(LRESULT(pack_signed_pair(-20, 30)))
        );
        bytes[4..8].copy_from_slice(&TRAY_RECT_SIZE.to_le_bytes());
        copy.lpData = bytes.as_mut_ptr().cast();
        assert_eq!(
            tray_rect_query_reply(WPARAM(owner as usize), &copy),
            Some(LRESULT(pack_signed_pair(16, 16)))
        );
        forget_virtual_icon_rect(owner, uid);
    }

    /// Builds a minimal SHELLTRAYDATA buffer to test the parsing.
    fn make(dw_message: u32, owner: u32, uid: u32, callback: u32, icon: u32, tip: &str) -> Vec<u8> {
        let mut b = vec![0u8; 32 + 256];
        b[0..4].copy_from_slice(&NI_SIGNATURE.to_le_bytes());
        b[4..8].copy_from_slice(&dw_message.to_le_bytes());
        b[12..16].copy_from_slice(&owner.to_le_bytes());
        b[16..20].copy_from_slice(&uid.to_le_bytes());
        b[20..24].copy_from_slice(&(NIF_MESSAGE | NIF_ICON | NIF_TIP).to_le_bytes());
        b[24..28].copy_from_slice(&callback.to_le_bytes());
        b[28..32].copy_from_slice(&icon.to_le_bytes());
        for (i, u) in tip.encode_utf16().enumerate() {
            b[32 + i * 2..32 + i * 2 + 2].copy_from_slice(&u.to_le_bytes());
        }
        b
    }

    /// In v4, each button has its conclusion event — and that is the one the apps listen to.
    /// Posting only one (`WM_CONTEXTMENU`) gave "right click ok, left click inert".
    #[test]
    fn v4_concludes_each_button_with_its_own_event() {
        assert_eq!(finish_event(Button::Left, 4), Some(NIN_SELECT));
        assert_eq!(finish_event(Button::Right, 4), Some(WM_CONTEXTMENU));
    }

    /// In the classic protocol there is no conclusion event: `WM_*BUTTONUP` is authoritative.
    /// (That is the case of Slack, which never sends `NIM_SETVERSION`.)
    #[test]
    fn classic_protocol_has_no_finish_event() {
        assert_eq!(finish_event(Button::Left, 0), None);
        assert_eq!(finish_event(Button::Right, 3), None);
    }

    /// The second click of a double click is not a `WM_LBUTTONDOWN`: Windows substitutes
    /// `WM_LBUTTONDBLCLK`, and it is the only message some apps listen to (SteelSeries GG).
    /// It has no conclusion `NIN_*` — it **is** the event.
    #[test]
    fn double_click_posts_dblclk_and_no_finish_event() {
        assert_eq!(
            click_sequence(Button::LeftDouble, 4),
            vec![WM_LBUTTONDBLCLK, WM_LBUTTONUP]
        );
        assert_eq!(finish_event(Button::LeftDouble, 4), None);
    }

    /// A single click's sequence gets its conclusion event in v4, not in classic.
    #[test]
    fn click_sequence_appends_finish_event_only_in_v4() {
        assert_eq!(
            click_sequence(Button::Left, 4),
            vec![WM_LBUTTONDOWN, WM_LBUTTONUP, NIN_SELECT]
        );
        assert_eq!(
            click_sequence(Button::Left, 0),
            vec![WM_LBUTTONDOWN, WM_LBUTTONUP]
        );
        assert_eq!(
            click_sequence(Button::Right, 4),
            vec![WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU]
        );
    }

    #[test]
    fn explorer_v4_icons_replace_releases_instead_of_toggling_twice() {
        assert_eq!(
            shell_click_sequence(Button::Left, 4),
            vec![WM_LBUTTONDOWN, NIN_SELECT]
        );
        assert_eq!(
            shell_click_sequence(Button::Right, 4),
            vec![WM_RBUTTONDOWN, WM_CONTEXTMENU]
        );
        assert_eq!(
            shell_click_sequence(Button::Left, 0),
            vec![WM_LBUTTONDOWN, WM_LBUTTONUP]
        );
    }

    /// The bug that made Teams / Webex / Discord insensitive to clicks: `uVersion` was read at
    /// `552` (the 256 **WCHAR** of `szInfo` counted as 256 bytes) instead of [`OFF_UVERSION`]. So
    /// we read empty text → `version = 0` for everyone → classic protocol posted to apps registered
    /// in `NOTIFYICON_VERSION_4`, which ignore it. Measured in production: `@808 = 4`.
    #[test]
    fn setversion_reads_uversion_at_the_right_offset() {
        let mut buf = make(NIM_SETVERSION, 0x1234, 0, 0, 0, "");
        buf.resize(1484, 0); // actual observed size of a tray WM_COPYDATA
        buf[552..556].copy_from_slice(&0u32.to_le_bytes()); // the old offset carries nothing
        buf[OFF_UVERSION..OFF_UVERSION + 4].copy_from_slice(&4u32.to_le_bytes());

        let (op, _, item) = parse(&buf).expect("parse");
        assert_eq!(op, NIM_SETVERSION);
        assert_eq!(item.version, 4, "uVersion must be read at {OFF_UVERSION}");
    }

    /// Only `NIM_SETVERSION` carries the version: an ADD whose buffer contains a 4 at this offset
    /// must not pass for v4 (the field is then the `uTimeout` union).
    #[test]
    fn only_setversion_carries_a_version() {
        let mut buf = make(NIM_ADD, 0x1234, 0, 0, 0, "");
        buf.resize(1484, 0);
        buf[OFF_UVERSION..OFF_UVERSION + 4].copy_from_slice(&4u32.to_le_bytes());
        let (_, _, item) = parse(&buf).expect("parse");
        assert_eq!(item.version, 0);
    }

    #[test]
    fn only_documented_contract_versions_are_remembered() {
        assert!(valid_contract_version(NOTIFYICON_VERSION));
        assert!(valid_contract_version(NOTIFYICON_VERSION_4));
        assert!(!valid_contract_version(0));
        assert!(!valid_contract_version(5));
    }

    #[test]
    fn contract_property_is_scoped_by_icon_uid() {
        let first = contract_version_property(0);
        let second = contract_version_property(7);
        assert_ne!(first, second);
        assert_eq!(first.last(), Some(&0));
        assert_eq!(
            String::from_utf16_lossy(&second[..second.len() - 1]),
            "loof.systray.contract_version.7"
        );
    }

    #[test]
    fn delete_does_not_erase_the_contract_needed_by_a_same_hwnd_readd() {
        assert_eq!(declared_contract_version(NIM_DELETE, 0), None);
        assert_eq!(
            declared_contract_version(NIM_SETVERSION, NOTIFYICON_VERSION_4),
            Some(NOTIFYICON_VERSION_4)
        );
        assert_eq!(declared_contract_version(NIM_SETVERSION, 99), Some(0));
    }

    /// An old sender sends a short structure: no union → classic protocol, no panic.
    #[test]
    fn short_buffer_falls_back_to_classic_protocol() {
        let buf = make(NIM_SETVERSION, 0x1234, 0, 0, 0, "");
        assert!(buf.len() < OFF_UVERSION);
        let (_, _, item) = parse(&buf).expect("parse");
        assert_eq!(item.version, 0);
    }

    #[test]
    fn parse_reads_fields_and_tip() {
        let buf = make(NIM_ADD, 0x2040e, 7, 0x4c8, 0x70111, "AMD Software");
        let (op, flags, item) = parse(&buf).expect("parse");
        assert_eq!(op, NIM_ADD);
        assert_eq!(flags, NIF_MESSAGE | NIF_ICON | NIF_TIP);
        assert_eq!(item.owner, 0x2040e);
        assert_eq!(item.uid, 7);
        assert_eq!(item.callback, 0x4c8);
        assert_eq!(item.icon, 0x70111);
        assert_eq!(item.tooltip, "AMD Software");
        assert_eq!(item.key(), (0x2040e, 7));
    }

    #[test]
    fn tip_only_modify_preserves_callback_icon_version_and_executable() {
        let current = TrayItem {
            owner: 0x60738,
            uid: 0,
            callback: 0x8001,
            icon: 0x70111,
            version: 4,
            tooltip: "Microsoft Teams".into(),
            exe: Some(r"C:\Program Files\WindowsApps\MSTeams\ms-teams.exe".into()),
        };
        let incoming = TrayItem {
            owner: current.owner,
            uid: current.uid,
            callback: 0,
            icon: 0,
            version: 0,
            tooltip: "Microsoft Teams | New activity".into(),
            exe: None,
        };

        let merged = merge_flagged_fields(&current, incoming, NIF_TIP);

        assert_eq!(merged.callback, current.callback);
        assert_eq!(merged.icon, current.icon);
        assert_eq!(merged.version, current.version);
        assert_eq!(merged.exe, current.exe);
        assert_eq!(merged.tooltip, "Microsoft Teams | New activity");
    }

    #[test]
    fn explicitly_flagged_callback_can_be_replaced() {
        let current = TrayItem {
            owner: 1,
            uid: 2,
            callback: 0x8001,
            icon: 3,
            version: 4,
            tooltip: "before".into(),
            exe: None,
        };
        let incoming = TrayItem {
            owner: current.owner,
            uid: current.uid,
            callback: 0x9001,
            icon: 0,
            version: 0,
            tooltip: String::new(),
            exe: None,
        };

        let merged = merge_flagged_fields(&current, incoming, NIF_MESSAGE);

        assert_eq!(merged.callback, 0x9001);
        assert_eq!(merged.icon, current.icon);
        assert_eq!(merged.tooltip, current.tooltip);
        assert_eq!(merged.version, current.version);
    }

    #[test]
    fn a_new_partial_item_discards_unflagged_buffer_values() {
        let incoming = TrayItem {
            owner: 1,
            uid: 2,
            callback: 0xdead,
            icon: 0xbeef,
            version: 4,
            tooltip: "undefined".into(),
            exe: Some("app.exe".into()),
        };

        let retained = retain_only_flagged_fields(incoming, NIF_TIP);

        assert_eq!(retained.callback, 0);
        assert_eq!(retained.icon, 0);
        assert_eq!(retained.version, 0, "NIM_ADD/MODIFY never carries uVersion");
        assert_eq!(retained.tooltip, "undefined");
        assert_eq!(retained.exe.as_deref(), Some("app.exe"));
    }

    fn tray_item(owner: i64, callback: u32, exe: &str) -> TrayItem {
        TrayItem {
            owner,
            uid: 3,
            callback,
            icon: 0,
            version: 0,
            tooltip: String::new(),
            exe: Some(exe.into()),
        }
    }

    fn state_of(items: impl IntoIterator<Item = TrayItem>) -> HashMap<(i64, u32), TrayItem> {
        items.into_iter().map(|item| (item.key(), item)).collect()
    }

    #[test]
    fn only_third_party_icons_without_a_callback_are_asked_again() {
        let state = state_of([
            tray_item(1, 0, r"C:\Apps\Discord.exe"),
            tray_item(2, 0x8001, r"C:\Apps\Other.exe"),
            tray_item(3, 0, r"C:\Windows\Explorer.EXE"),
        ]);

        let due = due_repairs(&state, &mut HashMap::new(), |_| true);

        assert_eq!(due, vec![(1, 3)]);
    }

    #[test]
    fn an_app_that_never_declares_a_callback_is_left_alone() {
        let state = state_of([tray_item(1, 0, "app.exe")]);
        let mut attempts = HashMap::new();
        for _ in 0..MAX_REPAIR_ATTEMPTS {
            assert_eq!(due_repairs(&state, &mut attempts, |_| true).len(), 1);
            // The app deletes its icon to answer: the count must survive it.
            due_repairs(&HashMap::new(), &mut attempts, |_| true);
        }

        assert!(due_repairs(&state, &mut attempts, |_| true).is_empty());
    }

    #[test]
    fn a_repaired_icon_or_a_dead_owner_starts_afresh() {
        let mut attempts = HashMap::from([((1, 3), 3), ((2, 3), 3)]);
        let state = state_of([tray_item(1, 0x8001, "app.exe")]);

        due_repairs(&state, &mut attempts, |owner| owner == 1);

        assert!(attempts.is_empty());
    }

    /// The addition missed, a partial update leaves the icon deaf; the full declaration that
    /// follows the request gives it its callback back.
    #[test]
    fn a_full_registration_repairs_an_icon_born_from_a_partial_update() {
        let owner = unsafe { windows::Win32::UI::WindowsAndMessaging::GetDesktopWindow() }.0 as i64;
        let declared = tray_item(owner, 0x8001, "app.exe");
        let callback = || STATE.with(|state| state.borrow()[&(owner, 3)].callback);

        apply(NIM_MODIFY, NIF_ICON, declared.clone());
        assert_eq!(callback(), 0);

        apply(NIM_DELETE, 0, declared.clone());
        apply(NIM_ADD, NIF_MESSAGE | NIF_ICON, declared);
        assert_eq!(callback(), 0x8001);
    }

    #[test]
    fn parse_rejects_without_signature() {
        let mut buf = make(NIM_ADD, 1, 1, 0, 0, "x");
        buf[0] = 0; // breaks the signature
        assert!(parse(&buf).is_none());
        assert!(parse(&[0u8; 8]).is_none()); // too short
    }

    /// A null or dead owner is not admissible (phantom icon otherwise — seen in real use: a `0:0`
    /// entry rendered as "•" in the bar).
    #[test]
    fn owner_is_live_rejects_null_and_dead_hwnd() {
        assert!(!owner_is_live(0));
        assert!(!owner_is_live(0xdead_0000)); // arbitrary value: no window lives there
    }

    /// The purge removes the entries with a dead owner (app updated without `NIM_DELETE`) and
    /// emits their `Removed`; the entries with a live owner stay. STATE/SINK are thread-locals and
    /// each libtest test has its own thread → no collision between tests.
    #[test]
    fn purge_removes_dead_owner_entries_and_emits_removed() {
        use std::cell::RefCell;
        use std::rc::Rc;
        let events: Rc<RefCell<Vec<SystrayEvent>>> = Rc::default();
        let collector = events.clone();
        SINK.with(|s| {
            *s.borrow_mut() = Some(Box::new(move |e| collector.borrow_mut().push(e)));
        });
        // SAFETY: read-only; the desktop is a live HWND guaranteed on an interactive session.
        let desktop =
            unsafe { windows::Win32::UI::WindowsAndMessaging::GetDesktopWindow() }.0 as i64;
        let item = |owner: i64, uid: u32| TrayItem {
            owner,
            uid,
            callback: 0,
            icon: 0,
            version: 0,
            tooltip: String::new(),
            exe: None,
        };
        let live = item(desktop, 1);
        let dead = item(0xdead_0000, 7);
        STATE.with(|s| {
            let mut map = s.borrow_mut();
            map.insert(live.key(), live.clone());
            map.insert(dead.key(), dead.clone());
        });

        purge_dead_owners();

        STATE.with(|s| {
            let map = s.borrow();
            assert!(map.contains_key(&live.key()), "the live one stays");
            assert!(!map.contains_key(&dead.key()), "the dead one is purged");
        });
        assert_eq!(
            *events.borrow(),
            vec![SystrayEvent::Removed {
                owner: 0xdead_0000,
                uid: 7
            }]
        );
    }

    /// Skipping the leading NULs recovers a shifted tooltip (observed alignment variance).
    #[test]
    fn read_tip_skips_leading_nul() {
        let mut buf = make(NIM_ADD, 1, 1, 0, 0, "");
        // Writes "\0Hello" starting at @32: a leading NUL, then the text.
        buf[32] = 0;
        buf[33] = 0;
        for (i, u) in "Hello".encode_utf16().enumerate() {
            buf[34 + i * 2..34 + i * 2 + 2].copy_from_slice(&u.to_le_bytes());
        }
        assert_eq!(read_tip(&buf, 32), "Hello");
    }

    #[test]
    fn raw_mailbox_is_bounded_and_coalesces_an_existing_icon_when_full() {
        let raw = |owner: i64, op| RawTrayEvent {
            op,
            flags: 0,
            item: TrayItem {
                owner,
                uid: 1,
                callback: 0,
                icon: 0,
                version: 0,
                tooltip: String::new(),
                exe: None,
            },
            sender: 0,
            bytes: 32,
        };
        let mut mailbox = TrayMailbox::new();
        for owner in 0..TRAY_MAILBOX_CAPACITY as i64 {
            mailbox.push(raw(owner + 1, NIM_MODIFY));
        }
        mailbox.push(raw(1, NIM_MODIFY));
        assert_eq!(mailbox.events.len(), TRAY_MAILBOX_CAPACITY);
        assert_eq!(mailbox.events.front().unwrap().op, NIM_MODIFY);
        assert!(!mailbox.overflowed);

        mailbox.push(raw(10_000, NIM_ADD));
        assert_eq!(mailbox.events.len(), TRAY_MAILBOX_CAPACITY);
        assert!(mailbox.overflowed);
    }
}
