// `windows` subsystem (no console), in debug as in release, like the GPUI host.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]
// The demonstration snapshot of the Effects is one large `json!` literal (`effects::demo`).
#![recursion_limit = "256"]
//! loof-settings — Settings, native GPUI application.
//!
//! Separate process launched on demand by the core, as a single instance, the only configuration
//! application. Decorated application window: system titlebar, DWM dark mode followed
//! by GPUI, presence in the taskbar. It talks to the core through the connection ticket and the
//! JSON WebSocket of `loof-ipc`, like the old Settings, removed.
//!
//! The window is the Settings shell: navigable breadcrumb, Ctrl K palette,
//! adaptive button, changes panel, close confirmation. The development pages (connection
//! diagnostics, proofs of the blocking prerequisites B2, widgets by
//! `kind`) stay accessible: Diagnostics entry of the palette, or at startup
//! `LOOF_SETTINGS_GPUI_PAGE=diagnostics|gates|kinds`. `LOOF_SETTINGS_GPUI_OFFLINE=1` loads a
//! demonstration snapshot (compiled registry) without a core, for the captures and the tests of
//! the interface; `LOOF_SETTINGS_GPUI_WINDOW=700x760` sets its size (narrow window) and
//! `LOOF_SETTINGS_GPUI_CAPTURE=<png>` reads back its swap chain (never a screen copy);
//! `LOOF_SETTINGS_GPUI_OFFSCREEN=1` opens the window off any screen, with no focus and no taskbar
//! button, to capture without showing anything (`offscreen`).
//!
//! `--uninstall` opens the uninstall window of the public install (module `uninstall`).
//!
//! The window is also **Carve**, gloof's compact editor: the same window, the same `Shell`, in a
//! compact mode (`frame`, `mode`, `carve`). `--carve` opens it hidden, then shows it compact
//! without taking the focus, next to the object it was asked from (`--anchor=<x,y>`,
//! `--avoid=<l,t,r,b>`, physical pixels), or on the pointer's screen. A second instance never
//! brings the window forward from its own process: it sends the running one what it was asked,
//! Carve or Settings, the page, the place (`control`, `instance`), and the running one does it.
//!
//! `--route=<route>` and `--action=<action>` open Settings on a page and do the action there
//! (`system.open_settings` of the shell, module `launch`); a route Carve took over (the Objects
//! and Appearance pages) opens Carve on its selection. An instance that already runs gets the same
//! request from the second instance, and from the core as an event, and does it in place.
//!
//! `--tour`, which the core passes at the first start of the public install, opens the tour:
//! four gestures to make, the last one Start with Windows (`tour`). The pages say
//! the rest on their first visit (`tips`).
//!
//! Home (`home`) is the first page: what is active, the health of the desktop, the way
//! into Carve. It edits nothing. The tokens (palette, radii) follow the active Theme: see `tokens`.

mod advanced;
mod app;
mod caption;
mod capture;
mod carve;
mod chrome;
mod client;
mod column;
mod control;
mod controls_selftest;
mod crash_report;
mod effect_art;
mod effects;
mod footer;
mod form_memory;
mod form_motion;
mod form_motion_selftest;
mod form_selftest;
mod frame;
mod frame_selftest;
mod gates;
mod goto;
mod header;
mod header_rules;
mod home;
mod home_gestures;
mod home_status;
mod inert;
mod instance;
mod keyboard;
mod kinds;
mod kinds_page;
mod launch;
mod launcher;
mod layout;
mod library;
mod licenses;
mod mode;
mod mode_selftest;
mod model;
mod module_art;
mod motion;
mod nav_mode;
mod navbar;
mod objects;
mod offline;
mod offscreen;
mod palette;
mod perf_recipe;
mod pick;
mod presentation;
mod previews;
mod release_notes;
mod resize_selftest;
mod restart;
mod section;
mod selftest;
mod share;
mod shell_selftest;
mod snapshot_selftest;
mod theme;
mod ticket;
mod tips;
mod tokens;
mod tour;
mod ui_prefs;
mod uninstall;
mod update_dot;
mod updates;
mod updates_themes;
mod updates_themes_demo;
mod updates_themes_selftest;
mod view;
mod window_history;
mod your_changes;

