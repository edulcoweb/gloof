//! What the Keyboard language Module asks Windows: the installed layouts and the active one,
//! the names of their languages, the request to switch, the locks, and, on request only, the raw
//! keyboard input that tells when a lock moves.
//!
//! The layout is per thread: the active one is that of the thread of the window the user works in
//! ([`loof_winsys::attention::foreground_app_window`], which is the last application's while one of
//! gloof's own Flyouts holds the foreground). Nothing here changes the list of installed layouts.

use std::sync::Arc;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Globalization::{
    GetLocaleInfoEx, LCIDToLocaleName, LOCALE_SENGLISHDISPLAYNAME, LOCALE_SISO639LANGNAME,
    LOCALE_SISO3166CTRYNAME,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, REG_SZ, REG_VALUE_TYPE, RegCloseKey, RegOpenKeyExW,
    RegQueryValueExW,
};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, GetKeyboardLayout, GetKeyboardLayoutList, HKL, VK_CAPITAL, VK_NUMLOCK,
};
use windows::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT,
    RIDEV_INPUTSINK, RegisterRawInputDevices,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetWindowThreadProcessId, HWND_MESSAGE, MSG, PostMessageW, PostThreadMessageW, RegisterClassW,
    TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_INPUT, WM_INPUTLANGCHANGEREQUEST, WM_QUIT,
    WNDCLASSW,
};
use windows::core::{PCWSTR, w};

/// `INPUTLANGCHANGE_FORWARD`: the next layout, in the order of Win + Space.
const INPUTLANGCHANGE_FORWARD: usize = 2;

/// The installed layouts, as the handles Windows lists for this process, in the order of the
/// language switcher.
pub(super) fn installed() -> Vec<isize> {
    // SAFETY: the documented two-step query: the count, then a list of that size.
    unsafe {
        let count = GetKeyboardLayoutList(None);
        if count <= 0 {
            return Vec::new();
        }
        let mut list = vec![HKL::default(); count as usize];
        let written = GetKeyboardLayoutList(Some(&mut list));
        list.truncate(written.max(0) as usize);
        list.into_iter().map(|hkl| hkl.0 as isize).collect()
    }
}

/// The layout the user types with: that of the thread of the window they work in.
pub(super) fn active() -> Option<isize> {
    let window = loof_winsys::attention::foreground_app_window()?;
    // SAFETY: documented reads on a window handle value.
    unsafe {
        let thread = GetWindowThreadProcessId(HWND(window as *mut core::ffi::c_void), None);
        (thread != 0).then(|| GetKeyboardLayout(thread).0 as isize)
    }
}

/// A string of `GetLocaleInfoEx` for the language `lang`.
fn locale_info(lang: u16, kind: u32) -> String {
    let mut name = [0u16; 85];
    // SAFETY: local buffers and their lengths.
    unsafe {
        if LCIDToLocaleName(u32::from(lang), Some(&mut name), 0) <= 0 {
            return String::new();
        }
        let mut text = [0u16; 128];
        let written = GetLocaleInfoEx(PCWSTR(name.as_ptr()), kind, Some(&mut text));
        if written <= 1 {
            return String::new();
        }
        String::from_utf16_lossy(&text[..written as usize - 1])
    }
}

/// What Windows says of a layout's language.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Language {
    /// `fr`.
    pub iso: String,
    /// `FR`.
    pub country: String,
    /// `French (France)`.
    pub name: String,
}

pub(super) fn language_of(lang: u16) -> Language {
    Language {
        iso: locale_info(lang, LOCALE_SISO639LANGNAME),
        country: locale_info(lang, LOCALE_SISO3166CTRYNAME),
        name: locale_info(lang, LOCALE_SENGLISHDISPLAYNAME),
    }
}

/// The text Windows gives a keyboard layout (`US`, `French`), from its `KLID`.
pub(super) fn layout_text(klid: &str) -> String {
    let path: Vec<u16> = format!(r"SYSTEM\CurrentControlSet\Control\Keyboard Layouts\{klid}")
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let mut key = HKEY::default();
    // SAFETY: a NUL-terminated local path, a local buffer and its size; the key is closed.
    unsafe {
        if RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(path.as_ptr()),
            None,
            KEY_QUERY_VALUE,
            &mut key,
        )
        .is_err()
        {
            return String::new();
        }
        let mut buffer = [0u16; 128];
        let mut size = (buffer.len() * 2) as u32;
        let mut kind = REG_VALUE_TYPE::default();
        let read = RegQueryValueExW(
            key,
            w!("Layout Text"),
            None,
            Some(&mut kind),
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        );
        let _ = RegCloseKey(key);
        if read.is_err() || kind != REG_SZ {
            return String::new();
        }
        let units = (size as usize / 2).min(buffer.len());
        let end = buffer[..units]
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(units);
        String::from_utf16_lossy(&buffer[..end])
    }
}

/// Caps Lock and Num Lock, as the toggle bit of their keys says.
pub(super) fn locks() -> (bool, bool) {
    // SAFETY: documented reads of the key state.
    unsafe {
        (
            GetKeyState(i32::from(VK_CAPITAL.0)) & 1 != 0,
            GetKeyState(i32::from(VK_NUMLOCK.0)) & 1 != 0,
        )
    }
}

/// Asks the window the user works in to switch: to the next layout (`None`) or to `hkl`. The
/// window's own thread does it, as it does for the shortcut; nothing is installed or removed.
pub(super) fn request(hkl: Option<isize>) -> Result<(), String> {
    let window = loof_winsys::attention::foreground_app_window()
        .ok_or_else(|| "no application window to switch the layout of".to_owned())?;
    let (wparam, lparam) = match hkl {
        None => (INPUTLANGCHANGE_FORWARD, 0),
        Some(hkl) => (0, hkl),
    };
    // SAFETY: a documented post to a window handle value.
    unsafe {
        PostMessageW(
            Some(HWND(window as *mut core::ffi::c_void)),
            WM_INPUTLANGCHANGEREQUEST,
            WPARAM(wparam),
            LPARAM(lparam),
        )
    }
    .map_err(|error| format!("the layout request was refused: {error}"))
}

