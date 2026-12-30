//! The Win32 calls of the performance recipe: the pointer, the windows to find, the black
//! full-screen window, the Settings window's minimise and restore, and what the journal says about
//! the machine. Each call is thin; the decisions (which window, which process, whether the user
//! interfered) are taken in `probe` and `runner`, over values these functions return.

use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use loof_settings_model::perf_recipe::{DisplayInfo, MachineInfo};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    BLACK_BRUSH, EnumDisplayMonitors, GetMonitorInfoW, GetStockObject, HBRUSH, HDC, HMONITOR,
    MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetLastInputInfo, LASTINPUTINFO, SetFocus, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow,
    DispatchMessageW, EnumWindows, GetForegroundWindow, GetMessageW, GetWindowRect, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, MSG, PostMessageW, PostQuitMessage,
    RegisterClassW, SW_MINIMIZE, SW_RESTORE, SW_SHOWNORMAL, SetCursorPos, SetForegroundWindow,
    ShowWindow, TranslateMessage, WM_CLOSE, WM_DESTROY, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};
use windows::core::{BOOL, PCWSTR, w};

use super::probe::{Rect, WindowInfo};

fn rect_of(rect: RECT) -> Rect {
    Rect {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    }
}

// ---------------------------------------------------------------------------------------------
// Pointer and input
// ---------------------------------------------------------------------------------------------

/// The primary monitor's rectangle, in physical pixels.
pub fn primary_monitor_rect() -> Option<Rect> {
    // SAFETY: `MonitorFromPoint` takes a point by value; `GetMonitorInfoW` fills a local struct
    // whose `cbSize` is set.
    unsafe {
        let monitor = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        GetMonitorInfoW(monitor, &mut info)
            .as_bool()
            .then(|| rect_of(info.rcMonitor))
    }
}

/// Puts the pointer at `(x, y)`, physical pixels of the virtual desktop.
pub fn set_cursor(x: i32, y: i32) -> bool {
    // SAFETY: no pointer argument; the call only moves the cursor of the session.
    unsafe { SetCursorPos(x, y) }.is_ok()
}

/// The tick (`GetTickCount` scale) of the last user input of the session, `None` when the system
/// does not say.
pub fn last_input_tick() -> Option<u32> {
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: `info` is a local struct with `cbSize` set, which the call fills.
    unsafe { GetLastInputInfo(&mut info) }
        .as_bool()
        .then_some(info.dwTime)
}

/// Esc is down right now. The fallback of the cancel when the global hotkey could not be
/// registered: the recipe polls it once per slice.
pub fn escape_down() -> bool {
    // SAFETY: no pointer argument; the call only reads the key state.
    let state = unsafe { GetAsyncKeyState(i32::from(VK_ESCAPE.0)) };
    // The high bit: down now. (The low bit, pressed since the last call, is not ours to consume.)
    state < 0
}

// ---------------------------------------------------------------------------------------------
// Windows
// ---------------------------------------------------------------------------------------------

/// The top-level windows of the session, with their owner, title and visible frame.
pub fn list_windows() -> Vec<WindowInfo> {
    unsafe extern "system" fn collect(window: HWND, data: LPARAM) -> BOOL {
        // SAFETY: `data` is the `&mut Vec` that `list_windows` passes and keeps alive for the
        // whole enumeration.
        let windows = unsafe { &mut *(data.0 as *mut Vec<WindowInfo>) };
        let mut pid = 0_u32;
        let mut title = [0_u16; 256];
        let mut frame = RECT::default();
        // SAFETY: Win32 reads on a window handle just handed out by the enumeration, into local
        // buffers; a window that goes away meanwhile makes the calls fail, which is handled.
        let (visible, length, framed) = unsafe {
            GetWindowThreadProcessId(window, Some(&mut pid));
            (
                IsWindowVisible(window).as_bool(),
                GetWindowTextW(window, &mut title),
                // The frame the user sees (without the invisible resize border), else the plain one.
                DwmGetWindowAttribute(
                    window,
                    DWMWA_EXTENDED_FRAME_BOUNDS,
                    (&raw mut frame).cast(),
                    std::mem::size_of::<RECT>() as u32,
                )
                .is_ok()
                    || GetWindowRect(window, &mut frame).is_ok(),
            )
        };
        if framed {
            windows.push(WindowInfo {
                pid,
                title: String::from_utf16_lossy(&title[..length.max(0) as usize]),
                rect: rect_of(frame),
                visible,
            });
        }
        BOOL(1)
    }

    let mut windows: Vec<WindowInfo> = Vec::new();
    // SAFETY: `collect` only dereferences `data` as this `Vec`, alive during the call.
    let _ = unsafe { EnumWindows(Some(collect), LPARAM((&raw mut windows) as isize)) };
    windows
}