use gpui::{
    Application, Bounds, TitlebarOptions, WindowBackgroundAppearance, WindowBounds, WindowKind,
    WindowOptions, prelude::*, px, size,
};

/// What the opening height leaves free on the screen: taskbar, title bar and a margin.
/// On a screen too short for `layout::opening_size`, the window opens lower rather than overflow.
const SCREEN_MARGIN: f32 = 140.;
/// Minimum size of the content area, without the sidebar, in logical pixels: the
/// window's own minimum adds the sidebar to the width (`nav_mode::min_width`, 704 px). Width:
/// Carve's, so the header (title, Go to… and Carve) fits on one line, without abbreviating (test in
/// `header`). Height: header and about ten rows of a page, title bar included, under the work area
/// of a 1366 × 768 screen at 125 % (about 575 logical px).
pub(crate) const MIN_SIZE: (f32, f32) = layout::MIN_PAGE_SIZE;

const WINDOW_ENV: &str = "LOOF_SETTINGS_GPUI_WINDOW";

/// The opening size, `layout::opening_size` (900 by 644); `LOOF_SETTINGS_GPUI_WINDOW=700x760`
/// overrides it (tests and captures of the narrow window), never read without the variable.
fn open_size(t: &loof_gpui_kit::tokens::Tokens) -> (f32, f32) {
    std::env::var(WINDOW_ENV)
        .ok()
        .and_then(|value| {
            let (width, height) = value.split_once('x')?;
            Some((width.parse().ok()?, height.parse().ok()?))
        })
        .map(|(width, height): (f32, f32)| (width.max(MIN_SIZE.0), height.max(MIN_SIZE.1)))
        .unwrap_or_else(|| layout::opening_size(t))
}

/// The opening height on a screen `screen` px high: the wanted one, brought down to what the screen
/// leaves free, never below the minimum height.
fn fit_height(wanted: f32, screen: f32) -> f32 {
    wanted.min((screen - SCREEN_MARGIN).max(MIN_SIZE.1))
}

fn main() {
    // A panic leaves its cause in crash.log of the logs folder.
    loof_profile::logs::install_panic_hook(env!("CARGO_BIN_NAME"), env!("CARGO_PKG_VERSION"));
    // Its Start menu entry starts it from the release folder, which then stays open.
    loof_profile::install::leave_release_dir();
    if let Err(error) = run() {
        eprintln!("[loof-settings] startup failed: {error}");
        std::process::exit(1);
    }
}

