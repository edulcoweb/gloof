//! One global keyboard shortcut, registered with `RegisterHotKey`.
//!
//! No low-level keyboard hook: the system decides conflicts and routes the key to the owner of the
//! registration. [`Hotkey::run`] owns a hidden window and blocks on `GetMessageW` for the life of
//! the service thread, so nothing wakes at rest: a shortcut press, a new binding
//! ([`Hotkey::set`]) and a stop request ([`Hotkey::stop`]) are all window messages.
//!
//! Registration happens on the service thread (a hotkey belongs to the thread that registered it).
//! [`probe`] answers "is this combination free?" from any thread by registering it for an instant.

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};

use windows::Win32::Foundation::{ERROR_HOTKEY_ALREADY_REGISTERED, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetMessageW, MSG, PostMessageW, RegisterClassW, TranslateMessage, WM_APP, WM_HOTKEY, WNDCLASSW,
    WS_OVERLAPPED,
};
use windows::core::w;

/// The service window is told that the wanted binding changed.
const WM_REBIND: u32 = WM_APP + 0x51;
/// The service window is told to leave its message loop.
const WM_LEAVE: u32 = WM_APP + 0x52;
/// Identifier of the service's registration (window scope).
const SERVICE_ID: i32 = 1;
/// Identifier of a probe's registration (thread scope).
const PROBE_ID: i32 = 0x4C4F;

/// A shortcut as Windows takes it: `MOD_*` bits and a virtual-key code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Binding {
    pub modifiers: u32,
    pub virtual_key: u32,
}

impl Binding {
    fn flags(self) -> HOT_KEY_MODIFIERS {
        // Holding the keys down must not fire the shortcut again and again.
        HOT_KEY_MODIFIERS(self.modifiers) | MOD_NOREPEAT
    }
}

/// What the system said about the wanted binding.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Registration {
    /// No binding wanted, or the service is not running yet.
    #[default]
    Idle,
    /// The system routes the shortcut to us.
    Registered,
    /// The system refused it, with a sentence fit to show.
    Failed(String),
}

#[derive(Default)]
struct Shared {
    /// The service window, `0` while there is none.
    window: AtomicIsize,
    stopping: AtomicBool,
    wanted: Mutex<Option<Binding>>,
    state: Mutex<Registration>,
}

/// Handle on the shortcut service. Cloning shares the same service.
#[derive(Clone, Default)]
pub struct Hotkey {
    shared: Arc<Shared>,
}

impl Hotkey {
    pub fn new(binding: Option<Binding>) -> Self {
        let hotkey = Self::default();
        *lock(&hotkey.shared.wanted) = binding;
        hotkey
    }

    /// Changes the wanted binding (`None` releases the shortcut). A running service registers it
    /// at once; its answer is read with [`Hotkey::registration`].
    pub fn set(&self, binding: Option<Binding>) {
        *lock(&self.shared.wanted) = binding;
        self.post(WM_REBIND);
    }

    /// What the system said about the wanted binding.
    pub fn registration(&self) -> Registration {
        lock(&self.shared.state).clone()
    }

    /// The binding the service currently tries to hold.
    pub fn wanted(&self) -> Option<Binding> {
        *lock(&self.shared.wanted)
    }

    /// Makes [`Hotkey::run`] return. Safe from any thread, also before `run` started.
    pub fn stop(&self) {
        self.shared.stopping.store(true, Ordering::SeqCst);
        self.post(WM_LEAVE);
    }

    fn post(&self, message: u32) {
        let window = self.shared.window.load(Ordering::SeqCst);
        if window != 0 {
            let _ = unsafe {
                PostMessageW(Some(HWND(window as *mut _)), message, WPARAM(0), LPARAM(0))
            };
        }
    }

