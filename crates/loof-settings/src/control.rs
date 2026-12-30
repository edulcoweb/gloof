//! The control window of the one Settings window: what reaches it while it is not in the
//! foreground ([`crate::frame`]).
//!
//! A message-only window of the UI thread (GPUI's loop dispatches every message of the thread)
//! carries two things:
//!
//! - **the `Esc` hotkey** (`RegisterHotKey(VK_ESCAPE)`). An inactive window receives no key, yet
//!   Carve is shown without the focus and `Esc` must leave it. The hotkey is registered **only
//!   while Carve is shown and not in the foreground**, and released otherwise: while registered
//!   it takes `Esc` from every other application (a game included). `RegisterHotKey` fails when
//!   another application already owns `Esc`; the editor then needs a click, and nothing else
//!   changes (the failure is logged);
//! - **the requests of a second instance**: launching Settings (or Carve) while it runs does not
//!   bring a window forward from another process any more; it sends what it was asked, the mode
//!   and the page, the place and the object to keep clear, in a `WM_COPYDATA`, and the running
//!   instance does it itself ([`ask_running`], `launch`). The request carries the build of the
//!   second instance (`--build=`) and its process id (`wParam`); the answer says what the running
//!   instance made of it ([`Verdict`], `instance`).
//!
//! The window is found by its class and its title, specific to the profile (the title of the
//! Settings window plus " control"), so two profiles never answer each other.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::time::Duration;

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, CreateWindowExW, DefWindowProcW, DestroyWindow, FindWindowExW,
    GetWindowThreadProcessId, HWND_MESSAGE, RegisterClassW, SMTO_ABORTIFHUNG, SendMessageTimeoutW,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_COPYDATA, WM_HOTKEY, WNDCLASSW,
};
use windows::core::{HSTRING, PWSTR, w};

use crate::frame::Mode;
use crate::instance::{OtherBuild, Verdict};
use crate::launch::Request;

const HOTKEY_ID: i32 = 0x4C45;
/// Tags the `WM_COPYDATA` of a bare mode request ("LCRV"): the text `carve` or `settings`. Still
/// accepted (an older instance sends it), no longer sent.
const REQUEST_TAG: usize = 0x4C43_5256;
/// Tags the `WM_COPYDATA` of a full request ("LCOP"): the command-line arguments of the second
/// instance, one per line ([`Request::to_wire`]).
const OPEN_TAG: usize = 0x4C43_4F50;
/// The longest full request accepted, in bytes: a route is at most 160, plus the rest.
const OPEN_MAX: u32 = 512;
/// How long a second instance waits for the running one to answer.
const REQUEST_TIMEOUT_MS: u32 = 3_000;
/// The line of a full request that names the build of the second instance. An older running
/// instance skips it, like any argument it does not know.
const BUILD_PREFIX: &str = "--build=";

/// What the control window tells the shell.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Event {
    /// `Esc` pressed while Carve was shown and not in the foreground.
    Escape,
    /// Another instance of Settings was asked for this: Carve or Settings, a page, a place.
    Open(Request),
    /// An instance of another build asked while nothing was unsaved: this one closes and the other
    /// opens in its place (`instance`).
    Yield(OtherBuild),
    /// An instance of another build asked while changes are unsaved: the banner that offers
    /// `Restart Settings` (the request itself comes as [`Event::Open`]).
    OtherBuild(OtherBuild),
}

thread_local! {
    static SINK: RefCell<Option<UnboundedSender<Event>>> = const { RefCell::new(None) };
    /// Whether the shell holds unsaved changes, as of its last frame ([`set_unsaved`]).
    static UNSAVED: Cell<bool> = const { Cell::new(false) };
}

/// Tells the control window whether the shell holds unsaved changes: the answer to an instance of
/// another build depends on it, and is given at once, from the window procedure.
pub fn set_unsaved(unsaved: bool) {
    UNSAVED.with(|cell| cell.set(unsaved));
}

impl Verdict {
    /// The answer of the window procedure. `1` is what an instance from before the build check
    /// answers to any request it took.
    fn code(self) -> usize {
        match self {
            Verdict::Unknown => 1,
            Verdict::Same => 2,
            Verdict::Yield => 3,
            Verdict::Keep => 4,
        }
    }

