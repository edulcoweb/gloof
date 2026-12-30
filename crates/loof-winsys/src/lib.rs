//! `loof-winsys` — the core's native windowing subsystem.
//!
//! The native window code as a crate with a **safe API**: the Win32 `unsafe` is
//! encapsulated, the public surface does not leak the types of the `windows` crate.
//! **Protocol-agnostic**: this crate knows neither the IPC nor the dock — it exposes native windows
//! and events. `loof-core` maps them to `loof-ipc::dock`; a future alt-tab can consume it as is
//! (enumeration, filtering, identity, tracking).
//!
//! **This module**: enumeration + "taskbar quality" filtering and app identity,
//! with **self-exclusion by pid** of our own surfaces. Event-driven tracking, icons,
//! commands and thumbnails have their own modules.
//!
//! **COM**: the identity resolution (AUMID through the property store) assumes COM is initialized
//! by the caller (`CoInitializeEx`). Without COM, the identity cleanly falls back to the exe path.

pub mod apps;
pub mod attention;
pub mod commands;
pub mod control_tray;
pub mod dir_watch;
pub mod exclusion;
mod filter;
pub mod flight;
pub mod fs;
pub mod hotkey;
pub mod icons;
mod identity;
pub mod launch;
pub mod monitors;
pub mod notifications;
pub mod perf;
mod screen_grab;
pub mod shell;
pub mod start;
pub mod systray;
pub mod taskbar;
pub mod toast;
pub mod toast_source;
pub mod wallpaper;
pub mod watch;
pub mod watch_trace;

pub use identity::squirrel_launcher;

/// Eligibility verdict of a window for the taskbar/alt-tab list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Retained: appears in the taskbar/alt-tab.
    Include,
    /// Window owned by the loof shell. It is absent from the taskbar/alt-tab and its coming to the
    /// foreground does not replace the active application from the product's point of view.
    ExcludeShell,
    /// Discarded, with the rule that excluded it (useful for "why this window" debugging).
    Exclude(&'static str),
}

impl Decision {
    pub fn is_included(&self) -> bool {
        matches!(self, Decision::Include)
    }
}

/// App identity of a window — **grouping key** (dock, pinned-app matching) and icon cache
/// indexing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppIdentity {
    /// Explicit AUMID (`PKEY_AppUserModel_ID`) — the real taskbar's key (multi-profile browsers,
    /// UWP).
    Aumid(String),
    /// Fallback: full path of the executable.
    Exe(String),
    /// Neither AUMID nor exe resolved (inaccessible process).
    Unknown,
}

impl AppIdentity {
    /// Normalized (case-insensitive) grouping key. Two windows with the same key are grouped under
    /// a single icon.
    pub fn group_key(&self) -> String {
        match self {
            AppIdentity::Aumid(s) => s.to_lowercase(),
            AppIdentity::Exe(p) => p.to_lowercase(),
            AppIdentity::Unknown => "<unknown>".to_string(),
        }
    }
}

/// Snapshot of a top-level window.
#[derive(Debug, Clone)]
pub struct WindowInfo {
    /// Native handle exposed as an `i64` (the crate does not leak `HWND`).
    pub id: i64,
    /// Owning process at observation time. Never exposed directly to renderer code.
    pub pid: u32,
    /// Process creation timestamp (`FILETIME`) used to reject PID/HWND reuse. Zero means unknown and
    /// makes subsequent commands fail closed.
    pub process_started: u64,
    pub title: String,
    pub class: String,
    /// Path of the owning executable, or `None` if inaccessible (protected/elevated process).
    pub exe: Option<String>,
    /// Grouping key — resolved only for the **retained** windows.
    pub identity: AppIdentity,
    pub minimized: bool,
    pub maximized: bool,
    pub focused: bool,
    /// Monitor carrying the window (device name, `\\.\DISPLAY2`) — a dock can list only its own.
    /// Follows the window: see [`watch::WindowEvent::MonitorChanged`].
    pub monitor: String,
    pub decision: Decision,
}

/// Enumerates **all** top-level windows and classifies them. `exclude_pids` = pids of our own
/// surfaces (bar, dock, switcher) to never list, **whatever their styles**.
pub fn windows(exclude_pids: &[u32]) -> Vec<WindowInfo> {
    filter::enumerate(exclude_pids)
}

/// The **retained** windows (what the taskbar/alt-tab would show), excluding our surfaces.
pub fn taskbar_windows(exclude_pids: &[u32]) -> Vec<WindowInfo> {
    filter::enumerate(exclude_pids)
        .into_iter()
        .filter(|w| w.decision.is_included())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_key_is_case_insensitive() {
        assert_eq!(
            AppIdentity::Exe("C:\\App\\Foo.EXE".into()).group_key(),
            AppIdentity::Exe("c:\\app\\foo.exe".into()).group_key()
        );
        assert_eq!(AppIdentity::Unknown.group_key(), "<unknown>");
    }

    #[test]
    fn taskbar_is_a_subset_of_all_and_never_panics() {
        // Real system enumeration: must never panic, and the retained ones are a consistent subset
        // (all `Include`). No non-vacuity assertion (headless CI).
        let all = windows(&[]);
        let included = taskbar_windows(&[]);
        assert!(included.len() <= all.len());
        assert!(included.iter().all(|w| w.decision.is_included()));
    }

    /// **Probe** (not a test): the "why this window" dump, on the prod code — verdict +
    /// reason, identity, monitor, minimized. Optional filter by substring (title/exe/class,
    /// case-insensitive) through `LOOF_PROBE_MATCH`.
    /// `cargo test -p loof-winsys -- --ignored --nocapture window_dump`
    #[test]
    #[ignore = "probe: depends on the open windows, run by hand"]
    fn window_dump() {
        // SAFETY: COM (STA) required by the identity resolution (AUMID property store).
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
            );
        }
        let needle = std::env::var("LOOF_PROBE_MATCH")
            .unwrap_or_default()
            .to_lowercase();
        let matches = |w: &WindowInfo| {
            needle.is_empty()
                || w.title.to_lowercase().contains(&needle)
                || w.class.to_lowercase().contains(&needle)
                || w.exe
                    .as_deref()
                    .is_some_and(|e| e.to_lowercase().contains(&needle))
        };
        let all = windows(&[]);
        println!("=== {} top-level windows ===", all.len());
        for w in all.iter().filter(|w| matches(w)) {
            let verdict = match &w.decision {
                Decision::Include => "INCLUDED".to_string(),
                Decision::ExcludeShell => "excluded [loof surface]".to_string(),
                Decision::Exclude(reason) => format!("excluded [{reason}]"),
            };
            let exe = w
                .exe
                .as_deref()
                .and_then(|p| p.rsplit(['\\', '/']).next())
                .unwrap_or("<?>");
            println!(
                "{verdict:<28} {exe:<24} min={} mon={:<12} key={:<40} [{}] {}",
                if w.minimized { "O" } else { "." },
                // The monitor is only resolved for the retained windows (like the identity) — here
                // we resolve it for all of them, the probe is precisely there to see the discarded
                // ones.
                if w.monitor.is_empty() {
                    monitors::device_of_window(w.id)
                } else {
                    w.monitor.clone()
                },
                w.identity.group_key(),
                w.class,
                if w.title.is_empty() {
                    "<untitled>"
                } else {
                    &w.title
                },
            );
        }
    }
}