/// Brings `window` to the foreground even though this process is not the foreground one: the
/// thread's input is attached to the foreground thread's for the call, the documented way around
/// the foreground lock. `true` when the window is the foreground one afterwards.
///
/// To verify on a real run: that the system grants it to the Settings process while it is
/// minimised; otherwise the black window stays below the foreground one and the host will not see
/// a full screen (the recipe then marks the phase perturbed).
fn bring_to_foreground(window: HWND) -> bool {
    // SAFETY: Win32 calls on the window handle of this process and on the foreground window's
    // thread id; the input attachment is undone before the function returns.
    unsafe {
        if SetForegroundWindow(window).as_bool() && GetForegroundWindow() == window {
            let _ = SetFocus(Some(window));
            return true;
        }
        let current = GetCurrentThreadId();
        let foreground = GetWindowThreadProcessId(GetForegroundWindow(), None);
        let attached = foreground != 0
            && foreground != current
            && AttachThreadInput(current, foreground, true).as_bool();
        let _ = BringWindowToTop(window);
        let _ = SetForegroundWindow(window);
        let _ = SetFocus(Some(window));
        if attached {
            let _ = AttachThreadInput(current, foreground, false);
        }
        GetForegroundWindow() == window
    }
}

/// Minimises the Settings window (`hwnd`, from the GPUI window).
pub fn minimize(hwnd: isize) {
    // SAFETY: the handle is the Settings window of this process; the call posts a state change.
    let _ = unsafe { ShowWindow(HWND(hwnd as *mut _), SW_MINIMIZE) };
}

/// Restores the Settings window and brings it back to the foreground. Called from the thread
/// that owns the window.
pub fn restore(hwnd: isize) {
    let window = HWND(hwnd as *mut _);
    // SAFETY: the handle is the Settings window of this process; the calls change its state.
    unsafe {
        if IsIconic(window).as_bool() {
            let _ = ShowWindow(window, SW_RESTORE);
        }
    }
    bring_to_foreground(window);
}

/// Hides or shows a window without activating it (the progress chip).
pub fn set_visible(hwnd: isize, visible: bool) {
    use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNOACTIVATE};
    // SAFETY: the handle is a window of this process; the call changes its visibility.
    let _ = unsafe {
        ShowWindow(
            HWND(hwnd as *mut _),
            if visible { SW_SHOWNOACTIVATE } else { SW_HIDE },
        )
    };
}

// ---------------------------------------------------------------------------------------------
// The black full-screen window
// ---------------------------------------------------------------------------------------------

/// A black, borderless, topmost window the size of a monitor, on a thread of its own: what a game
/// in borderless windowed mode looks like to the host (`fullscreen::examine`: no caption, no
/// frame, exactly the monitor).
pub struct BlackWindow {
    hwnd: isize,
    thread: Option<JoinHandle<()>>,
    foreground: bool,
}