    /// The verdict of an answer that says the request was taken (any other answer is "nobody").
    fn of_code(code: usize) -> Option<Self> {
        match code {
            1 => Some(Verdict::Unknown),
            2 => Some(Verdict::Same),
            3 => Some(Verdict::Yield),
            4 => Some(Verdict::Keep),
            _ => None,
        }
    }
}

/// The title of the control window of the Settings window titled `window_title`.
fn title_of(window_title: &str) -> String {
    format!("{window_title} control")
}

/// The control window of this process, and the owner of the `Esc` hotkey.
pub struct Control {
    hwnd: HWND,
    registered: bool,
}

impl Control {
    /// Creates the window on the calling thread (the UI thread). The events come out of the
    /// receiver.
    pub fn create(window_title: &str) -> Option<(Self, UnboundedReceiver<Event>)> {
        let title = HSTRING::from(title_of(window_title));
        // SAFETY: registers a window class and creates a message-only window on this thread.
        let hwnd = unsafe {
            let instance = GetModuleHandleW(None).ok()?;
            let class = WNDCLASSW {
                lpfnWndProc: Some(control_proc),
                hInstance: instance.into(),
                lpszClassName: w!("LoofSettingsControl"),
                ..Default::default()
            };
            RegisterClassW(&class);
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("LoofSettingsControl"),
                &title,
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(instance.into()),
                None,
            )
            .ok()?
        };
        let (sender, receiver) = unbounded();
        SINK.with(|sink| *sink.borrow_mut() = Some(sender));
        Some((
            Self {
                hwnd,
                registered: false,
            },
            receiver,
        ))
    }

    /// Registers or releases the `Esc` hotkey. A failure to register degrades silently: logged,
    /// and the editor needs a click to take `Esc`.
    pub fn set_hotkey(&mut self, on: bool) {
        if on == self.registered {
            return;
        }
        // SAFETY: hotkey of this thread's own message window.
        unsafe {
            if on {
                match RegisterHotKey(Some(self.hwnd), HOTKEY_ID, MOD_NOREPEAT, VK_ESCAPE.0 as u32) {
                    Ok(()) => self.registered = true,
                    Err(error) => {
                        log::info!("the Esc hotkey is not available, Carve needs a click: {error}")
                    }
                }
            } else {
                let _ = UnregisterHotKey(Some(self.hwnd), HOTKEY_ID);
                self.registered = false;
            }
        }
    }

    pub fn hotkey_registered(&self) -> bool {
        self.registered
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        self.set_hotkey(false);
        SINK.with(|sink| *sink.borrow_mut() = None);
        // SAFETY: destroys the window this value created, on its thread.
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}

unsafe extern "system" fn control_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_HOTKEY if wparam.0 as i32 == HOTKEY_ID => {
            send(Event::Escape);
            return LRESULT(0);
        }
        WM_COPYDATA => {
            // SAFETY: for `WM_COPYDATA`, `lparam` points to the sender's `COPYDATASTRUCT`, valid
            // during this call.
            let data = unsafe { (lparam.0 as *const COPYDATASTRUCT).as_ref() };
            if let Some((request, sender)) = data.and_then(read_request) {
                let unsaved = UNSAVED.with(Cell::get);
                let verdict = crate::instance::verdict(
                    crate::instance::build_id(),
                    sender.as_deref(),
                    unsaved,
                );
                // The sender waits in `SendMessageTimeoutW`: its executable can be read now.
                let other = || OtherBuild {
                    exe: process_exe(wparam.0 as u32),
                    request: request.clone(),
                };
                match verdict {
                    Verdict::Yield => send(Event::Yield(other())),
                    Verdict::Keep => {
                        let other = other();
                        send(Event::Open(request));
                        send(Event::OtherBuild(other));
                    }
                    Verdict::Unknown | Verdict::Same => send(Event::Open(request)),
                }
                return LRESULT(verdict.code() as isize);
            }
            return LRESULT(0);
        }
        _ => {}
    }
    // SAFETY: default handling of the message-only window.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

fn send(event: Event) {
    SINK.with(|sink| {
        if let Some(sender) = sink.borrow().as_ref() {
            let _ = sender.unbounded_send(event);
        }
    });
}

/// The full path of the executable of process `pid`, if it can be read and is a Settings
/// executable.
fn process_exe(pid: u32) -> Option<PathBuf> {
    image_of(pid).filter(|path| {
        path.file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.eq_ignore_ascii_case(loof_profile::install::SETTINGS_EXE))
    })
}

