//! Product lifecycle actions exposed through the first-party notification-area icon.

use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use loof_ipc::system::{Anchor, OpenSettings, Presentation};
use loof_winsys::control_tray::{self as native, ControlAction};

use crate::service_supervisor::{ServiceContext, ServiceSupervisor};

/// The UI host, the shell of Bars and Docks, runs (`main::supervise` notes it). The click on the
/// icon no longer depends on it; it is still read where the click is decided.
static SHELL_RUNNING: AtomicBool = AtomicBool::new(false);

/// The supervision loop notes that the UI host started or ended.
pub(crate) fn note_shell(running: bool) {
    SHELL_RUNNING.store(running, Ordering::Release);
}

/// What a click on the icon opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClickTarget {
    Settings,
}

/// One door: the icon opens what Gloofy opens by default, Settings on its home page, whether
/// the shell runs or not. Carve stays one entry of the icon's menu.
fn click_target(_shell_runs: bool) -> ClickTarget {
    ClickTarget::Settings
}

pub fn register(supervisor: &mut ServiceSupervisor, shutdown_requested: Arc<AtomicBool>) {
    supervisor.spawn("control-tray", move |context| {
        run_control_tray(context, shutdown_requested.clone())
    });
}

fn run_control_tray(
    context: ServiceContext,
    shutdown_requested: Arc<AtomicBool>,
) -> Result<(), String> {
    context.on_stop(native::wake);
    let stop_context = context.clone();
    let heartbeat_context = context;
    // Only the public Velopack install offers its own removal: never the daily
    // installation, which shares the default data roots, nor a development build.
    let options = native::MenuOptions {
        uninstall: loof_profile::install::uninstall_offered(),
    };
    native::run(
        options,
        move |action| match action {
            ControlAction::IconClick => {
                let opened = match click_target(SHELL_RUNNING.load(Ordering::Acquire)) {
                    ClickTarget::Settings => open_settings(),
                };
                if let Err(error) = opened {
                    eprintln!("[control-tray] {error}");
                }
            }
            ControlAction::OpenCarve => {
                if let Err(error) = open_carve() {
                    eprintln!("[control-tray] {error}");
                }
            }
            ControlAction::OpenSettings => {
                if let Err(error) = open_settings() {
                    eprintln!("[control-tray] {error}");
                }
            }
            ControlAction::OpenLogsFolder => {
                if let Err(error) = loof_profile::logs::open_folder() {
                    eprintln!("[control-tray] cannot open the log folder: {error}");
                }
            }
            ControlAction::Restart => launch_sibling(core_executable_name(), None),
            ControlAction::Uninstall => launch_sibling(
                settings_executable_name(),
                Some(loof_profile::install::SETTINGS_UNINSTALL_ARG),
            ),
            ControlAction::Quit => request_shutdown(&shutdown_requested),
        },
        crate::systray::contains_item,
        move || stop_context.is_stopping(),
        move || heartbeat_context.heartbeat(),
    )
}

/// Restarts gloof: starts the sibling core, which takes the session over from this one (single
/// instance handoff), as the tray icon's "Restart gloof" does. Offered by the Launcher.
pub(crate) fn restart_shell() {
    launch_sibling(core_executable_name(), None);
}

/// Asks the supervisor for the normal shutdown of the session (host stopped, taskbar restored),
/// after closing this profile's Settings. Also the last step of an in-app update.
pub fn request_shutdown(shutdown_requested: &AtomicBool) {
    // Only this profile's Settings: a test core never closes the installed one.
    if let Ok(profile) = loof_profile::Profile::current() {
        native::close_settings_window(&profile.settings_window_title());
    }
    shutdown_requested.store(true, Ordering::Release);
}

fn launch_sibling(name: &str, argument: Option<&str>) {
    match sibling_executable(name).and_then(|path| {
        Command::new(&path)
            .args(argument)
            .spawn()
            .map(|_| ())
            .map_err(|error| format!("cannot launch {}: {error}", path.display()))
    }) {
        Ok(()) => {}
        Err(error) => eprintln!("[control-tray] {error}"),
    }
}

