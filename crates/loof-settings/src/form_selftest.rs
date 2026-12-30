//! Form test (`LOOF_SETTINGS_GPUI_FORM_SELFTEST=<report.json>`), never active without the
//! variable. It switches **its own window**, on a real screen, between the two forms (`Compact`, the
//! column, and `Full`, Settings) and reads the rectangles back from Win32:
//!
//! - `Compact` → `Full` → `Compact` from a window that never was `Full` by itself: the full window is
//!   the column and the sidebar on its left (`frame::expand_rect`), its **client area** has the right
//!   edge of the column's and its bottom, and its top below the title bar when the column is against
//!   the top of the work area; the column comes back **to the pixel**, three times over;
//! - `Full` at its opening size → `Compact` → `Full`: the opening rectangle comes back, not a 704;
//! - `Full` moved by the user (`SetWindowPos`, then a simulated `WM_EXITSIZEMOVE`, which is what the
//!   end of a move loop sends) → `Compact` → `Full`: the moved rectangle comes back, and the column
//!   is the one it was;
//! - a column against the left edge of the work area: the expanded window is folded into the screen,
//!   as little as needed;
//! - a maximized full window: restored for `Compact`, maximized again for `Full`, and the rectangle
//!   it restores to is the one it had;
//! - the styles of `Full` are those GPUI gave the window, not something in between; the client area
//!   of `Full` is inside the work area; the frame the window has is the one `expand_rect` counted;
//! - every switch presents: no empty frame, no transparent pixel, no commit that exposes what is
//!   behind the window (the measure of `resize_selftest`).
//!
//! No input is injected, no screen is copied: the window's own swap chain is read back. The window is
//! on the real screen: run it under a profile of its own with `LOOF_SETTINGS_GPUI_OFFLINE=1` (see
//! `run-form.ps1`). A test session saves and reads no rectangle (`ui_prefs::test_session`).

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::{App, AsyncApp, WindowHandle};
use loof_gpui_kit::presentation;
use serde_json::{Value, json};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GWL_STYLE, GetClientRect, GetWindowLongPtrW, GetWindowRect, IsZoomed, SW_MAXIMIZE,
    SW_RESTORE, SWP_NOACTIVATE, SWP_NOZORDER, SendMessageW, SetWindowPos, ShowWindow,
    WM_EXITSIZEMOVE, WS_CAPTION, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_MAXIMIZE,
    WS_MINIMIZE, WS_THICKFRAME, WS_VISIBLE,
};

use crate::app::Shell;
use crate::frame::{self, FullOrigin, Mode, Show};
use crate::mode::switch;
use crate::nav_mode::SIDEBAR_WIDTH;

const VARIABLE: &str = "LOOF_SETTINGS_GPUI_FORM_SELFTEST";
/// How long a switch is given to reach the screen before the window is read: the motion of the
/// rectangle (`form_motion::MORPH_MS`), whose last step of a debug build may land some 75 ms after it,
/// then the form taken at its end.
const SETTLE_MS: u64 = 700;
/// Round trips of the column, to see a drift.
const ROUNDS: usize = 3;

pub fn spawn_if_requested(handle: WindowHandle<Shell>, cx: &mut App) {
    let Ok(report_path) = std::env::var(VARIABLE) else {
        return;
    };
    cx.spawn(async move |cx: &mut AsyncApp| {
        let started = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_millis() as u64);
        let mut run = Run {
            handle,
            checks: Vec::new(),
            steps: Vec::new(),
        };
        run.execute(cx).await;
        let ok = run.checks.iter().all(|(_, ok)| *ok);
        let report = json!({
            "ok": ok,
            "started_unix_ms": started,
            "build": if cfg!(debug_assertions) { "debug" } else { "release" },
            "checks": run.checks.iter()
                .map(|(name, ok)| json!({ "name": name, "ok": ok }))
                .collect::<Vec<_>>(),
            "steps": run.steps,
        });
        let _ = std::fs::write(
            &report_path,
            serde_json::to_string_pretty(&report).unwrap_or_default(),
        );
        eprintln!("[form-selftest] {}", if ok { "OK" } else { "FAILED" });
        std::process::exit(i32::from(!ok));
    })
    .detach();
}

/// The page and the form of the window, read after the toggle.
#[derive(Clone, Debug, PartialEq)]
struct Toggled {
    mode: Mode,
    carve_page: bool,
    element: loof_settings_model::route::Element,
    selection: loof_settings_model::carve::Selection,
    panel: bool,
}