impl BlackWindow {
    /// Opens the window over `monitor` and brings it to the foreground.
    pub fn open(monitor: Rect) -> Result<Self, String> {
        let (ready, created) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("perf-recipe-black".to_owned())
            .spawn(move || window_thread(monitor, &ready))
            .map_err(|error| format!("cannot start the full-screen window thread: {error}"))?;
        match created.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok((hwnd, foreground))) => Ok(Self {
                hwnd,
                thread: Some(thread),
                foreground,
            }),
            Ok(Err(error)) => {
                let _ = thread.join();
                Err(error)
            }
            Err(_) => Err("the full-screen window did not open in time".to_owned()),
        }
    }

    /// The window was the foreground one when it opened.
    pub fn was_foreground(&self) -> bool {
        self.foreground
    }

    /// Closes the window and waits for its thread.
    pub fn close(&mut self) {
        if let Some(thread) = self.thread.take() {
            // SAFETY: the handle is the window of the thread being joined; `WM_CLOSE` is posted to
            // its queue, and a window already gone makes the call fail harmlessly.
            let _ = unsafe {
                PostMessageW(
                    Some(HWND(self.hwnd as *mut _)),
                    WM_CLOSE,
                    WPARAM(0),
                    LPARAM(0),
                )
            };
            let _ = thread.join();
        }
    }
}

impl Drop for BlackWindow {
    fn drop(&mut self) {
        self.close();
    }
}

extern "system" fn black_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_CLOSE => {
            // SAFETY: the window being closed is `hwnd`, destroyed on its own thread.
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: ends the message loop of this thread.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        // SAFETY: the default processing of the message, with the arguments received. The class
        // brush paints the background black.
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

/// Creates the window and runs its message loop until it is destroyed. `ready` receives the
/// handle (and whether the window is the foreground one), or the reason it could not exist.
fn window_thread(monitor: Rect, ready: &mpsc::Sender<Result<(isize, bool), String>>) {
    // SAFETY: standard window creation on this thread, which then owns the window and pumps its
    // messages; every argument is a local value or a static string.
    unsafe {
        let Ok(instance) = GetModuleHandleW(None) else {
            let _ = ready.send(Err("no module handle for the full-screen window".to_owned()));
            return;
        };
        let class = w!("gloof.perf-recipe.black");
        // A second run registers the class again: it fails harmlessly while the first stands.
        let _ = RegisterClassW(&WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(black_proc),
            hInstance: instance.into(),
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            lpszClassName: class,
            ..Default::default()
        });
        let window = match CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class,
            w!("gloof performance recipe"),
            WS_POPUP,
            monitor.left,
            monitor.top,
            monitor.width(),
            monitor.height(),
            None,
            None,
            Some(instance.into()),
            None,
        ) {
            Ok(window) => window,
            Err(error) => {
                let _ = ready.send(Err(format!(
                    "cannot create the full-screen window: {error}"
                )));
                return;
            }
        };
        let _ = ShowWindow(window, SW_SHOWNORMAL);
        let foreground = bring_to_foreground(window);
        let _ = ready.send(Ok((window.0 as isize, foreground)));
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The machine
// ---------------------------------------------------------------------------------------------

const CURRENT_VERSION_KEY: PCWSTR = w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
const PROCESSOR_KEY: PCWSTR = w!(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0");

/// A string value of `HKLM\<key>`.
fn registry_string(key: PCWSTR, value: PCWSTR) -> Option<String> {
    let mut buffer = [0_u16; 256];
    let mut size = std::mem::size_of_val(&buffer) as u32;
    // SAFETY: `buffer` is writable for `size` bytes, which the call updates to what it wrote
    // (terminator included).
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key,
            value,
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if status.is_err() {
        return None;
    }
    let units = (size as usize / 2).min(buffer.len());
    let text = String::from_utf16_lossy(&buffer[..units]);
    let text = text.trim_end_matches('\0').trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// A DWORD value of `HKLM\<key>`.
fn registry_dword(key: PCWSTR, value: PCWSTR) -> Option<u32> {
    let mut data = 0_u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: `data` is a writable DWORD, `size` its size in bytes.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key,
            value,
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut data).cast()),
            Some(&mut size),
        )
    };
    status.is_ok().then_some(data)
}

/// `26100.4652`: the build number and the update revision (UBR) of Windows.
fn windows_build() -> String {
    let build = registry_string(CURRENT_VERSION_KEY, w!("CurrentBuildNumber"))
        .unwrap_or_else(|| "unknown".to_owned());
    match registry_dword(CURRENT_VERSION_KEY, w!("UBR")) {
        Some(revision) => format!("{build}.{revision}"),
        None => build,
    }
}