/// The full path of the executable of process `pid`, if it can be read.
fn image_of(pid: u32) -> Option<PathBuf> {
    if pid == 0 {
        return None;
    }
    // SAFETY: a query handle on a process of this user, closed below; `buffer` holds `length`
    // writable units and the call writes at most that many, setting `length` to what it wrote.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = vec![0u16; 1024];
        let mut length = buffer.len() as u32;
        let read = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        );
        let _ = CloseHandle(process);
        read.ok()?;
        buffer.truncate(length as usize);
        Some(PathBuf::from(String::from_utf16_lossy(&buffer)))
    }
}

/// What a `WM_COPYDATA` asks for, if it is a request, and the build of its sender, if it says it.
fn read_request(data: &COPYDATASTRUCT) -> Option<(Request, Option<String>)> {
    if data.lpData.is_null() || !matches!(data.dwData, REQUEST_TAG | OPEN_TAG) {
        return None;
    }
    let limit = if data.dwData == OPEN_TAG {
        OPEN_MAX
    } else {
        16
    };
    if data.cbData > limit {
        return None;
    }
    // SAFETY: the sender's buffer holds `cbData` bytes for the duration of the message.
    let bytes =
        unsafe { std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize) };
    let request = parse_request(data.dwData, bytes)?;
    let build = (data.dwData == OPEN_TAG).then(|| build_of(bytes)).flatten();
    Some((request, build))
}

/// The build a full request names (`--build=`), when it is well formed.
fn build_of(bytes: &[u8]) -> Option<String> {
    std::str::from_utf8(bytes)
        .ok()?
        .split('\n')
        .find_map(|line| line.strip_prefix(BUILD_PREFIX))
        .filter(|build| crate::instance::is_build_id(build))
        .map(str::to_owned)
}

/// A full request on the wire: the request, then the build of the sender.
fn wire_of(request: &Request, build: &str) -> String {
    let wire = request.to_wire();
    if wire.is_empty() {
        format!("{BUILD_PREFIX}{build}")
    } else {
        format!("{wire}\n{BUILD_PREFIX}{build}")
    }
}

/// The bytes of a mode request, as an older instance sends them.
fn mode_bytes(mode: Mode) -> &'static [u8] {
    match mode {
        Mode::Compact => b"carve",
        Mode::Full => b"settings",
    }
}

fn parse_request(tag: usize, bytes: &[u8]) -> Option<Request> {
    match tag {
        REQUEST_TAG => [Mode::Compact, Mode::Full]
            .into_iter()
            .find(|mode| mode_bytes(*mode) == bytes)
            .map(Request::for_mode),
        OPEN_TAG => std::str::from_utf8(bytes).ok().map(Request::from_wire),
        _ => None,
    }
}

/// [`ask`] with the build of this process: `false` when nobody answered.
pub fn ask_running(window_title: &str, request: &Request, wait: Duration) -> bool {
    ask(window_title, request, crate::instance::build_id(), wait).is_some()
}