/// Opens the sibling Settings product through the same closed path as the control-tray icon.
///
/// Settings is always the GPUI application, shipped next to the core:
/// there is no flag and no second Settings.
pub fn open_settings() -> Result<(), String> {
    open_settings_with(&[])
}

/// Opens Carve, the compact editor: the sibling Settings with `--carve`. A Settings that already
/// runs does not open another window; it switches itself to Carve.
pub fn open_carve() -> Result<(), String> {
    open_settings_with(&carve_request().arguments())
}

/// Opens Carve for the keyboard Launcher: the same request as the icon's, with the Launcher's centre
/// as its call point, so the editor is born from there. The Launcher sends no place of its
/// own and has closed by the time Carve opens, so the centre is worked out from where it opens.
pub fn open_carve_from_launcher() -> Result<(), String> {
    let request = loof_winsys::monitors::pointer_work_area()
        .map(|(work, scale)| launcher_request(launcher_centre(work, scale)))
        .unwrap_or_else(carve_request);
    open_settings_with(&request.arguments())
}

/// The request of a click on the icon: Carve with no object and no anchor, the same [`OpenSettings`]
/// that a surface sends with a place (`system.open_settings`). Settings opens it next to the
/// pointer, where the click was.
fn carve_request() -> OpenSettings {
    OpenSettings {
        presentation: Some(Presentation::Carve),
        ..OpenSettings::default()
    }
}

/// Carve called from the Launcher: no object, the Launcher's centre as the anchor.
fn launcher_request(centre: (i32, i32)) -> OpenSettings {
    OpenSettings {
        presentation: Some(Presentation::Carve),
        anchor: Some(Anchor {
            x: centre.0,
            y: centre.1,
        }),
        ..OpenSettings::default()
    }
}

/// The top of the Launcher's field, as a share of the height of the work area it opens in (the
/// host's `launcher::layout::TOP_SHARE`).
const LAUNCHER_TOP_SHARE: f32 = 0.18;
/// From the top of the Launcher's card to the middle of its field, in logical pixels: the card's
/// padding and border (8 + 1) and half the field (24).
const LAUNCHER_FIELD_MIDDLE: f32 = 33.;

/// The middle of the Launcher's field on a monitor whose work area is `work` (`[left, top, right,
/// bottom]`, physical pixels) at `scale`: centred across, [`LAUNCHER_TOP_SHARE`] of the way down. The
/// Launcher itself is not asked: it is gone when Carve opens, and this is where it was.
fn launcher_centre(work: [i32; 4], scale: f32) -> (i32, i32) {
    let [left, top, right, bottom] = work;
    let across = left + (right - left) / 2;
    let down = top
        + ((bottom - top) as f32 * LAUNCHER_TOP_SHARE).round() as i32
        + (LAUNCHER_FIELD_MIDDLE * scale).round() as i32;
    (across, down)
}

/// Carve is hidden by `H` with a draft pending (or is not any more): the icon carries a `warn` dot
/// while it is. `color` is the edited Theme's `warn`; without it, the design system's. The state is
/// the Settings connection's: it is dropped when that connection closes.
pub(crate) fn note_carve_hidden(hidden: bool, color: Option<[u8; 3]>) {
    native::set_warn_dot(hidden.then(|| color.unwrap_or(WARN_FALLBACK)));
}

/// `palette.feedback.warn` of the design system, the dot's colour when Settings sends none.
const WARN_FALLBACK: [u8; 3] = [0xe8, 0xb3, 0x4b];