    /// Runs the service on the calling thread until [`Hotkey::stop`]: registers the wanted
    /// binding, calls `on_hotkey` for each press, and releases the shortcut on the way out.
    /// `on_state` hears each answer of the system (after the first registration and after each
    /// [`Hotkey::set`]). Both run on this thread and must stay quick.
    pub fn run(
        &self,
        mut on_hotkey: impl FnMut(),
        mut on_state: impl FnMut(&Registration),
    ) -> Result<(), String> {
        let hinstance = unsafe { GetModuleHandleW(None) }
            .map_err(|error| format!("hotkey module handle unavailable: {error}"))?;
        let class_name = w!("gloof.hotkey");
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: hinstance.into(),
            lpszClassName: class_name,
            ..Default::default()
        };
        // Registering the class twice (a restarted service) fails harmlessly.
        unsafe { RegisterClassW(&class) };
        let window = unsafe {
            CreateWindowExW(
                Default::default(),
                class_name,
                w!("gloof hotkey"),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(hinstance.into()),
                None,
            )
        }
        .map_err(|error| format!("hotkey window creation failed: {error}"))?;

        self.shared
            .window
            .store(window.0 as isize, Ordering::SeqCst);
        let mut held: Option<Binding> = None;
        self.rebind(window, &mut held);
        on_state(&self.registration());

        let mut message = MSG::default();
        // `stopping` is read after the window is published: a stop that came earlier is seen
        // here, a stop that comes later posts `WM_LEAVE`.
        while !self.shared.stopping.load(Ordering::SeqCst) {
            if unsafe { GetMessageW(&mut message, None, 0, 0) }.0 <= 0 {
                break;
            }
            match message.message {
                WM_HOTKEY if message.wParam.0 as i32 == SERVICE_ID => on_hotkey(),
                WM_REBIND => {
                    self.rebind(window, &mut held);
                    on_state(&self.registration());
                }
                WM_LEAVE => break,
                _ => {
                    let _ = unsafe { TranslateMessage(&message) };
                    unsafe { DispatchMessageW(&message) };
                }
            }
        }

        if held.is_some() {
            let _ = unsafe { UnregisterHotKey(Some(window), SERVICE_ID) };
        }
        self.shared.window.store(0, Ordering::SeqCst);
        *lock(&self.shared.state) = Registration::Idle;
        let _ = unsafe { DestroyWindow(window) };
        Ok(())
    }

    /// Brings the registration in line with the wanted binding.
    fn rebind(&self, window: HWND, held: &mut Option<Binding>) {
        let wanted = *lock(&self.shared.wanted);
        if wanted == *held && !matches!(*lock(&self.shared.state), Registration::Failed(_)) {
            return;
        }
        if held.take().is_some() {
            let _ = unsafe { UnregisterHotKey(Some(window), SERVICE_ID) };
        }
        let state = match wanted {
            None => Registration::Idle,
            Some(binding) => {
                match unsafe {
                    RegisterHotKey(
                        Some(window),
                        SERVICE_ID,
                        binding.flags(),
                        binding.virtual_key,
                    )
                } {
                    Ok(()) => {
                        *held = Some(binding);
                        Registration::Registered
                    }
                    Err(error) => Registration::Failed(describe(&error)),
                }
            }
        };
        *lock(&self.shared.state) = state;
    }
}

/// Whether `binding` could be registered right now, by registering it for an instant on the
/// calling thread. A combination this process holds through a [`Hotkey`] is reported as taken:
/// ask [`Hotkey::wanted`] first.
pub fn probe(binding: Binding) -> Result<(), String> {
    unsafe { RegisterHotKey(None, PROBE_ID, binding.flags(), binding.virtual_key) }
        .map_err(|error| describe(&error))?;
    let _ = unsafe { UnregisterHotKey(None, PROBE_ID) };
    Ok(())
}

/// Lets the process `pid` take the foreground. A shortcut press hands the foreground right to the
/// process that owns the registration; the host that draws the Launcher is another process.
pub fn allow_foreground(pid: u32) {
    let _ = unsafe { AllowSetForegroundWindow(pid) };
}