struct Run {
    handle: WindowHandle<Shell>,
    checks: Vec<(String, bool)>,
    steps: Vec<Value>,
}

/// The window as Win32 gives it back after a switch, physical pixels of the virtual desktop.
#[derive(Clone, Copy, Debug)]
struct Snapshot {
    /// `GetWindowRect`.
    outer: [i32; 4],
    /// The client area, in screen coordinates.
    client: [i32; 4],
    /// The part of the window the eye sees (DWM), if the system says.
    visible: Option<[i32; 4]>,
    style: isize,
    ex: isize,
    zoomed: bool,
    dpi: u32,
    /// The work area of the screen the window is on.
    work: [i32; 4],
    /// The toggle of the header on the screen: the right edge and the top, physical pixels. It is the
    /// rightmost control the header published.
    toggle: Option<[i32; 2]>,
}

impl Snapshot {
    /// What the frame takes around the client area on each side.
    fn insets(&self) -> frame::Insets {
        frame::Insets {
            left: self.client[0] - self.outer[0],
            top: self.client[1] - self.outer[1],
            right: self.outer[2] - self.client[2],
            bottom: self.outer[3] - self.client[3],
        }
    }

    fn client_inside_work(&self) -> bool {
        self.client[0] >= self.work[0]
            && self.client[1] >= self.work[1]
            && self.client[2] <= self.work[2]
            && self.client[3] <= self.work[3]
    }

    fn json(&self) -> Value {
        json!({
            "outer": self.outer,
            "client": self.client,
            "visible": self.visible,
            "insets": [self.insets().left, self.insets().top, self.insets().right, self.insets().bottom],
            "style": format!("{:#x}", self.style),
            "ex_style": format!("{:#x}", self.ex),
            "maximized": self.zoomed,
            "dpi": self.dpi,
            "work": self.work,
            "toggle": self.toggle,
        })
    }
}

fn read(hwnd: isize) -> Snapshot {
    let hwnd = HWND(hwnd as _);
    let mut outer = RECT::default();
    let mut client = RECT::default();
    let mut origin = POINT::default();
    let mut visible = RECT::default();
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: reads the state of this process's window, from its UI thread.
    unsafe {
        let _ = GetWindowRect(hwnd, &mut outer);
        let _ = GetClientRect(hwnd, &mut client);
        let _ = ClientToScreen(hwnd, &mut origin);
        let seen = DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut visible as *mut _ as *mut _,
            std::mem::size_of::<RECT>() as u32,
        )
        .is_ok();
        let _ = GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info);
        let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.;
        let toggle = frame::header_hits()
            .controls
            .iter()
            .max_by(|a, b| a[2].total_cmp(&b[2]))
            .map(|toggle| {
                [
                    origin.x + (toggle[2] * scale).round() as i32,
                    origin.y + (toggle[1] * scale).round() as i32,
                ]
            });
        Snapshot {
            toggle,
            outer: [outer.left, outer.top, outer.right, outer.bottom],
            client: [
                origin.x,
                origin.y,
                origin.x + client.right,
                origin.y + client.bottom,
            ],
            visible: seen.then_some([visible.left, visible.top, visible.right, visible.bottom]),
            style: GetWindowLongPtrW(hwnd, GWL_STYLE),
            ex: GetWindowLongPtrW(hwnd, GWL_EXSTYLE),
            zoomed: IsZoomed(hwnd).as_bool(),
            dpi: GetDpiForWindow(hwnd),
            work: [
                info.rcWork.left,
                info.rcWork.top,
                info.rcWork.right,
                info.rcWork.bottom,
            ],
        }
    }
}

fn to_rect(rect: [i32; 4]) -> RECT {
    RECT {
        left: rect[0],
        top: rect[1],
        right: rect[2],
        bottom: rect[3],
    }
}

fn place(hwnd: isize, rect: [i32; 4]) {
    // SAFETY: moves this process's window from its UI thread, outside any borrow of the
    // application (the same path as the user's move or resize).
    let moved = unsafe {
        SetWindowPos(
            HWND(hwnd as _),
            None,
            rect[0],
            rect[1],
            rect[2] - rect[0],
            rect[3] - rect[1],
            SWP_NOZORDER | SWP_NOACTIVATE,
        )
    };
    if let Err(error) = moved {
        eprintln!("[form-selftest] SetWindowPos failed: {error}");
    }
}