/// Launches the sibling Settings with `arguments`, each handed over as one argument (no shell, no
/// splitting). They are the validated arguments of an [`OpenSettings`] request
/// ([`OpenSettings::arguments`]). A Settings that already runs does not start again: a plain page
/// reaches it as an event (`system::open_settings`), a Carve request as the arguments its second
/// instance forwards.
pub fn open_settings_with(arguments: &[String]) -> Result<(), String> {
    let path = sibling_executable(settings_executable_name())?;
    Command::new(&path)
        .args(arguments)
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("cannot launch {}: {error}", path.display()))
}

/// The path of the sibling Settings executable: what the protocol of the Theme updates toast runs.
pub(crate) fn settings_executable_path() -> Result<PathBuf, String> {
    sibling_executable(settings_executable_name())
}

fn sibling_executable(name: &str) -> Result<PathBuf, String> {
    let current = std::env::current_exe()
        .map_err(|error| format!("core executable path is unavailable: {error}"))?;
    current
        .parent()
        .map(|directory| directory.join(name))
        .ok_or_else(|| "product executable directory is unavailable".to_owned())
}

fn core_executable_name() -> &'static str {
    loof_profile::install::CORE_EXE
}

fn settings_executable_name() -> &'static str {
    loof_profile::install::SETTINGS_EXE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_opens_settings_whether_the_shell_runs_or_not() {
        assert_eq!(click_target(true), ClickTarget::Settings);
        assert_eq!(click_target(false), ClickTarget::Settings);
    }

    #[test]
    fn the_launcher_asks_for_carve_with_its_centre_as_the_anchor() {
        // A 1920 x 1040 work area at 100 %: centred across, 18 % down, plus the middle of the field.
        let centre = launcher_centre([0, 0, 1_920, 1_040], 1.);
        assert_eq!(centre, (960, 187 + 33));
        // A second screen on the left (negative origin) at 150 %: its own centre, its own scale.
        let centre = launcher_centre([-2_560, 40, 0, 1_440], 1.5);
        assert_eq!(centre.0, -1_280);
        assert_eq!(centre.1, 40 + 252 + 50);
        let arguments = launcher_request(centre).arguments();
        assert!(arguments.contains(&loof_ipc::system::CARVE_ARGUMENT.to_owned()));
        assert!(
            arguments
                .iter()
                .any(|argument| argument.starts_with("--anchor=")),
            "{arguments:?}"
        );
        assert!(
            !arguments
                .iter()
                .any(|argument| argument.starts_with("--avoid=")),
            "{arguments:?}"
        );
    }

    #[test]
    fn the_dot_follows_carve_hidden_and_goes_with_it() {
        // The only test of this process that touches the icon's dot.
        assert_eq!(native::warn_dot(), None);
        note_carve_hidden(true, None);
        assert_eq!(native::warn_dot(), Some(WARN_FALLBACK));
        // The Theme's own warn colour wins.
        note_carve_hidden(true, Some([1, 2, 3]));
        assert_eq!(native::warn_dot(), Some([1, 2, 3]));
        // Shown again, saved, discarded, or Settings gone: the dot goes whatever colour comes along.
        note_carve_hidden(false, Some([1, 2, 3]));
        assert_eq!(native::warn_dot(), None);
        note_carve_hidden(false, None);
        assert_eq!(native::warn_dot(), None);
    }

    #[test]
    fn the_icon_asks_for_carve_with_the_flag_of_the_install_vocabulary() {
        assert_eq!(
            carve_request().arguments(),
            vec![loof_profile::install::SETTINGS_CARVE_ARG.to_owned()]
        );
        assert_eq!(
            loof_ipc::system::CARVE_ARGUMENT,
            loof_profile::install::SETTINGS_CARVE_ARG
        );
    }

    #[test]
    fn product_actions_resolve_only_sibling_executables() {
        for name in [core_executable_name(), settings_executable_name()] {
            let path = sibling_executable(name).unwrap();
            assert_eq!(path.file_name().unwrap(), name);
            assert_eq!(
                path.parent(),
                std::env::current_exe().unwrap().parent(),
                "{name}"
            );
        }
    }
}
