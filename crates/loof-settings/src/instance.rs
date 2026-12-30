//! Single instance of GPUI Settings per profile (and of Carve, which is the same window).
//!
//! GPUI does not allow choosing the window class (`Zed::Window`, fixed): the old Settings
//! managed with `FindWindowW` on its own class, here a named mutex is authoritative and the
//! already open window is found by its title, with that class. The exact title, specific to the
//! profile (`Profile::settings_window_title`), is also what the core uses to close Settings when
//! gloof exits (`loof-winsys`, `close_settings_window`).
//!
//! **One build per profile**. The second instance tells the running one its build
//! ([`build_id`]) with the request; the running one compares it with its own ([`verdict`]):
//!
//! - same build: the request is done, as always;
//! - another build and nothing unsaved: the running one closes, and the second instance waits for
//!   the profile's instance to come free, then opens itself on the page it was asked;
//! - another build with unsaved changes: the running one does the request and shows a banner that
//!   says it is from another version of gloof, with `Restart Settings`, which closes it through the
//!   usual close (the recap sheet asks about the changes) and starts the second instance's exe
//!   ([`set_relaunch`], [`relaunch_if_asked`]).
//!
//! An instance from before this check does not read the build: it does the request as before and
//! answers like a same build ([`Verdict::Unknown`]). Nothing then closes it: the safest, since it
//! may hold unsaved changes and cannot say so.

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindow,
};
use windows::core::{HSTRING, w};

use loof_profile::Profile;

use crate::launch::Request;

/// Ownership of the instance: the mutex is released when the process exits.
pub struct Guard(HANDLE);

impl Drop for Guard {
    fn drop(&mut self) {
        // SAFETY: handle created by `acquire`, closed only once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

pub enum Instance {
    /// This instance is the first: it opens the window.
    Primary(Guard),
    /// Another instance of the same profile is already running.
    Existing,
}

fn mutex_name(profile: &Profile) -> String {
    profile.object_name(loof_profile::SETTINGS_INSTANCE_OBJECT)
}

/// Takes the profile's instance, or signals that it is taken.
pub fn acquire(profile: &Profile) -> Result<Instance, String> {
    acquire_named(&mutex_name(profile))
}

fn acquire_named(name: &str) -> Result<Instance, String> {
    // SAFETY: valid name, no security attributes; the handle belongs to `Guard`.
    let handle = unsafe { CreateMutexW(None, false, &HSTRING::from(name)) }
        .map_err(|error| format!("cannot create the single-instance mutex: {error}"))?;
    // SAFETY: read right after `CreateMutexW`, on the same thread.
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        // SAFETY: handle obtained above.
        let _ = unsafe { CloseHandle(handle) };
        Ok(Instance::Existing)
    } else {
        Ok(Instance::Primary(Guard(handle)))
    }
}

/// Instance of the uninstall window, common to all profiles: a single
/// uninstall at a time. The temporary copy waits up to `wait` for the confirmation, which
/// launches it then quits, to release the instance.
pub fn acquire_uninstall(wait: std::time::Duration) -> Result<Instance, String> {
    let deadline = std::time::Instant::now() + wait;
    loop {
        match acquire_named(&loof_profile::shared_object_name(
            loof_profile::SETTINGS_UNINSTALL_OBJECT,
        ))? {
            Instance::Existing if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            outcome => return Ok(outcome),
        }
    }
}

/// How long a second instance waits for the running one, which may still be starting.
const ASK_WAIT: Duration = Duration::from_secs(3);
/// How long a second instance waits for a running instance of another build to close.
const TAKE_OVER_WAIT: Duration = Duration::from_secs(10);
const TAKE_OVER_POLL: Duration = Duration::from_millis(100);

/// What a second instance does: it asks the running one for what it was asked itself, Carve or
/// Settings, a page, a place (`control`), with its build, and the running one does it, the window
/// being its own. An instance that does not answer (it predates the control window, or could not
/// create it) is brought forward the old way when Settings was asked for. A running instance of
/// another build that closes to make room hands the profile's instance over: `Some` is that
/// instance, and this process opens the window itself.
pub fn ask_running(profile: &Profile, title: &str, request: &Request) -> Option<Guard> {
    let answer = crate::control::ask(title, request, build_id(), ASK_WAIT);
    match next(answer) {
        Next::Done => {
            if answer == Some(Verdict::Unknown) {
                eprintln!(
                    "[loof-settings] the running Settings did not compare its build: it keeps its window"
                );
            }
            None
        }
        Next::TakeOver => {
            eprintln!(
                "[loof-settings] the running Settings is another build with nothing unsaved: it \
                 closes, this one opens"
            );
            let guard = take_over(profile, TAKE_OVER_WAIT);
            if guard.is_none() {
                eprintln!(
                    "[loof-settings] the running Settings did not close within {} seconds",
                    TAKE_OVER_WAIT.as_secs()
                );
            }
            guard
        }
        Next::Fallback => {
            eprintln!(
                "[loof-settings] the running instance did not answer the request {request:?}"
            );
            if request.presentation.is_none() {
                focus_window(title);
            }
            None
        }
    }
}

/// Waits for the profile's instance to come free, and takes it.
fn take_over(profile: &Profile, wait: Duration) -> Option<Guard> {
    let deadline = Instant::now() + wait;
    loop {
        match acquire(profile) {
            Ok(Instance::Primary(guard)) => return Some(guard),
            Ok(Instance::Existing) if Instant::now() < deadline => {
                std::thread::sleep(TAKE_OVER_POLL);
            }
            Ok(Instance::Existing) => return None,
            Err(error) => {
                eprintln!("[loof-settings] {error}");
                return None;
            }
        }
    }
}

/// Replaces the build of this process (tests between two processes of one build only).
const BUILD_ID_ENV: &str = "LOOF_SETTINGS_BUILD_ID";

/// The build of this process, fixed at its start: the package version, then a fingerprint of the
/// executable (its full path, links resolved, and the time it was written). Another worktree,
/// another installation or a rebuilt executable gives another fingerprint; the same executable
/// gives the same one. `LOOF_SETTINGS_BUILD_ID` replaces it, for the tests between two processes.
pub fn build_id() -> &'static str {
    static ID: OnceLock<String> = OnceLock::new();
    ID.get_or_init(|| {
        if let Ok(id) = std::env::var(BUILD_ID_ENV)
            && is_build_id(&id)
        {
            return id;
        }
        let exe = std::env::current_exe().ok();
        let exe = exe
            .as_ref()
            .and_then(|exe| std::fs::canonicalize(exe).ok())
            .or(exe)
            .unwrap_or_default();
        let written = std::fs::metadata(&exe)
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |since| since.as_nanos());
        fingerprint(
            env!("CARGO_PKG_VERSION"),
            &exe.display().to_string(),
            written,
        )
    })
}