async fn pause(cx: &mut AsyncApp, ms: u64) {
    cx.background_executor()
        .timer(Duration::from_millis(ms))
        .await;
}

/// The bits of a style that are the window's state, not its frame.
const STATE: isize = (WS_VISIBLE.0 | WS_MINIMIZE.0 | WS_MAXIMIZE.0) as isize;

impl Run {
    fn check(&mut self, name: impl Into<String>, ok: bool) {
        let name = name.into();
        if !ok {
            eprintln!("[form-selftest] FAIL {name}");
        }
        self.checks.push((name, ok));
    }

    fn hwnd(&self, cx: &mut AsyncApp) -> isize {
        self.handle
            .update(cx, |shell, _, _| shell.frame.hwnd())
            .unwrap_or(0)
    }

    /// One switch, read back, with the presentation measured (no empty frame, no transparent pixel,
    /// nothing exposed).
    async fn go(&mut self, target: Mode, label: &str, cx: &mut AsyncApp) -> Snapshot {
        presentation::trace_start();
        let timing = switch(self.handle, target, Show::Keep, false, cx);
        pause(cx, SETTLE_MS).await;
        let trace = presentation::trace_take().unwrap_or_default();
        let shot = read(self.hwnd(cx));
        let clean = trace.presents_empty == 0
            && trace.exposed_commits == 0
            && trace.presents_with_transparent_pixels == 0
            && trace.presents > 0;
        let win32_us = timing.map(|timing| timing.borrow().win32.total_us);
        self.check(format!("{label}: the presentation is clean"), clean);
        self.steps.push(json!({
            "label": label,
            "to": format!("{target:?}"),
            "window": shot.json(),
            "win32_us": win32_us,
            "trace": {
                "presents": trace.presents,
                "presents_empty": trace.presents_empty,
                "presents_with_transparent_pixels": trace.presents_with_transparent_pixels,
                "exposed_commits": trace.exposed_commits,
            },
        }));
        shot
    }