/// Settings of the public install is the application of its Start menu entry: its windows
/// group with that entry on the taskbar instead of under a default id of their own. Development
/// builds, the daily installation and the probe keep Windows' default.
fn declare_app_id() {
    let public = std::env::current_exe()
        .ok()
        .and_then(|exe| loof_profile::install::public_install_root(&exe))
        .is_some();
    if !public {
        return;
    }
    let app_id = windows::core::HSTRING::from(loof_profile::install::SETTINGS_APP_ID);
    // SAFETY: a process-wide property set before any window of the process exists.
    if let Err(error) =
        unsafe { windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(&app_id) }
    {
        eprintln!("[loof-settings] app id not declared: {error}");
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    // `--uninstall` and the temporary copy's `--uninstall-run` open the uninstaller window instead
    // of Settings: no core connection, no Settings instance.
    let arguments: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    match uninstall::parse_mode(&arguments)? {
        uninstall::Mode::Settings => {}
        mode => return uninstall::run(mode),
    }
    let profile = loof_profile::Profile::current()?;
    // `--carve`, `--route=`, `--action=`, `--anchor=`, `--avoid=` (see `launch`): what the shell
    // asked for. Carve is the compact editor instead of full Settings (see `mode`).
    let (launch, ignored) = launch::Request::from_arguments(&arguments);
    // An entry from the desktop opens the compact form, the tray's Settings and a plain launch open
    // `Full` (`form_memory::start_form`).
    let entry = if launch
        .as_ref()
        .is_some_and(launch::Request::starts_in_carve)
    {
        form_memory::Entry::Desktop
    } else {
        form_memory::Entry::Tray
    };
    let start_mode = form_memory::start_form(entry);
    // The build of this process is fixed now, before its executable can change on disk.
    instance::build_id();
    let instance = match instance::acquire(profile)? {
        instance::Instance::Primary(guard) => guard,
        // A running instance of another build that makes room hands its place over.
        instance::Instance::Existing => match instance::ask_running(
            profile,
            &profile.settings_window_title(),
            &launch.clone().unwrap_or_default(),
        ) {
            Some(guard) => guard,
            None => return Ok(()),
        },
    };
    declare_app_id();
    presentation::install_logger();
    launch::log_ignored(&ignored);
    Application::new()
        // The kit icons and the Module pictograms ("Add a Module" catalog).
        .with_assets(module_art::SettingsAssets)
        .run(move |cx| {
            // Without a provider, the patched renderer refuses any window; it lives as long as the
            // app.
            match presentation::register() {
                Ok(registration) => std::mem::forget(registration),
                Err(error) => {
                    eprintln!("[loof-settings] presentation rejected: {error}");
                    cx.quit();
                    return;
                }
            }
            // What the presentation repairs is written down.
            presentation::install_incident_log();
            // Kit fallback tokens (the core's resolved style will replace them) and widget
            // keyboard.
            loof_gpui_kit::tokens::Tokens::fallback().install(cx);
            loof_gpui_kit::init(cx);
            goto::bind_keys(cx);
            chrome::bind_keys(cx);
            pick::bind_keys(cx);
            let start = std::env::var("LOOF_SETTINGS_GPUI_PAGE")
                .ok()
                .and_then(|name| app::DevPage::from_env(&name));
            let (client, notices) = client::spawn(Box::new(ticket::load));
            // The sidebar widens the minimum window.
            let min_width = nav_mode::min_width();
            frame::set_sidebar_width(nav_mode::SIDEBAR_WIDTH);
            // The width the column was dragged to in the last session.
            nav_mode::load_column_width();
            let open_size = open_size(&loof_gpui_kit::tokens::tokens(cx));
            let offscreen = offscreen::requested();
            let carve = start_mode == frame::Mode::Compact;
            // Except a requested size (environment variable) or offscreen capture, which want their
            // own.
            let height = match cx.primary_display() {
                Some(display) if !offscreen && std::env::var_os(WINDOW_ENV).is_none() => {
                    fit_height(open_size.1, f32::from(display.bounds().size.height))
                }
                _ => open_size.1,
            };
            let open_size = (open_size.0.max(min_width), height);
            let bounds = Bounds::centered(None, size(px(open_size.0), px(open_size.1)), cx);
            let opened = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    // No native title bar: GPUI removes the non-client area and gloof
                    // draws the one header, `frame` answers what each part of it is. The title stays
                    // the window's, for Alt+Tab and the taskbar. `LOOF_SETTINGS_NATIVE_TITLE_BAR=1`
                    // gives the system's bar back.
                    titlebar: Some(TitlebarOptions {
                        title: Some(profile.settings_window_title().into()),
                        appears_transparent: frame::frameless(),
                        ..Default::default()
                    }),
                    // Offscreen (captures): created hidden, `offscreen::park` shows it off the
                    // desktop. Carve: created hidden too, the first switch shows it compact
                    // without activating it (`mode`).
                    focus: !offscreen && !carve,
                    show: !offscreen && !carve,
                    kind: WindowKind::Normal,
                    is_movable: true,
                    is_resizable: true,
                    is_minimizable: true,
                    window_background: WindowBackgroundAppearance::Opaque,
                    window_min_size: Some(size(px(min_width), px(MIN_SIZE.1))),
                    ..Default::default()
                },
                |window, cx| {
                    cx.new(|cx| {
                        app::Shell::new(client, notices, start, launch, start_mode, window, cx)
                    })
                },
            );
            let handle = match opened {
                Ok(handle) => handle,
                Err(error) => {
                    eprintln!("[loof-settings] window not opened: {error}");
                    cx.quit();
                    return;
                }
            };
            if offscreen {
                offscreen::park(handle, open_size, cx);
            } else if !carve {
                // Shown at its creation: it must present a frame. Carve shows later, through
                // its first switch, which checks it then.
                cx.spawn(async move |cx| presentation::watch_reveal(handle, 0, cx).await)
                    .detach();
            }
            offline::load_if_requested(handle, cx);
            // The row board of Carve's Look face has a window of its own to capture.
            if !carve::look::board::capture_if_requested(cx) {
                capture::spawn_if_requested(handle, cx);
            }
            mode::restore_start_frame(handle, cx);
            resize_selftest::spawn_if_requested(handle, cx);
            form_selftest::spawn_if_requested(handle, cx);
            frame_selftest::spawn_if_requested(handle, cx);
            form_motion_selftest::spawn_if_requested(handle, cx);
            mode_selftest::spawn_if_requested(handle, cx);
            carve::options::selftest::spawn_if_requested(handle, cx);
            carve::options::realtest::spawn_if_requested(handle, cx);
            carve::look::selftest::spawn_if_requested(handle, cx);
            carve::look::theme_modal_selftest::spawn_if_requested(handle, cx);
            carve::look::real_selftest::spawn_if_requested(handle, cx);
            carve::pick::selftest::spawn_if_requested(handle, cx);
            controls_selftest::spawn_if_requested(handle, cx);
            shell_selftest::spawn_if_requested(handle, cx);
            snapshot_selftest::spawn_if_requested(handle, cx);
            updates_themes_selftest::spawn_if_requested(handle, cx);
            keyboard::spawn_if_requested(handle, cx);
            advanced::selftest::spawn_if_requested(handle, cx);
            library::selftest::spawn_if_requested(handle, cx);
            // Automatic test of the prerequisites, on demand (environment variable).
            selftest::spawn_if_requested(handle, cx);
            selftest::apply_demo_if_requested(handle, cx);
            selftest::dump_if_requested(handle, cx);
            // Closing the Settings window closes the application, even if the kit gallery (Advanced
            // › Developer) is still open; closing the gallery alone closes nothing.
            let main_window = handle.window_id();
            cx.on_window_closed(move |cx| {
                if !cx.windows().iter().any(|w| w.window_id() == main_window) {
                    cx.quit();
                }
            })
            .detach();
        });
    // `Restart Settings`: the instance is released, then the other build starts.
    instance::relaunch_if_asked(instance);
    Ok(())
}

