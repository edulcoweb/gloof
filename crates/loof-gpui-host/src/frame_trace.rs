//! Render diagnostics (`LOOF_TRACE_FRAMES=1`): every second, for a view, the number of
//! renders and, among them, how many asked for another frame for each named reason. In release,
//! the host's error output goes into `ui-host.log` of the profile's log folder.

use std::time::{Duration, Instant};

#[derive(Default)]
pub struct FrameTrace {
    since: Option<Instant>,
    renders: u32,
    reasons: Vec<(&'static str, u32)>,
}

impl FrameTrace {
    pub fn enabled() -> bool {
        static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ENABLED.get_or_init(|| std::env::var_os("LOOF_TRACE_FRAMES").is_some())
    }

    /// A render of the `label` view, with the state of each of its reasons for asking for another
    /// frame.
    pub fn record(&mut self, label: &str, now: Instant, reasons: &[(&'static str, bool)]) {
        let since = *self.since.get_or_insert(now);
        self.renders += 1;
        for (name, active) in reasons {
            match self.reasons.iter_mut().find(|(known, _)| known == name) {
                Some((_, count)) => *count += u32::from(*active),
                None => self.reasons.push((name, u32::from(*active))),
            }
        }
        if now.duration_since(since) >= Duration::from_secs(1) {
            let detail: Vec<String> = self
                .reasons
                .iter()
                .map(|(name, count)| format!("{name} {count}"))
                .collect();
            eprintln!(
                "[loof-gpui-host] {label}: {} renders/s — {}",
                self.renders,
                detail.join(", ")
            );
            *self = Self {
                since: Some(now),
                ..Self::default()
            };
        }
    }
}

/// Counts per key over the current second, and start of that second.
type Tally<K> = std::cell::RefCell<(Option<Instant>, Vec<(K, u32)>)>;

thread_local! {
    /// Wake-ups of the UI thread by source, and start of the current second.
    static WAKES: Tally<&'static str> =
        const { std::cell::RefCell::new((None, Vec::new())) };
}

/// A wake-up of the UI thread due to `source`; every second, the count per source is logged
/// (`LOOF_TRACE_FRAMES=1`).
pub fn wake(source: &'static str) {
    if !FrameTrace::enabled() {
        return;
    }
    let now = Instant::now();
    WAKES.with_borrow_mut(|(since, counts)| {
        let start = *since.get_or_insert(now);
        match counts.iter_mut().find(|(known, _)| *known == source) {
            Some((_, count)) => *count += 1,
            None => counts.push((source, 1)),
        }
        if now.duration_since(start) >= Duration::from_secs(1) {
            counts.sort_by(|a, b| b.1.cmp(&a.1));
            let detail: Vec<String> = counts
                .iter()
                .map(|(name, count)| format!("{name} {count}"))
                .collect();
            eprintln!("[loof-gpui-host] wake-ups/s — {}", detail.join(", "));
            counts.clear();
            *since = Some(now);
        }
    });
}

thread_local! {
    /// Events received by the surfaces, by topic, and start of the current second.
    static TOPICS: Tally<String> = const { std::cell::RefCell::new((None, Vec::new())) };
}

/// An event of `topic` reached a surface; every second, the count per topic is logged
/// (`LOOF_TRACE_FRAMES=1`).
pub fn topic(topic: &str) {
    if !FrameTrace::enabled() {
        return;
    }
    let now = Instant::now();
    TOPICS.with_borrow_mut(|(since, counts)| {
        let start = *since.get_or_insert(now);
        match counts.iter_mut().find(|(known, _)| known == topic) {
            Some((_, count)) => *count += 1,
            None => counts.push((topic.to_owned(), 1)),
        }
        if now.duration_since(start) >= Duration::from_secs(1) {
            counts.sort_by(|a, b| b.1.cmp(&a.1));
            let detail: Vec<String> = counts
                .iter()
                .map(|(name, count)| format!("{name} {count}"))
                .collect();
            eprintln!("[loof-gpui-host] topics/s — {}", detail.join(", "));
            counts.clear();
            *since = Some(now);
        }
    });
}

thread_local! {
    /// Windows messages seen by the UI thread: (sent or posted, identifier) → count.
    static MESSAGES: Tally<(bool, u32)> =
        const { std::cell::RefCell::new((None, Vec::new())) };
}

/// Counts every second the Windows messages received by the UI thread, posted and sent, by
/// type (`LOOF_TRACE_FRAMES=1`): hooks limited to this thread, with no effect on the others.
pub fn install_message_census() {
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowsHookExW, WH_CALLWNDPROC, WH_GETMESSAGE,
    };
    if !FrameTrace::enabled() {
        return;
    }
    // SAFETY: hooks of this thread alone, static procedures that call the next one.
    unsafe {
        let thread = GetCurrentThreadId();
        let _ = SetWindowsHookExW(WH_GETMESSAGE, Some(posted), None, thread);
        let _ = SetWindowsHookExW(WH_CALLWNDPROC, Some(sent), None, thread);
    }
}

fn message_name(message: u32) -> String {
    match message {
        0x000F => "WM_PAINT".into(),
        0x0014 => "WM_ERASEBKGND".into(),
        0x0020 => "WM_SETCURSOR".into(),
        0x003D => "WM_GETOBJECT".into(),
        0x0046 => "WM_WINDOWPOSCHANGING".into(),
        0x0047 => "WM_WINDOWPOSCHANGED".into(),
        0x0084 => "WM_NCHITTEST".into(),
        0x0085 => "WM_NCPAINT".into(),
        0x0113 => "WM_TIMER".into(),
        0x0200 => "WM_MOUSEMOVE".into(),
        0x02A3 => "WM_MOUSELEAVE".into(),
        0x031E => "WM_DWMCOMPOSITIONCHANGED".into(),
        0x0400..=0x7FFF => format!("WM_USER+{:#x}", message - 0x0400),
        0x8000..=0xBFFF => format!("WM_APP+{:#x}", message - 0x8000),
        0xC000..=0xFFFF => format!("registered {message:#x}"),
        _ => format!("{message:#06x}"),
    }
}

fn census(sent: bool, message: u32) {
    let now = Instant::now();
    MESSAGES.with_borrow_mut(|(since, counts)| {
        let start = *since.get_or_insert(now);
        match counts.iter_mut().find(|(key, _)| *key == (sent, message)) {
            Some((_, count)) => *count += 1,
            None => counts.push(((sent, message), 1)),
        }
        if now.duration_since(start) >= Duration::from_secs(1) {
            counts.sort_by(|a, b| b.1.cmp(&a.1));
            let detail: Vec<String> = counts
                .iter()
                .take(10)
                .map(|((sent, message), count)| {
                    let kind = if *sent { "sent" } else { "posted" };
                    format!("{} ({kind}) {count}", message_name(*message))
                })
                .collect();
            let total: u32 = counts.iter().map(|(_, count)| count).sum();
            eprintln!(
                "[loof-gpui-host] messages/s {total} — {}",
                detail.join(", ")
            );
            counts.clear();
            *since = Some(now);
        }
    });
}

unsafe extern "system" fn posted(
    code: i32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::{CallNextHookEx, MSG};
    // Only the messages removed from the queue count (PM_REMOVE), not mere peeks.
    if code >= 0 && wparam.0 == 1 {
        // SAFETY: the system passes a valid MSG for WH_GETMESSAGE.
        let message = unsafe { &*(lparam.0 as *const MSG) };
        census(false, message.message);
        if message.message == DISPATCHER_WAKE {
            census_class(message.hwnd);
        }
    }
    // SAFETY: standard relay to the next hook.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn sent(
    code: i32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::{CWPSTRUCT, CallNextHookEx};
    if code >= 0 {
        // SAFETY: the system passes a valid CWPSTRUCT for WH_CALLWNDPROC.
        let message = unsafe { &*(lparam.0 as *const CWPSTRUCT) };
        census(true, message.message);
    }
    // SAFETY: standard relay to the next hook.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

thread_local! {
    static CLASSES: Tally<String> =
        const { std::cell::RefCell::new((None, Vec::new())) };
    /// The dispatcher-queue windows of this thread already measured by [`dispatcher_wake_proc`].
    static MEASURED_WAKES: std::cell::RefCell<Vec<isize>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// The private message the thread's dispatcher queue (CoreMessaging) posts to its
/// `SystemUserAdapterWindowClass` window to wake the thread. Its dispatch runs the queue's
/// work, here the implicit commits of the Windows Composition compositors of the glass: a drawing
/// surface drawn on a capture thread is committed by the compositor's own thread, the UI thread.
const DISPATCHER_WAKE: u32 = 0x0060;
const DISPATCHER_WINDOW_CLASS: &str = "SystemUserAdapterWindowClass";
const DISPATCHER_WAKE_SUBCLASS_ID: usize = 0x0719;

/// Class of the windows that receive message 0x0060, every second. The first time a dispatcher
/// queue window shows up, its dispatch is measured as the span `dispatcher queue (0x0060)`: that
/// time no longer counts as `untracked`.
fn census_class(hwnd: windows::Win32::Foundation::HWND) {
    use windows::Win32::UI::WindowsAndMessaging::GetClassNameW;
    let mut buffer = [0u16; 128];
    // SAFETY: reading the class name into a local buffer.
    let length = unsafe { GetClassNameW(hwnd, &mut buffer) }.max(0) as usize;
    let class = String::from_utf16_lossy(&buffer[..length]);
    if class == DISPATCHER_WINDOW_CLASS {
        measure_dispatcher_wakes(hwnd);
    }
    let now = Instant::now();
    CLASSES.with_borrow_mut(|(since, counts)| {
        let start = *since.get_or_insert(now);
        match counts.iter_mut().find(|(known, _)| *known == class) {
            Some((_, count)) => *count += 1,
            None => counts.push((class, 1)),
        }
        if now.duration_since(start) >= Duration::from_secs(1) {
            let detail: Vec<String> = counts
                .iter()
                .map(|(name, count)| format!("{name} {count}"))
                .collect();
            eprintln!("[loof-gpui-host] 0x0060 by class — {}", detail.join(", "));
            counts.clear();
            *since = Some(now);
        }
    });
}

/// Measures the dispatch of [`DISPATCHER_WAKE`] by `hwnd`, once per window. The message reached
/// this thread's queue, so the window belongs to this thread and can be subclassed from here.
fn measure_dispatcher_wakes(hwnd: windows::Win32::Foundation::HWND) {
    use windows::Win32::UI::Shell::SetWindowSubclass;
    let key = hwnd.0 as isize;
    let known = MEASURED_WAKES.with_borrow(|windows| windows.contains(&key));
    if known {
        return;
    }
    // SAFETY: a window of this thread; the procedure relays every message to the next one. It
    // stays for the window's life, which ends with the thread's dispatcher queue.
    let installed = unsafe {
        SetWindowSubclass(
            hwnd,
            Some(dispatcher_wake_proc),
            DISPATCHER_WAKE_SUBCLASS_ID,
            0,
        )
    }
    .as_bool();
    // Refused or not, the window is only tried once.
    MEASURED_WAKES.with_borrow_mut(|windows| windows.push(key));
    if !installed {
        eprintln!("[loof-gpui-host] dispatcher queue window not measured ({hwnd:?})");
    }
}

unsafe extern "system" fn dispatcher_wake_proc(
    hwnd: windows::Win32::Foundation::HWND,
    message: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
    _id: usize,
    _data: usize,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::UI::Shell::DefSubclassProc;
    let _span = (message == DISPATCHER_WAKE).then(|| span("dispatcher queue (0x0060)"));
    // SAFETY: standard relay to the window's own procedure.
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

/// Title of a window, to name a surface in the log.
pub fn window_title(hwnd: windows::Win32::Foundation::HWND) -> String {
    use windows::Win32::UI::WindowsAndMessaging::{GetParent, GetWindowTextW};
    let mut buffer = [0u16; 128];
    // SAFETY: reading the title into a local buffer; falls back on the owner.
    unsafe {
        let mut length = GetWindowTextW(hwnd, &mut buffer);
        if length == 0
            && let Ok(parent) = GetParent(hwnd)
        {
            length = GetWindowTextW(parent, &mut buffer);
        }
        String::from_utf16_lossy(&buffer[..length.max(0) as usize])
    }
}

// ---------------------------------------------------------------------------------------------
// Time of the UI thread
// ---------------------------------------------------------------------------------------------

thread_local! {
    /// CPU cycles spent in each span of the UI thread over the current second, and how many times.
    static BUSY: std::cell::RefCell<Vec<(&'static str, u64, u32)>> =
        const { std::cell::RefCell::new(Vec::new()) };
    /// Cycles of the UI thread per millisecond, measured once.
    static PER_MS: std::cell::OnceCell<f64> = const { std::cell::OnceCell::new() };
}

/// A measured stretch of the UI thread's work, counted when it ends (`LOOF_TRACE_FRAMES=1`). A label
/// that starts with `· ` runs inside another span: it is shown, not added to the total.
pub struct Span {
    label: &'static str,
    /// CPU cycles of the thread at the start: the time the thread was not running is not counted.
    start: u64,
}

/// Starts measuring `label` until the returned guard drops; nothing when the tracer is off.
pub fn span(label: &'static str) -> Option<Span> {
    FrameTrace::enabled().then(|| Span {
        label,
        start: thread_cycles(),
    })
}

impl Drop for Span {
    fn drop(&mut self) {
        let spent = thread_cycles().saturating_sub(self.start);
        BUSY.with_borrow_mut(|busy| {
            match busy.iter_mut().find(|(label, ..)| *label == self.label) {
                Some((_, total, count)) => {
                    *total += spent;
                    *count += 1;
                }
                None => busy.push((self.label, spent, 1)),
            }
        });
    }
}

/// Runs `work` as a span named `label`.
pub fn measured<T>(label: &'static str, work: impl FnOnce() -> T) -> T {
    let _span = span(label);
    work()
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

/// Every second, the CPU time of the UI thread and its share by span; every fifth second, the size of
/// what the host keeps (`census`). Called on the UI thread; does nothing when the tracer is off.
pub fn report_ui_thread(
    cx: &mut gpui::App,
    census: impl Fn(&gpui::App) -> Vec<(&'static str, usize)> + 'static,
) {
    if !FrameTrace::enabled() {
        return;
    }
    cx.spawn(async move |cx| {
        let per_ms = PER_MS.with(|cell| *cell.get_or_init(cycles_per_ms));
        let mut last_cycles = thread_cycles();
        let mut last = Instant::now();
        let mut tick = 0u32;
        loop {
            gpui::Timer::after(Duration::from_secs(1)).await;
            let (cycles, now) = (thread_cycles(), Instant::now());
            let seconds = now.duration_since(last).as_secs_f64().max(0.001);
            let cpu_ms = cycles.saturating_sub(last_cycles) as f64 / per_ms / seconds;
            (last_cycles, last) = (cycles, now);
            let mut spans = BUSY.with_borrow_mut(std::mem::take);
            spans.sort_by(|a, b| b.1.cmp(&a.1));
            let tracked: f64 = spans
                .iter()
                .filter(|(label, ..)| !label.starts_with("· "))
                .map(|(_, spent, _)| *spent as f64 / per_ms)
                .sum::<f64>()
                / seconds;
            let detail: Vec<String> = spans
                .iter()
                .map(|(label, spent, count)| {
                    format!(
                        "{label} {:.2} ms ({count})",
                        *spent as f64 / per_ms / seconds
                    )
                })
                .collect();
            eprintln!(
                "[loof-gpui-host] UI thread/s — cpu {cpu_ms:.2} ms, untracked {:.2} ms — {}",
                (cpu_ms - tracked).max(0.0),
                detail.join(", ")
            );
            tick += 1;
            if tick.is_multiple_of(5) {
                let Ok(counts) = cx.update(|cx| census(cx)) else {
                    return;
                };
                let detail: Vec<String> = counts
                    .iter()
                    .map(|(name, count)| format!("{name} {count}"))
                    .collect();
                eprintln!("[loof-gpui-host] census — {}", detail.join(", "));
            }
        }
    })
    .detach();
}