    async fn execute(&mut self, cx: &mut AsyncApp) {
        pause(cx, 2_000).await;
        let hwnd = self.hwnd(cx);
        // The window as GPUI created it: Settings, the opening size, centered. Its frame is the
        // reference for every `Full` after it.
        let opening = read(hwnd);
        let scale = opening.dpi as f32 / 96.;
        let side = (SIDEBAR_WIDTH * scale).round() as i32;
        let mut identity = opening.json();
        identity["scale"] = json!(scale);
        identity["sidebar_px"] = json!(side);
        self.steps
            .push(json!({ "label": "start", "window": identity }));
        self.check("start: Settings is on a screen, not maximized", {
            !opening.zoomed && opening.client_inside_work()
        });

        // 1. The opening rectangle of Settings, to the column and back.
        let column_a = self.go(Mode::Compact, "default: to Compact", cx).await;
        let back = self.go(Mode::Full, "default: to Full", cx).await;
        self.check(
            "default: the opening rectangle of Settings comes back to the pixel (not a 704)",
            back.outer == opening.outer,
        );
        self.check(
            "default: its origin is Default",
            frame::geometry().full_origin == FullOrigin::Default,
        );
        let again = self
            .go(Mode::Compact, "default: to Compact again", cx)
            .await;
        self.check(
            "default: the column is where it was, to the pixel",
            again.outer == column_a.outer,
        );
        self.styles_of_compact(&again);
        self.styles_of_full(&back, &opening, "default");

        // 2. Compact -> Full -> Compact, from a window that was never Full by itself.
        frame::forget_full_rectangle();
        let column = again;
        for round in 0..ROUNDS {
            let label = format!("column round {round}");
            let full = self.go(Mode::Full, &format!("{label}: to Full"), cx).await;
            self.expanded(&label, &column, &full, side, scale);
            self.styles_of_full(&full, &opening, &label);
            let back = self
                .go(Mode::Compact, &format!("{label}: to Compact"), cx)
                .await;
            self.check(
                format!("{label}: the column comes back to the pixel"),
                back.outer == column.outer,
            );
            self.check(
                format!("{label}: Compact has the frame of the column"),
                back.client == back.outer,
            );
            self.styles_of_compact(&back);
        }

        // 3. The user placed the full window: it is kept, the column is not touched.
        let full = self.go(Mode::Full, "moved: to Full", cx).await;
        let mut moved = full.outer;
        let step = (60.0 * scale) as i32;
        moved[0] -= step;
        moved[1] += step / 2;
        moved[2] -= step;
        moved[3] -= step;
        place(hwnd, moved);
        pause(cx, 250).await;
        let placed = read(hwnd);
        // The end of the move loop, as the system sends it.
        // SAFETY: a message to this process's window from its UI thread.
        unsafe {
            SendMessageW(
                HWND(hwnd as _),
                WM_EXITSIZEMOVE,
                Some(WPARAM(0)),
                Some(LPARAM(0)),
            );
        }
        self.check(
            "moved: the end of a move makes the rectangle the user's",
            frame::geometry().full_origin == FullOrigin::User,
        );
        self.go(Mode::Compact, "moved: to Compact", cx).await;
        let back = read(hwnd);
        self.check(
            "moved: the column is the one it was, to the pixel",
            back.outer == column.outer,
        );
        let kept = self.go(Mode::Full, "moved: to Full", cx).await;
        self.check(
            "moved: the rectangle the user left comes back to the pixel, not a 704",
            kept.outer == placed.outer,
        );
        self.styles_of_full(&kept, &opening, "moved");
        self.go(Mode::Compact, "moved: to Compact again", cx).await;
        let kept = self.go(Mode::Full, "moved: to Full again", cx).await;
        self.check(
            "moved: still the same after another round trip",
            kept.outer == placed.outer,
        );
        self.go(Mode::Compact, "moved: back to Compact", cx).await;

        // 4. A column against the left edge: the expanded window folds into the screen.
        frame::forget_full_rectangle();
        let work = column.work;
        let width = column.outer[2] - column.outer[0];
        let left_column = [work[0], work[1], work[0] + width, work[3]];
        place(hwnd, left_column);
        pause(cx, 250).await;
        let left_column = read(hwnd);
        let full = self.go(Mode::Full, "left edge: to Full", cx).await;
        self.check(
            "left edge: the client area stands against the left edge of the work area",
            full.client[0] == work[0],
        );
        self.check(
            "left edge: the client area is the column and the sidebar, 184 px more",
            full.client[2] - full.client[0] == width + side,
        );
        self.check(
            "left edge: the client area is inside the work area",
            full.client_inside_work(),
        );
        self.check(
            "left edge: it was shifted to the right, never to the other side of the column",
            full.client[2] > left_column.outer[2],
        );
        self.styles_of_full(&full, &opening, "left edge");
        let left_back = self.go(Mode::Compact, "left edge: to Compact", cx).await;
        self.check(
            "left edge: the column is back to the pixel",
            left_back.outer == left_column.outer,
        );

        // 5. Maximized.
        frame::forget_full_rectangle();
        let full = self.go(Mode::Full, "maximized: to Full", cx).await;
        // SAFETY: shows this process's window maximized, from its UI thread.
        unsafe {
            let _ = ShowWindow(HWND(hwnd as _), SW_MAXIMIZE);
        }
        pause(cx, 400).await;
        self.check("maximized: the window is maximized", read(hwnd).zoomed);
        let back = self.go(Mode::Compact, "maximized: to Compact", cx).await;
        self.check(
            "maximized: the column is not maximized and is back to the pixel",
            !back.zoomed && back.outer == left_back.outer,
        );
        let full_again = self.go(Mode::Full, "maximized: to Full", cx).await;
        self.check("maximized: Full is maximized again", full_again.zoomed);
        // SAFETY: restores this process's window, from its UI thread.
        unsafe {
            let _ = ShowWindow(HWND(hwnd as _), SW_RESTORE);
        }
        pause(cx, 400).await;
        let restored = read(hwnd);
        self.check(
            "maximized: it restores to the rectangle it had before",
            restored.outer == full.outer,
        );
        self.check(
            "maximized: its origin is the user's",
            frame::geometry().full_origin == FullOrigin::User,
        );
        // Leave it as a normal full window, and then the column, for the next steps.
        self.go(Mode::Compact, "maximized: to Compact once more", cx)
            .await;

        self.toggle(cx).await;
        self.memory();
    }

    /// What the page is, as the toggle leaves it.
    fn state(&self, cx: &mut AsyncApp) -> Option<Toggled> {
        self.handle
            .update(cx, |shell, _, _| Toggled {
                mode: shell.mode(),
                carve_page: shell.on_carve_page(),
                element: shell.settings.router().current().element().clone(),
                selection: shell.carve.selection().clone(),
                panel: shell.carve.library,
            })
            .ok()
    }