// ── Locks ────────────────────────────────────────────────────────────────────────────────────

/// Raw keyboard input of the whole session, received while this value lives: a thread with a hidden
/// window registered with `RIDEV_INPUTSINK`, which calls `wake` when Caps Lock or Num Lock is
/// released. It needs no hook procedure in the path of the keystrokes, and it exists only while a
/// Bar asks to follow the locks.
pub(super) struct LockWatch {
    thread: u32,
    join: Option<std::thread::JoinHandle<()>>,
}

thread_local! {
    static WAKE: std::cell::RefCell<Option<Arc<dyn Fn() + Send + Sync>>> =
        const { std::cell::RefCell::new(None) };
}

/// Whether a raw keyboard message is the release of a lock key.
fn is_lock_release(vkey: u16, flags: u16) -> bool {
    const RI_KEY_BREAK: u16 = 1;
    flags & RI_KEY_BREAK != 0 && (vkey == VK_CAPITAL.0 || vkey == VK_NUMLOCK.0)
}

extern "system" fn watch_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if message == WM_INPUT {
        let mut raw = RAWINPUT::default();
        let mut size = size_of::<RAWINPUT>() as u32;
        // SAFETY: a documented read into a local structure of the size it is given.
        let read = unsafe {
            GetRawInputData(
                HRAWINPUT(lparam.0 as *mut core::ffi::c_void),
                RID_INPUT,
                Some((&mut raw as *mut RAWINPUT).cast()),
                &mut size,
                size_of::<RAWINPUTHEADER>() as u32,
            )
        };
        // The keyboard member of the union is read only for a keyboard message.
        if read != u32::MAX && raw.header.dwType == 1 {
            // SAFETY: `dwType == RIM_TYPEKEYBOARD` says which member of the union is valid.
            let keyboard = unsafe { raw.data.keyboard };
            if is_lock_release(keyboard.VKey, keyboard.Flags) {
                WAKE.with(|wake| {
                    if let Some(wake) = wake.borrow().as_ref() {
                        wake();
                    }
                });
            }
        }
    }
    // SAFETY: standard delegation.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

impl LockWatch {
    pub(super) fn start(wake: Arc<dyn Fn() + Send + Sync>) -> Result<Self, String> {
        let (ready, started) = std::sync::mpsc::channel::<Result<u32, String>>();
        let join = std::thread::Builder::new()
            .name("loof-language-locks".to_owned())
            .spawn(move || {
                WAKE.with(|slot| *slot.borrow_mut() = Some(wake));
                // SAFETY: the standard sequence (class, hidden message window, raw input, pump) on a
                // thread of its own; the window is destroyed when the pump ends.
                unsafe {
                    let outcome = (|| -> Result<HWND, String> {
                        let instance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
                        let class = w!("gloof.language.locks");
                        RegisterClassW(&WNDCLASSW {
                            lpfnWndProc: Some(watch_proc),
                            hInstance: instance.into(),
                            lpszClassName: class,
                            ..Default::default()
                        });
                        let window = CreateWindowExW(
                            WINDOW_EX_STYLE(0),
                            class,
                            w!("gloof language locks"),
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
                        .map_err(|e| e.to_string())?;
                        let device = RAWINPUTDEVICE {
                            usUsagePage: 1,
                            usUsage: 6,
                            dwFlags: RIDEV_INPUTSINK,
                            hwndTarget: window,
                        };
                        RegisterRawInputDevices(&[device], size_of::<RAWINPUTDEVICE>() as u32)
                            .map_err(|e| format!("raw keyboard input refused: {e}"))?;
                        Ok(window)
                    })();
                    match outcome {
                        Ok(window) => {
                            let _ = ready.send(Ok(GetCurrentThreadId()));
                            let mut message = MSG::default();
                            while GetMessageW(&mut message, None, 0, 0).0 > 0 {
                                let _ = TranslateMessage(&message);
                                DispatchMessageW(&message);
                            }
                            let _ = DestroyWindow(window);
                        }
                        Err(error) => {
                            let _ = ready.send(Err(error));
                        }
                    }
                }
                WAKE.with(|slot| *slot.borrow_mut() = None);
            })
            .map_err(|error| format!("the lock watch thread was refused: {error}"))?;
        match started.recv() {
            Ok(Ok(thread)) => Ok(Self {
                thread,
                join: Some(join),
            }),
            Ok(Err(error)) => {
                let _ = join.join();
                Err(error)
            }
            Err(_) => Err("the lock watch thread ended at once".to_owned()),
        }
    }
}

impl Drop for LockWatch {
    fn drop(&mut self) {
        // SAFETY: a documented quit to the pump of the thread this value started.
        unsafe {
            let _ = PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_release_of_a_lock_key_is_an_event() {
        assert!(is_lock_release(VK_CAPITAL.0, 1));
        assert!(is_lock_release(VK_NUMLOCK.0, 1));
        // The press (the toggle is done when it is released too, but one event per key is enough).
        assert!(!is_lock_release(VK_CAPITAL.0, 0));
        // Any other key.
        assert!(!is_lock_release(0x41, 1));
    }

    #[test]
    fn the_raw_input_watch_starts_and_stops() {
        let watch = LockWatch::start(Arc::new(|| {})).expect("raw keyboard input is available");
        drop(watch);
    }
}