/// Asks the running instance of the Settings window titled `window_title` to do `request`, saying
/// that it comes from build `build`. Retries for `wait`, since the running instance may not have
/// created its control window yet. Also lets the running instance take the foreground (this
/// process was launched by a user gesture), which is what bringing Settings forward now means.
/// `None`: nobody answered; otherwise what the running instance made of it.
pub fn ask(window_title: &str, request: &Request, build: &str, wait: Duration) -> Option<Verdict> {
    let title = HSTRING::from(title_of(window_title));
    let deadline = std::time::Instant::now() + wait;
    loop {
        // SAFETY: looks a message-only window of this session up by class and title.
        let found =
            unsafe { FindWindowExW(Some(HWND_MESSAGE), None, w!("LoofSettingsControl"), &title) };
        if let Ok(hwnd) = found {
            let wire = wire_of(request, build);
            let bytes = wire.as_bytes();
            let data = COPYDATASTRUCT {
                dwData: OPEN_TAG,
                cbData: bytes.len() as u32,
                lpData: bytes.as_ptr() as *mut _,
            };
            let mut process = 0u32;
            let mut answer = 0usize;
            // SAFETY: the window belongs to another process of this user; `data` outlives the
            // synchronous call, which times out rather than hang on a stuck instance.
            let delivered = unsafe {
                GetWindowThreadProcessId(hwnd, Some(&mut process));
                let _ = AllowSetForegroundWindow(process);
                SendMessageTimeoutW(
                    hwnd,
                    WM_COPYDATA,
                    // The process id of this instance: the running one reads its executable from it
                    // (`Restart Settings`).
                    WPARAM(std::process::id() as usize),
                    LPARAM(&data as *const _ as isize),
                    SMTO_ABORTIFHUNG,
                    REQUEST_TIMEOUT_MS,
                    Some(&mut answer),
                )
            };
            if delivered.0 != 0
                && let Some(verdict) = Verdict::of_code(answer)
            {
                return Some(verdict);
            }
        }
        if std::time::Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bare_mode_request_is_still_understood_and_nothing_else_is_one() {
        for mode in [Mode::Compact, Mode::Full] {
            assert_eq!(
                parse_request(REQUEST_TAG, mode_bytes(mode)),
                Some(Request::for_mode(mode))
            );
        }
        assert_eq!(parse_request(REQUEST_TAG, b"Carve"), None);
        assert_eq!(parse_request(REQUEST_TAG, b""), None);
        assert_eq!(parse_request(REQUEST_TAG, b"settings\0"), None);
        assert_eq!(parse_request(0x1234, b"carve"), None);
    }

    #[test]
    fn a_full_request_carries_the_page_the_place_and_the_object_to_keep_clear() {
        let request = Request::from_wire(
            "--carve\n--route=objects/docks/main-dock/appearance\n--anchor=960,1010\n--avoid=560,960,1360,1040",
        );
        assert!(request.anchor.is_some() && request.avoid.is_some() && request.route.is_some());
        assert_eq!(
            parse_request(OPEN_TAG, request.to_wire().as_bytes()),
            Some(request)
        );
        // Text that is not UTF-8 is not a request; one that holds nothing valid is "Settings".
        assert_eq!(parse_request(OPEN_TAG, &[0xFF, 0xFE]), None);
        assert_eq!(
            parse_request(OPEN_TAG, b"--route=../x"),
            Some(Request::default())
        );
    }

    #[test]
    fn the_build_rides_with_the_request_and_an_older_reader_skips_it() {
        let request = Request::from_wire("--route=advanced");
        let build = "0.1.0+0123456789abcdef";
        let wire = wire_of(&request, build);
        // The route reads back under its current name (`advanced` is now `system`).
        assert_eq!(wire, "--route=system\n--build=0.1.0+0123456789abcdef");
        // The request reads the same with the build line, as an older instance reads it.
        assert_eq!(parse_request(OPEN_TAG, wire.as_bytes()), Some(request));
        assert_eq!(build_of(wire.as_bytes()).as_deref(), Some(build));
        // A bare request still names its build; a malformed build is no build.
        let bare = wire_of(&Request::default(), build);
        assert_eq!(
            parse_request(OPEN_TAG, bare.as_bytes()),
            Some(Request::default())
        );
        assert_eq!(build_of(bare.as_bytes()).as_deref(), Some(build));
        assert_eq!(build_of(b"--route=advanced\n--build=a b"), None);
        assert_eq!(build_of(b"--route=advanced"), None);
        // Well under what an older instance accepts.
        let longest = Request::from_wire(
            "--carve\n--route=objects/docks/main-dock/appearance\n--anchor=960,1010\n--avoid=560,960,1360,1040",
        );
        assert!(wire_of(&longest, &"9".repeat(64)).len() < OPEN_MAX as usize);
    }

    #[test]
    fn each_verdict_has_its_answer_and_1_is_an_older_instance() {
        for verdict in [
            Verdict::Unknown,
            Verdict::Same,
            Verdict::Yield,
            Verdict::Keep,
        ] {
            assert_eq!(Verdict::of_code(verdict.code()), Some(verdict));
        }
        assert_eq!(Verdict::of_code(1), Some(Verdict::Unknown));
        // What `DefWindowProcW` answers to a message it does not handle.
        assert_eq!(Verdict::of_code(0), None);
    }

    #[test]
    fn the_control_window_of_a_profile_is_found_by_its_own_title() {
        assert_eq!(title_of("gloof Settings"), "gloof Settings control");
        assert_ne!(
            title_of("gloof Settings"),
            title_of("gloof Settings (gpui)")
        );
    }

    #[test]
    fn nobody_answers_for_a_profile_that_does_not_run() {
        let title = format!("gloof Settings (test-{})", std::process::id());
        assert!(!ask_running(
            &title,
            &Request::for_mode(Mode::Compact),
            Duration::ZERO
        ));
    }
}