    /// One press of the toggle, as the header's button makes it, and the time for the window to settle.
    async fn press(&mut self, cx: &mut AsyncApp) {
        self.handle
            .update(cx, |shell, _, cx| shell.toggle_form(cx))
            .ok();
        pause(cx, SETTLE_MS).await;
    }

    async fn go_to(&mut self, path: &str, cx: &mut AsyncApp) {
        if let Ok(route) = loof_settings_model::route::Route::from_path(path) {
            self.handle
                .update(cx, |shell, _, cx| shell.navigate(route, cx))
                .ok();
        }
        pause(cx, 250).await;
    }

    /// The toggle of the header, through the window the way the button calls it: the
    /// page the column shows, the page the next `Expand` gives back, and the history it leaves.
    async fn toggle(&mut self, cx: &mut AsyncApp) {
        use loof_settings_model::carve::{Object, Selection};
        use loof_settings_model::nav::ObjectKind;
        use loof_settings_model::route::{Element, LibraryTab};

        // A window that is Settings on Home to begin with.
        self.go(Mode::Full, "toggle: to Full", cx).await;
        self.go_to("overview", cx).await;
        let target = self
            .handle
            .update(cx, |shell, _, _| shell.carve.reopen_target())
            .ok();
        for (label, path, element) in [
            ("Home", "overview", Element::Overview),
            ("Updates", "updates", Element::Updates),
            ("System", "advanced", Element::Advanced),
        ] {
            self.go_to(path, cx).await;
            let before = self.state(cx);
            self.press(cx).await;
            let column = self.state(cx);
            self.check(
                format!("toggle on {label}: Compact is the column on the last target of Carve"),
                column.as_ref().is_some_and(|column| {
                    column.mode == Mode::Compact
                        && column.carve_page
                        && !column.panel
                        && Some(&column.selection) == target.as_ref()
                }),
            );
            self.press(cx).await;
            let again = self.state(cx);
            self.check(
                format!("toggle on {label}: a second click gives the page back (nothing changed)"),
                again.as_ref().is_some_and(|again| {
                    again.mode == Mode::Full && !again.carve_page && again.element == element
                }) && again == before,
            );
        }

        // The Library: the panel, on the same tab, and the page again.
        self.go_to("library/themes", cx).await;
        let before = self.state(cx);
        self.press(cx).await;
        let column = self.state(cx);
        self.check(
            "toggle on the Library: Compact is the panel, same tab",
            column.as_ref().is_some_and(|column| {
                column.mode == Mode::Compact
                    && column.panel
                    && matches!(
                        column.element,
                        Element::Library {
                            tab: LibraryTab::Themes,
                            ..
                        }
                    )
            }),
        );
        self.press(cx).await;
        let again = self.state(cx);
        self.check(
            "toggle on the Library: a second click gives the Library page back",
            again
                .as_ref()
                .is_some_and(|again| again.mode == Mode::Full && !again.carve_page && !again.panel)
                && again.as_ref().map(|again| &again.element)
                    == before.as_ref().map(|before| &before.element),
        );

        // The page Carve: the column is the same target, and so is the whole window.
        let dock = Selection::new(Object::instance(ObjectKind::Dock, "main-dock"));
        let wanted = dock.clone();
        self.handle
            .update(cx, |shell, window, cx| shell.open_carve(wanted, window, cx))
            .ok();
        pause(cx, 300).await;
        self.press(cx).await;
        let column = self.state(cx);
        self.check(
            "toggle on Carve: Compact is the column on the same target",
            column.as_ref().is_some_and(|column| {
                column.mode == Mode::Compact && column.carve_page && column.selection == dock
            }),
        );
        self.press(cx).await;
        let again = self.state(cx);
        self.check(
            "toggle on Carve: Expand is the page Carve, same target",
            again.as_ref().is_some_and(|again| {
                again.mode == Mode::Full && again.carve_page && again.selection == dock
            }),
        );

        // The user navigates in the column: Expand keeps the page Carve where it is.
        self.go_to("overview", cx).await;
        self.press(cx).await;
        let launcher = Selection::new(Object::Launcher);
        let wanted = launcher.clone();
        self.handle
            .update(cx, |shell, _, cx| {
                shell.carve.select(wanted);
                cx.notify();
            })
            .ok();
        pause(cx, 300).await;
        self.press(cx).await;
        let kept = self.state(cx);
        self.check(
            "toggle: after a step in the column, Expand keeps the page Carve where it is",
            kept.as_ref().is_some_and(|kept| {
                kept.mode == Mode::Full && kept.carve_page && kept.selection == launcher
            }),
        );

        // The panel opened in the column: Expand is the Library page, and Previous leads to Carve.
        self.press(cx).await;
        self.handle
            .update(cx, |shell, _, cx| shell.carve_open_library(cx))
            .ok();
        pause(cx, 300).await;
        self.press(cx).await;
        let library = self.state(cx);
        self.check(
            "toggle: Expand over the panel is the Library page, same tab",
            library.as_ref().is_some_and(|library| {
                library.mode == Mode::Full
                    && !library.carve_page
                    && !library.panel
                    && matches!(library.element, Element::Library { .. })
            }),
        );
        self.handle
            .update(cx, |shell, window, cx| {
                shell.previous(window, cx);
            })
            .ok();
        pause(cx, 300).await;
        let back = self.state(cx);
        self.check(
            "toggle: Previous from that Library page leads back to Carve",
            back.as_ref()
                .is_some_and(|back| back.mode == Mode::Full && back.carve_page),
        );
        // Leaves the window as the steps after it expect: the column.
        self.go(Mode::Compact, "toggle: to Compact", cx).await;
    }