/// `"ac"`, `"battery"` or `"unknown"`.
fn power_source() -> &'static str {
    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: `status` is a local struct the call fills.
    if unsafe { GetSystemPowerStatus(&mut status) }.is_err() {
        return "unknown";
    }
    match status.ACLineStatus {
        0 => "battery",
        1 => "ac",
        _ => "unknown",
    }
}

/// The displays: size in physical pixels, scale in percent, which one is the primary.
fn displays() -> Vec<DisplayInfo> {
    unsafe extern "system" fn collect(
        monitor: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        // SAFETY: `data` is the `&mut Vec` that `displays` passes and keeps alive for the whole
        // enumeration.
        let displays = unsafe { &mut *(data.0 as *mut Vec<DisplayInfo>) };
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: `monitor` comes from the enumeration, `info` is a local struct with `cbSize`
        // set.
        if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
            return BOOL(1);
        }
        let (mut dpi, mut unused) = (96_u32, 96_u32);
        // SAFETY: two local out-parameters.
        let _ = unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut unused) };
        displays.push(DisplayInfo {
            width: (info.rcMonitor.right - info.rcMonitor.left).max(0) as u32,
            height: (info.rcMonitor.bottom - info.rcMonitor.top).max(0) as u32,
            scale_percent: (dpi.max(1) * 100 + 48) / 96,
            primary: info.dwFlags & 1 != 0,
        });
        BOOL(1)
    }

    let mut displays: Vec<DisplayInfo> = Vec::new();
    // SAFETY: `collect` only dereferences `data` as this `Vec`, alive during the call.
    let _ = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(collect),
            LPARAM((&raw mut displays) as isize),
        )
    };
    // The primary first, the others in the order the system gives them.
    displays.sort_by_key(|display| !display.primary);
    displays
}

/// The physical memory of the machine and what is available now, in MB.
fn physical_memory() -> Option<(u64, u64)> {
    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `status` is a local struct with `dwLength` set, which the call fills.
    unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
    Some((status.ullTotalPhys >> 20, status.ullAvailPhys >> 20))
}

/// What the journal says about the machine.
pub fn machine_info() -> MachineInfo {
    let memory = physical_memory();
    MachineInfo {
        windows_build: windows_build(),
        cpu: registry_string(PROCESSOR_KEY, w!("ProcessorNameString"))
            .unwrap_or_else(|| "unknown".to_owned()),
        logical_cpus: std::thread::available_parallelism().map_or(0, |count| count.get() as u32),
        power: power_source().to_owned(),
        ram_total_mb: memory.map(|(total, _)| total),
        ram_available_mb: memory.map(|(_, available)| available),
        displays: displays(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_machine_describes_itself() {
        let machine = machine_info();
        assert!(
            machine
                .windows_build
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit()),
            "{}",
            machine.windows_build
        );
        assert!(machine.logical_cpus >= 1);
        let (total, available) = (
            machine.ram_total_mb.unwrap(),
            machine.ram_available_mb.unwrap(),
        );
        assert!(total > 0 && available <= total, "{available} of {total} MB");
        assert!(["ac", "battery", "unknown"].contains(&machine.power.as_str()));
        assert!(!machine.cpu.is_empty());
        // A build machine can be headless: when there are displays, one of them is the primary.
        if !machine.displays.is_empty() {
            assert!(machine.displays[0].primary);
            assert!(
                machine
                    .displays
                    .iter()
                    .all(|d| d.scale_percent >= 100 && d.width > 0)
            );
        }
    }

    #[test]
    fn the_window_list_and_the_input_tick_can_be_read_without_touching_anything() {
        // Reads only: nothing is moved, shown or focused.
        let windows = list_windows();
        assert!(windows.iter().all(|window| window.rect.width() >= 0));
        let first = last_input_tick();
        let second = last_input_tick();
        assert_eq!(first.is_some(), second.is_some());
    }
}