/// `<version>+<16 hex digits>`: the version, then a hash of the executable's path and write time.
fn fingerprint(version: &str, exe: &str, written: u128) -> String {
    let text = format!("{}|{written}", exe.to_lowercase());
    // FNV-1a, 64 bits: the same on both sides whatever the compiler.
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{version}+{hash:016x}")
}

/// Whether `text` can be a build on the wire: short, letters, digits and `.+-_`.
pub fn is_build_id(text: &str) -> bool {
    (1..=64).contains(&text.len())
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b".+-_".contains(&byte))
}

/// What the running instance does with a request, given the build of the instance that sent it.
/// It is also its answer to that instance (`control`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The build was not compared: the sender did not give it, or the running instance predates
    /// the check. The request is done, as before.
    Unknown,
    /// Same build: the request is done.
    Same,
    /// Another build, nothing unsaved: the running instance closes, the sender opens in its place.
    Yield,
    /// Another build with unsaved changes: the request is done, and a banner offers
    /// `Restart Settings`.
    Keep,
}

/// The [`Verdict`] of the running instance of build `own`, with or without unsaved changes, on a
/// request from an instance of build `sender`.
pub fn verdict(own: &str, sender: Option<&str>, unsaved: bool) -> Verdict {
    match sender {
        None => Verdict::Unknown,
        Some(sender) if sender == own => Verdict::Same,
        Some(_) if unsaved => Verdict::Keep,
        Some(_) => Verdict::Yield,
    }
}

/// What a second instance does once the running one answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// The running instance did the request: this process ends.
    Done,
    /// The running instance closes: this process waits for its place and opens the window.
    TakeOver,
    /// Nobody answered: Settings is brought forward the old way.
    Fallback,
}

/// The [`Next`] step after `answer` (`None`: nobody answered).
pub fn next(answer: Option<Verdict>) -> Next {
    match answer {
        None => Next::Fallback,
        Some(Verdict::Yield) => Next::TakeOver,
        Some(Verdict::Unknown | Verdict::Same | Verdict::Keep) => Next::Done,
    }
}

/// The instance of another build that asked the running one: its executable (`None` when it
/// could not be read) and its request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OtherBuild {
    pub exe: Option<PathBuf>,
    pub request: Request,
}

/// The executable to start once this process has ended (`Restart Settings`).
static RELAUNCH: Mutex<Option<OtherBuild>> = Mutex::new(None);

/// Starts `other`'s executable when this process ends (`Some`), or no longer (`None`).
pub fn set_relaunch(other: Option<OtherBuild>) {
    if let Ok(mut relaunch) = RELAUNCH.lock() {
        *relaunch = other;
    }
}