    /// What is saved from one session to the next, through the real screens: the rectangles of the
    /// window as they would be written, read back as the next session reads them, and what it does
    /// of a screen that is gone or that changed its scale.
    fn memory(&mut self) {
        use crate::form_memory::{Saved, Screen};

        let before = frame::geometry();
        let saved = frame::saved_now();
        self.check(
            "memory: both rectangles are on a screen and are saved with it",
            saved.compact.is_some() && saved.full.is_some(),
        );
        // Through the text of the file, as the next session reads it.
        let text = saved.to_json().to_string();
        let reread = serde_json::from_str::<Value>(&text)
            .map(|value| Saved::from_json(&value))
            .unwrap_or_default();
        self.check(
            "memory: the file reads back as it was written",
            reread == saved,
        );

        let screens = frame::current_screens();
        frame::restore_saved(&Saved::default(), &screens);
        frame::restore_saved(&reread, &screens);
        let after = frame::geometry();
        let same = |a: Option<RECT>, b: Option<RECT>| {
            a.map(|r| [r.left, r.top, r.right, r.bottom])
                == b.map(|r| [r.left, r.top, r.right, r.bottom])
        };
        self.check(
            "memory: the next session finds both rectangles, their origin and maximized state",
            same(after.compact_rect, before.compact_rect)
                && same(after.full_rect, before.full_rect)
                && after.full_origin == before.full_origin
                && after.full_maximized == before.full_maximized,
        );

        // The screen is gone: nothing is restored, and nothing is said.
        frame::restore_saved(&reread, &[]);
        let gone = frame::geometry();
        self.check(
            "memory: a screen that is gone forgets its rectangles (defaults)",
            gone.compact_rect.is_none()
                && gone.full_rect.is_none()
                && gone.full_origin == FullOrigin::Default,
        );
        // The screen is there but its scale changed.
        let rescaled: Vec<Screen> = screens
            .iter()
            .map(|screen| Screen {
                dpi: screen.dpi + 24,
                ..*screen
            })
            .collect();
        frame::restore_saved(&reread, &rescaled);
        let rescaled_geometry = frame::geometry();
        self.check(
            "memory: a screen whose scale changed forgets its rectangles",
            rescaled_geometry.compact_rect.is_none() && rescaled_geometry.full_rect.is_none(),
        );
        self.steps.push(json!({
            "label": "memory",
            "saved": saved.to_json(),
            "screens": screens.iter()
                .map(|screen| json!({ "monitor": screen.monitor, "dpi": screen.dpi }))
                .collect::<Vec<_>>(),
        }));
        // The window goes on with what it had.
        frame::restore_saved(&saved, &screens);
    }