fn describe(error: &windows::core::Error) -> String {
    if error.code() == ERROR_HOTKEY_ALREADY_REGISTERED.to_hresult() {
        "Another program already uses this shortcut.".to_owned()
    } else {
        format!("Windows refused the shortcut ({error})")
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// Ctrl+Alt+Shift+F24: nobody presses it, and no program is likely to hold it.
    const OBSCURE: Binding = Binding {
        modifiers: 0x0001 | 0x0002 | 0x0004,
        virtual_key: 0x87,
    };

    /// The tests that register [`OBSCURE`] take turns: run in parallel, one held the combination
    /// while the other checked that it was free again.
    static OBSCURE_TAKEN: Mutex<()> = Mutex::new(());

    fn take_obscure() -> std::sync::MutexGuard<'static, ()> {
        OBSCURE_TAKEN
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn wait_for(hotkey: &Hotkey, done: impl Fn(&Registration) -> bool) -> Registration {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let state = hotkey.registration();
            if done(&state) || Instant::now() > deadline {
                return state;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_stop_before_the_run_returns_at_once() {
        let hotkey = Hotkey::new(None);
        hotkey.stop();
        hotkey.run(|| {}, |_| {}).unwrap();
        assert_eq!(hotkey.registration(), Registration::Idle);
    }

    #[test]
    fn the_service_registers_rebinds_and_releases() {
        let _turn = take_obscure();
        let hotkey = Hotkey::new(Some(OBSCURE));
        let service = {
            let hotkey = hotkey.clone();
            std::thread::spawn(move || hotkey.run(|| {}, |_| {}))
        };
        let state = wait_for(&hotkey, |state| *state != Registration::Idle);
        if matches!(state, Registration::Failed(_)) {
            // No desktop to register on (headless CI) or the combination is taken: nothing to
            // check here.
            hotkey.stop();
            service.join().unwrap().unwrap();
            return;
        }
        assert_eq!(state, Registration::Registered);

        // Ours: the system reports it taken until we let go.
        assert!(probe(OBSCURE).is_err());

        hotkey.set(None);
        assert_eq!(
            wait_for(&hotkey, |state| *state == Registration::Idle),
            Registration::Idle
        );
        probe(OBSCURE).expect("released by set(None)");

        hotkey.set(Some(OBSCURE));
        assert_eq!(
            wait_for(&hotkey, |state| *state != Registration::Idle),
            Registration::Registered
        );

        hotkey.stop();
        service.join().unwrap().unwrap();
        assert_eq!(hotkey.registration(), Registration::Idle);
        probe(OBSCURE).expect("released by stop");
    }

    #[test]
    fn a_taken_combination_is_reported_not_swallowed() {
        let _turn = take_obscure();
        let held = Hotkey::new(Some(OBSCURE));
        let service = {
            let held = held.clone();
            std::thread::spawn(move || held.run(|| {}, |_| {}))
        };
        if wait_for(&held, |state| *state != Registration::Idle) != Registration::Registered {
            held.stop();
            service.join().unwrap().unwrap();
            return;
        }
        let second = Hotkey::new(Some(OBSCURE));
        let rival = {
            let second = second.clone();
            std::thread::spawn(move || second.run(|| {}, |_| {}))
        };
        let state = wait_for(&second, |state| *state != Registration::Idle);
        assert_eq!(
            state,
            Registration::Failed("Another program already uses this shortcut.".to_owned())
        );
        second.stop();
        rival.join().unwrap().unwrap();
        held.stop();
        service.join().unwrap().unwrap();
    }

    #[test]
    fn the_flags_always_ask_for_no_repeat() {
        let flags = OBSCURE.flags();
        assert_eq!(flags.0 & MOD_NOREPEAT.0, MOD_NOREPEAT.0);
        assert_eq!(flags.0 & 0x0F, 0x07);
    }
}