/// Starts the executable `Restart Settings` asked for, once the window is closed and the profile's
/// instance released (`instance` is dropped first), on the page the other instance was asked.
pub fn relaunch_if_asked(instance: Guard) {
    drop(instance);
    let Some(other) = RELAUNCH
        .lock()
        .ok()
        .and_then(|mut relaunch| relaunch.take())
    else {
        return;
    };
    let Some(exe) = other.exe else {
        return;
    };
    let wire = other.request.to_wire();
    let arguments = wire.split('\n').filter(|argument| !argument.is_empty());
    if let Err(error) = std::process::Command::new(&exe).args(arguments).spawn() {
        eprintln!(
            "[loof-settings] Restart Settings: cannot start {}: {error}",
            exe.display()
        );
    }
}

/// Brings to the foreground the GPUI window of this title, if it exists.
pub fn focus_window(title: &str) {
    // SAFETY: Win32 calls on a third-party HWND: a stale HWND fails without effect.
    unsafe {
        if let Ok(hwnd) = FindWindowW(w!("Zed::Window"), &HSTRING::from(title)) {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_second_acquisition_of_a_profile_finds_the_first() {
        let name = format!("Local\\loof.settings.test.{}", std::process::id());
        let first = acquire_named(&name).unwrap();
        assert!(matches!(first, Instance::Primary(_)));
        assert!(matches!(acquire_named(&name).unwrap(), Instance::Existing));
        drop(first);
        // Released: a new instance can be born.
        assert!(matches!(
            acquire_named(&name).unwrap(),
            Instance::Primary(_)
        ));
    }

    #[test]
    fn the_same_build_does_the_request_as_before() {
        let own = "0.1.0+00000000000000aa";
        for unsaved in [false, true] {
            assert_eq!(verdict(own, Some(own), unsaved), Verdict::Same);
        }
        assert_eq!(next(Some(Verdict::Same)), Next::Done);
    }

    #[test]
    fn another_build_with_nothing_unsaved_makes_room() {
        let verdict = verdict(
            "0.1.0+00000000000000aa",
            Some("0.1.0+00000000000000bb"),
            false,
        );
        assert_eq!(verdict, Verdict::Yield);
        assert_eq!(next(Some(verdict)), Next::TakeOver);
    }

    #[test]
    fn another_build_with_unsaved_changes_keeps_its_window() {
        let verdict = verdict(
            "0.1.0+00000000000000aa",
            Some("0.2.0+00000000000000aa"),
            true,
        );
        assert_eq!(verdict, Verdict::Keep);
        // The second instance ends: nothing is closed without the user.
        assert_eq!(next(Some(verdict)), Next::Done);
    }

    #[test]
    fn an_instance_that_does_not_compare_builds_is_never_closed() {
        // A request without a build (an older second instance) is done as before.
        assert_eq!(
            verdict("0.1.0+00000000000000aa", None, false),
            Verdict::Unknown
        );
        // An older running instance answers 1, read as `Unknown`: the second instance ends and
        // never waits for it to close.
        assert_eq!(next(Some(Verdict::Unknown)), Next::Done);
        // Nobody answers: Settings is brought forward the old way.
        assert_eq!(next(None), Next::Fallback);
    }

    #[test]
    fn the_build_tells_executables_apart_and_fits_the_wire() {
        let a = fingerprint("0.1.0-alpha.8", r"C:\gloof\bin\gloof-settings.exe", 1);
        assert_eq!(
            a,
            fingerprint("0.1.0-alpha.8", r"c:\GLOOF\bin\gloof-settings.exe", 1)
        );
        assert_ne!(
            a,
            fingerprint("0.1.0-alpha.8", r"C:\gloof\bin\gloof-settings.exe", 2)
        );
        assert_ne!(
            a,
            fingerprint(
                "0.1.0-alpha.8",
                r"D:\src\target\debug\gloof-settings.exe",
                1
            )
        );
        assert!(a.starts_with("0.1.0-alpha.8+"));
        assert!(is_build_id(&a));
        assert!(is_build_id(build_id()));
        assert!(!is_build_id(""));
        assert!(!is_build_id("a b"));
        assert!(!is_build_id("x\n--route=advanced"));
        assert!(!is_build_id(&"a".repeat(65)));
    }

    #[test]
    fn profiles_have_independent_instances() {
        let gpui = Profile::parse(Some("gpui")).unwrap();
        assert_ne!(mutex_name(&Profile::DEFAULT), mutex_name(&gpui));
        assert_eq!(
            mutex_name(&gpui),
            "Local\\gloof.profile.gpui.settings.instance"
        );
    }
}