    /// The expanded window against the column it comes from.
    fn expanded(&mut self, label: &str, column: &Snapshot, full: &Snapshot, side: i32, scale: f32) {
        let col = column.outer;
        let right_gap = full.client[2] - col[2];
        let bottom_gap = full.client[3] - col[3];
        let top_gap = full.client[1] - col[1];
        let width = full.client[2] - full.client[0];
        let insets = full.insets();
        // The model: `expand_rect` with the frame the window really has.
        let frameless = frame::frameless();
        let expected = frame::expand_rect_hanging(
            to_rect(col),
            to_rect(column.work),
            side,
            frame::full_min().map_or((0, 0), |(width, height)| {
                (
                    (width * scale).round() as i32,
                    (height * scale).round() as i32,
                )
            }),
            insets,
            if frameless { insets.top } else { 0 },
        );
        // With the native bar, the column starts at the top of the work area (the usual case): the
        // title bar is inside its rows and the client area starts under it. Frameless, there is no
        // bar: the client area has the top of the column, to the pixel (the row of border GPUI leaves
        // hangs above it), so what the header holds does not move when the window changes form.
        let title_bar_inside = !frameless && col[1] - insets.top < column.work[1];
        let wanted_top_gap = if title_bar_inside {
            column.work[1] + insets.top - col[1]
        } else {
            0
        };
        self.steps.push(json!({
            "label": format!("{label}: expanded against the column"),
            "column": col,
            "full_outer": full.outer,
            "full_client": full.client,
            "right_gap_px": right_gap,
            "bottom_gap_px": bottom_gap,
            "top_gap_px": top_gap,
            "title_bar_px": insets.top,
            "client_width_px": width,
            "expected_outer": [expected.left, expected.top, expected.right, expected.bottom],
            "visible_frame": full.visible,
        }));
        self.check(
            format!("{label}: the client area has the right edge of the column (gap 0 px)"),
            right_gap == 0,
        );
        self.check(
            format!("{label}: the client area has the bottom of the column (gap 0 px)"),
            bottom_gap == 0,
        );
        self.check(
            format!("{label}: the client area has the top of the column, under the title bar"),
            top_gap == wanted_top_gap,
        );
        self.check(
            format!("{label}: the client area is the column and the sidebar, 184 px more"),
            width == col[2] - col[0] + side,
        );
        self.check(
            format!("{label}: the client area is inside the work area"),
            full.client_inside_work(),
        );
        // The column has no `□` (owner's review): in the whole window the toggle stands one
        // button further from the right edge, at the same height.
        let slot = (frame::CAPTION_BUTTON_WIDTH * scale).round() as i32;
        self.check(
            format!(
                "{label}: the toggle of the header is one button left of where it was in the column"
            ),
            match (column.toggle, full.toggle) {
                (Some(column), Some(full)) => {
                    (full[0] - (column[0] - slot)).abs() <= 1 && full[1] == column[1]
                }
                _ => false,
            },
        );
        self.check(
            format!("{label}: the outer rectangle is the one the model computed"),
            [expected.left, expected.top, expected.right, expected.bottom] == full.outer,
        );
        self.check(
            format!("{label}: the origin of the rectangle is the column"),
            frame::geometry().full_origin == FullOrigin::Column,
        );
        self.check(
            format!("{label}: the window shows nothing outside the work area but its borders"),
            full.visible.is_none_or(|visible| {
                visible[1] >= full.work[1] - if frameless { insets.top } else { 0 }
                    && visible[3] <= full.work[3] + 1
                    && visible[0] >= full.work[0] - 1
                    && visible[2] <= full.work[2] + 1
            }),
        );
    }

    fn styles_of_compact(&mut self, shot: &Snapshot) {
        let has = |bits: u32| shot.style & bits as isize == bits as isize;
        self.check(
            "compact: topmost application window with no caption",
            shot.ex & WS_EX_TOPMOST.0 as isize != 0
                && shot.ex & WS_EX_TOOLWINDOW.0 as isize == 0
                && shot.ex & WS_EX_APPWINDOW.0 as isize != 0
                && !has(WS_CAPTION.0),
        );
    }

    /// The styles of `Full` are those of the window GPUI created, `full_style()`: no hybrid.
    fn styles_of_full(&mut self, shot: &Snapshot, creation: &Snapshot, label: &str) {
        self.check(
            format!("{label}: Full has the styles GPUI gave the window"),
            shot.style & !STATE == creation.style & !STATE
                && shot.ex == creation.ex
                && shot.style & WS_CAPTION.0 as isize == WS_CAPTION.0 as isize
                && shot.style & WS_THICKFRAME.0 as isize != 0
                && shot.ex & WS_EX_TOPMOST.0 as isize == 0
                && shot.ex & WS_EX_APPWINDOW.0 as isize != 0,
        );
    }
}