#[cfg(test)]
mod binary_name_tests {
    /// The core launches this binary by the name of `loof_profile::install`.
    #[test]
    fn this_binary_has_the_name_of_loof_profile() {
        assert_eq!(
            format!("{}.exe", env!("CARGO_BIN_NAME")),
            loof_profile::install::SETTINGS_EXE
        );
    }
}

#[cfg(test)]
mod open_size_tests {
    use super::*;

    #[test]
    fn the_window_opens_at_its_height_on_a_tall_screen_and_lower_on_a_short_one() {
        // 1080p at 100 %: the whole wanted height; 1080p at 125 % (864 logical px): what the screen
        // leaves.
        let wanted = layout::opening_size(&loof_gpui_kit::tokens::Tokens::fallback()).1;
        assert_eq!(wanted, 644.);
        assert_eq!(fit_height(wanted, 1_080.), wanted);
        assert_eq!(fit_height(wanted, 864.), wanted);
        // 1080p at 150 % (720 logical px): 580, where Home still fits with one row in its list;
        // 1366 x 768 at 125 % (614 logical px): the minimum, and the body scrolls.
        assert_eq!(fit_height(wanted, 720.), 580.);
        assert_eq!(fit_height(wanted, 614.), MIN_SIZE.1);
        // Never below the minimum height, nor higher than wanted.
        assert_eq!(fit_height(wanted, 400.), MIN_SIZE.1);
        assert_eq!(fit_height(600., 2_160.), 600.);
    }

    #[test]
    fn the_minimum_window_is_704_by_480() {
        assert_eq!(MIN_SIZE, (520., 480.));
        assert_eq!(nav_mode::min_width(), 704.);
    }
}
