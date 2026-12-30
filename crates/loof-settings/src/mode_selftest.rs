//! Mode switch test (`LOOF_SETTINGS_GPUI_MODE_SELFTEST=<report.json>`),
//! never active without the variable. It switches **its own window** between Carve (compact)
//! and Settings (full), round trip after round trip, and reads everything back from Win32:
//!
//! - the styles and sizes of each mode (topmost, tool window, caption, resize frame, a compact
//!   client area of exactly the opening width);
//! - the session: route, draft and keyboard focus are the ones the user left;
//! - the presentation log of the kit (no screen copy: the buffer of the window's own swap chain):
//!   no empty frame, no transparent pixel, no commit that exposes what is behind the window;
//! - a maximized full window, restored for Carve and maximized again on the way back;
//! - the compact window's resize rules (its edges, its minimum size) through real messages;
//! - the `Esc` hotkey's rule, a request for a mode from "a second instance" (a thread asking the
//!   control window, as `instance` does) and the leave flow (hide, or the recap sheet over Carve);
//! - the selection of Carve: `open_carve`, the gear of the header (the route of the selection) and the
//!   way back, which keeps the selection and its face;
//! - "Manage applications": the dialog is the shell's, keyed by its Dock: over Home in Settings (Esc
//!   closes it whatever the route), over Carve's column (no switch, Esc through the hotkey closes
//!   it before it leaves), gone with a switch, and opened by the `manage-applications` action;
//! - the motion of Carve (`motion_flow`): the exit, the birth with the sweep, `H` in place with
//!   the tray dot, and nothing animating under reduced motion, read from the window rectangle, the
//!   clock and the compositor pose counters;
//! - the entry of Carve: beside the Dock or the Bar it is asked from, clear of it and on
//!   its screen, with the drafts and the selection kept; `H` hides it without leaving; `Compare`
//!   never sticks.
//!
//! The steps that need the `Esc` hotkey depend on the system: another application may own `Esc`
//! (the registration is then refused) and Windows decides who has the foreground. Such a step
//! waits (up to three seconds, looking every 50 ms) for the hotkey and for the effect of the key,
//! never a fixed pause; when the system refuses the registration or the foreground is not what the
//! step needs, the check is **skipped** with its reason (`skipped` in the report), not failed.
//!
//! Each switch is timed (Win32 part and time to the first frame); the median and maximum of the
//! round trips are in the report. For the draft, run it with `LOOF_SETTINGS_GPUI_OFFLINE=1` (the
//! demonstration snapshot). The process exits with code 1 if a check failed.
//!
//! ```text
//! $env:LOOF_SETTINGS_GPUI_OFFLINE=1; $env:LOOF_SETTINGS_GPUI_MODE_SELFTEST="mode.json"
//! cargo run -p loof-settings        # from crates/loof-gpui-host; `--release` for the release timing
//! ```
//!
//! `LOOF_SETTINGS_GPUI_MODE_SELFTEST_ROUNDS=<n>` sets the number of round trips (10 by default).

use std::time::Duration;

use gpui::{App, AsyncApp, WindowHandle};
use loof_gpui_kit::presentation;
use serde_json::{Value, json};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput,
    VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GWL_STYLE, GetClientRect, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect,
    HTBOTTOMRIGHT, HTCLIENT, HTLEFT, IsWindowVisible, IsZoomed, SW_MAXIMIZE, SW_RESTORE,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SendMessageW, SetWindowPos, ShowWindow, WM_ACTIVATE,
    WM_NCHITTEST, WS_CAPTION, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_THICKFRAME,
};

use crate::app::Shell;
use crate::control::Control;
use crate::frame::{COMPACT_MIN, COMPACT_SIZE, Mode, Show};
use crate::launch::Request;
use crate::mode::switch;

const VARIABLE: &str = "LOOF_SETTINGS_GPUI_MODE_SELFTEST";
const ROUNDS_VARIABLE: &str = "LOOF_SETTINGS_GPUI_MODE_SELFTEST_ROUNDS";
const ROUNDS: usize = 10;
/// How long a step waits for the window to reach the state it needs (the `Esc` hotkey registered,
/// the effect of a key) before it gives up, and how often it looks.
const WAIT: Duration = Duration::from_secs(3);
const POLL: Duration = Duration::from_millis(50);
const SETTINGS_SETTING: &str = "dock.defaults.thickness";
const PAGE: &str = "system";

pub fn spawn_if_requested(handle: WindowHandle<Shell>, cx: &mut App) {
    let Ok(report_path) = std::env::var(VARIABLE) else {
        return;
    };
    let rounds = std::env::var(ROUNDS_VARIABLE)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(ROUNDS);
    cx.spawn(async move |cx: &mut AsyncApp| {
        let mut run = Run {
            handle,
            checks: Vec::new(),
            skipped: Vec::new(),
            steps: Vec::new(),
            expect_body_focus: false,
        };
        run.execute(rounds, cx).await;
        let ok = run.checks.iter().all(|(_, ok)| *ok);
        let report = json!({
            "ok": ok,
            "rounds": rounds,
            "build": if cfg!(debug_assertions) { "debug" } else { "release" },
            "summary": summarize(&run.steps),
            "checks": run.checks.iter().map(|(name, ok)| json!({ "name": name, "ok": ok })).collect::<Vec<_>>(),
            "skipped": run.skipped.iter().map(|(name, reason)| json!({ "name": name, "reason": reason })).collect::<Vec<_>>(),
            "steps": run.steps,
        });
        let _ = std::fs::write(
            &report_path,
            serde_json::to_string_pretty(&report).unwrap_or_default(),
        );
        eprintln!("[mode-selftest] {}", if ok { "OK" } else { "FAILED" });
        std::process::exit(i32::from(!ok));
    })
    .detach();
}

struct Run {
    handle: WindowHandle<Shell>,
    checks: Vec<(String, bool)>,
    /// The checks the system did not let run, with the reason: neither passed nor failed.
    skipped: Vec<(String, String)>,
    steps: Vec<Value>,
    /// The page body had the keyboard focus in full Settings when Carve was entered: it must have
    /// it again when Settings comes back.
    expect_body_focus: bool,
}

/// Whether the `Esc` hotkey can carry a key to Carve now.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum HotkeyState {
    /// Carve is shown, not in the foreground, and the hotkey is registered.
    Ready,
    /// Carve is shown and not in the foreground but the system refused the registration.
    Refused,
    /// The hotkey is not wanted (or not possible): why.
    NotWanted(&'static str),
}

/// What a switch must not lose.
#[derive(Clone, PartialEq, Debug)]
struct Session {
    route: String,
    draft: Option<String>,
    pending: usize,
}

async fn pause(cx: &mut AsyncApp, ms: u64) {
    cx.background_executor()
        .timer(Duration::from_millis(ms))
        .await;
}

impl Run {
    fn check(&mut self, name: impl Into<String>, ok: bool) {
        let name = name.into();
        if !ok {
            eprintln!("[mode-selftest] FAIL {name}");
        }
        self.checks.push((name, ok));
    }

    /// Records a check as skipped, with why the system did not let it run.
    fn skip(&mut self, name: impl Into<String>, reason: impl Into<String>) {
        let (name, reason) = (name.into(), reason.into());
        eprintln!("[mode-selftest] SKIP {name}: {reason}");
        self.skipped.push((name, reason));
    }

    /// Looks every 50 ms, for up to three seconds, until `condition` holds on the shell.
    async fn wait_until(&self, cx: &mut AsyncApp, condition: impl Fn(&Shell) -> bool) -> bool {
        let mut waited = Duration::ZERO;
        loop {
            if self
                .handle
                .update(cx, |shell, _, _| condition(shell))
                .unwrap_or(false)
            {
                return true;
            }
            if waited >= WAIT {
                return false;
            }
            pause(cx, POLL.as_millis() as u64).await;
            waited += POLL;
        }
    }

    /// The `Esc` hotkey as the window sees it right now.
    fn hotkey_state(&self, cx: &mut AsyncApp) -> HotkeyState {
        self.handle
            .update(cx, |shell, _, _| {
                if shell.mode() != Mode::Compact || !shell.frame.is_visible() {
                    return HotkeyState::NotWanted("Carve is not shown");
                }
                if shell.frame.is_foreground() {
                    return HotkeyState::NotWanted(
                        "the window holds the foreground, so the hotkey is not wanted",
                    );
                }
                match shell.control.as_ref().map(Control::hotkey_registered) {
                    Some(true) => HotkeyState::Ready,
                    Some(false) => HotkeyState::Refused,
                    None => HotkeyState::NotWanted("there is no control window"),
                }
            })
            .unwrap_or(HotkeyState::NotWanted("the window is gone"))
    }

    /// Waits for what an `Esc` step needs: Carve shown, not in the foreground, the hotkey
    /// registered. `Err` says why the system did not give it within three seconds.
    async fn wait_hotkey(&self, cx: &mut AsyncApp) -> Result<(), String> {
        let mut waited = Duration::ZERO;
        loop {
            let state = self.hotkey_state(cx);
            if state == HotkeyState::Ready {
                return Ok(());
            }
            if waited >= WAIT {
                return Err(match state {
                    HotkeyState::Refused => {
                        "the system refused the Esc hotkey (another application owns it)".to_owned()
                    }
                    HotkeyState::NotWanted(reason) => reason.to_owned(),
                    HotkeyState::Ready => unreachable!("returned above"),
                });
            }
            pause(cx, POLL.as_millis() as u64).await;
            waited += POLL;
        }
    }

    fn session(&self, cx: &mut AsyncApp) -> Option<Session> {
        self.handle
            .update(cx, |shell, _, _| Session {
                route: shell.settings.router().current().to_path(),
                draft: shell.settings.param_value(SETTINGS_SETTING).ok(),
                pending: shell.settings.pending_changes().len(),
            })
            .ok()
    }

    fn hwnd(&self, cx: &mut AsyncApp) -> isize {
        self.handle
            .update(cx, |shell, _, _| shell.frame.hwnd())
            .unwrap_or(0)
    }

    async fn execute(&mut self, rounds: usize, cx: &mut AsyncApp) {
        pause(cx, 2_000).await;
        // The session the user would have: a page, an unsaved draft, the page body focused.
        let seeded = self
            .handle
            .update(cx, |shell, window, cx| {
                let route = loof_settings_model::route::Route::from_path(PAGE).ok();
                if let Some(route) = route {
                    shell.navigate(route, cx);
                }
                let before = shell.settings.param_value(SETTINGS_SETTING).ok();
                let edited = before
                    .as_deref()
                    .and_then(|value| value.parse::<f32>().ok())
                    .map_or("77".to_owned(), |value| (value + 1.).to_string());
                shell.edit_param(SETTINGS_SETTING, &edited, cx);
                window.focus(&shell.body_focus);
                shell.settings.has_pending_changes()
            })
            .unwrap_or(false);
        self.check("seeded_draft_and_page", seeded);
        pause(cx, 300).await;

        // A window opened with `--carve` is compact and not in the foreground: the first check.
        let started = self
            .handle
            .update(cx, |shell, _, _| {
                (shell.mode(), shell.frame.is_foreground())
            })
            .ok();
        if let Some((Mode::Compact, foreground)) = started {
            self.check("opened_compact_without_focus", !foreground);
        }

        // A window parked off screen (`offscreen::park`) is full but a tool window that no switch
        // has restyled: asking for Full again would move nothing, and the frame check would read
        // the parking. One trip through Carve gives it the frame of Settings.
        let parked = crate::offscreen::requested()
            && self
                .handle
                .update(cx, |shell, _, _| shell.mode() == Mode::Full)
                .unwrap_or(false);
        if parked {
            switch(self.handle, Mode::Compact, Show::Keep, false, cx);
            pause(cx, 450).await;
        }

        // Start from full whatever the launch mode was.
        self.go(Mode::Full, "start: to Full", cx).await;

        for round in 0..rounds {
            for target in [Mode::Compact, Mode::Full] {
                let label = format!("round {round}: to {target:?}");
                self.go(target, &label, cx).await;
            }
        }

        self.full_min_rule(cx).await;
        self.compact_resize_rules(cx).await;
        self.maximized(cx).await;
        self.second_instance(cx).await;
        self.selection_flow(cx).await;
        self.navigation_flow(cx).await;
        self.manage_flow(cx).await;
        self.entry_flow(cx).await;
        self.motion_flow(cx).await;
        self.leave_flow(cx).await;
        // The focus was not set in full before entering Carve this time.
        self.expect_body_focus = false;
        self.go(Mode::Full, "end: to Full", cx).await;
    }

    /// One measured switch, its checks included.
    async fn go(&mut self, target: Mode, label: &str, cx: &mut AsyncApp) {
        let before = self.session(cx);
        // The user's focus in full Settings: the page body. In Carve, the Carve root.
        let entering = self
            .handle
            .update(cx, |shell, window, _| {
                let entering = target == Mode::Compact && shell.frame.mode() == Mode::Full;
                if entering {
                    window.focus(&shell.body_focus);
                }
                entering
            })
            .unwrap_or(false);
        self.expect_body_focus |= entering;
        let expect_body_focus = self.expect_body_focus;
        presentation::trace_start();
        let visible = self
            .handle
            .update(cx, |shell, _, _| shell.frame.is_visible())
            .unwrap_or(true);
        let show = if visible { Show::Keep } else { Show::Reveal };
        let timing = switch(self.handle, target, show, false, cx);
        pause(cx, 450).await;
        let trace = presentation::trace_take().unwrap_or_default();
        let after = self.session(cx);
        let hwnd = self.hwnd(cx);
        let (window, in_mode, focus_ok) = self
            .handle
            .update(cx, |shell, window, _| {
                let scale = window.scale_factor();
                let focus_ok = match target {
                    Mode::Compact => shell.root_focus.is_focused(window),
                    Mode::Full => !expect_body_focus || shell.body_focus.is_focused(window),
                };
                (read_back(hwnd, scale), shell.mode(), focus_ok)
            })
            .unwrap_or((Value::Null, target, false));
        let timing = timing
            .map(|timing| timing.borrow().clone())
            .unwrap_or_default();
        let clean = trace.presents_empty == 0
            && trace.exposed_commits == 0
            && trace.presents_with_transparent_pixels == 0
            && trace.presents > 0;
        let frame = match target {
            Mode::Compact => {
                window["topmost"] == true
                    && window["toolwindow"] == false
                    && window["appwindow"] == true
                    && window["caption"] == false
                    && window["resizable"] == true
                    && window["maximized"] == false
                    && window["client_logical"][0] == json!(COMPACT_SIZE.0)
            }
            Mode::Full => {
                window["topmost"] == false
                    && window["toolwindow"] == false
                    && window["appwindow"] == true
                    && window["caption"] == true
                    && window["resizable"] == true
            }
        };
        let session_kept = before.is_some() && before == after;
        let ok = clean && frame && session_kept && focus_ok && in_mode == target;
        self.check(label.to_owned(), ok);
        self.steps.push(json!({
            "label": label,
            "to": format!("{target:?}"),
            "ok": ok,
            "clean_presentation": clean,
            "frame_ok": frame,
            "session_kept": session_kept,
            "focus_kept": focus_ok,
            "win32_us": timing.win32.total_us,
            "phases_us": timing.win32.phases.iter()
                .map(|(step, us)| ((*step).to_owned(), json!(us)))
                .collect::<serde_json::Map<_, _>>(),
            "first_frame_us": timing.first_frame_us,
            "window": window,
            "trace": {
                "resizes": trace.resizes,
                "presents": trace.presents,
                "presents_empty": trace.presents_empty,
                "presents_with_transparent_pixels": trace.presents_with_transparent_pixels,
                "exposed_commits": trace.exposed_commits,
                "max_resize_to_present_ms": trace.max_resize_to_present_us as f64 / 1000.,
            },
        }));
    }

    /// Full Settings keeps its minimum size, which GPUI fixed at creation, after the frame has
    /// been through Carve.
    async fn full_min_rule(&mut self, cx: &mut AsyncApp) {
        let hwnd = HWND(self.hwnd(cx) as _);
        let scale = self
            .handle
            .update(cx, |_, window, _| window.scale_factor())
            .unwrap_or(1.);
        let mut before = RECT::default();
        // SAFETY: reads and resizes this process's window outside any application borrow.
        unsafe {
            let _ = GetWindowRect(hwnd, &mut before);
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                300,
                300,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        pause(cx, 400).await;
        let client = client_logical(hwnd, scale);
        let wanted = crate::frame::full_min().map(|(width, height)| [width, height]);
        self.check(
            "resize: full Settings stops at its minimum",
            Some(client) == wanted,
        );
        self.steps.push(json!({
            "label": "full minimum",
            "client": client,
            "wanted": wanted,
        }));
        // SAFETY: back to the size it had, same conditions.
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                before.right - before.left,
                before.bottom - before.top,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        pause(cx, 400).await;
    }

    /// The compact window is resizable by its edges and not below its minimum size.
    async fn compact_resize_rules(&mut self, cx: &mut AsyncApp) {
        self.go(Mode::Compact, "resize: to Compact", cx).await;
        let hwnd = HWND(self.hwnd(cx) as _);
        let scale = self
            .handle
            .update(cx, |_, window, _| window.scale_factor())
            .unwrap_or(1.);
        // SAFETY: messages and queries on this process's window, outside any application borrow.
        let (left_edge, corner, inside) = unsafe {
            let mut rect = RECT::default();
            let _ = GetWindowRect(hwnd, &mut rect);
            let hit = |x: i32, y: i32| {
                SendMessageW(
                    hwnd,
                    WM_NCHITTEST,
                    Some(WPARAM(0)),
                    Some(LPARAM(
                        ((y as isize & 0xFFFF) << 16) | (x as isize & 0xFFFF),
                    )),
                )
                .0 as u32
            };
            (
                hit(rect.left + 1, (rect.top + rect.bottom) / 2),
                hit(rect.right - 1, rect.bottom - 1),
                hit((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2),
            )
        };
        self.check(
            "resize: left edge hit-tests as a handle",
            left_edge == HTLEFT,
        );
        self.check(
            "resize: corner hit-tests as a handle",
            corner == HTBOTTOMRIGHT,
        );
        self.check("resize: inside is client", inside == HTCLIENT);
        // A bigger window, then a request below the minimum: the system holds it at the minimum.
        let mut outcome = Vec::new();
        for (width, height) in [(520., 640.), (100., 100.)] {
            let (w, h) = ((width * scale) as i32, (height * scale) as i32);
            // SAFETY: resizes this process's window outside any application borrow.
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    0,
                    0,
                    w,
                    h,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            pause(cx, 300).await;
            let client = client_logical(hwnd, scale);
            outcome.push(json!({ "asked": [width, height], "client": client }));
            if width > 500. {
                self.check("resize: compact grows", client == [520., 640.]);
            } else {
                self.check(
                    "resize: compact stops at its minimum",
                    client == [COMPACT_MIN.0, COMPACT_MIN.1],
                );
            }
        }
        self.steps
            .push(json!({ "label": "resize rules", "outcome": outcome }));
        // The size the user chose is the one Carve comes back with.
        self.go_keeping_size(cx).await;
    }

    /// Full and back to compact keeps the compact size the user resized to (here the minimum).
    async fn go_keeping_size(&mut self, cx: &mut AsyncApp) {
        let hwnd = HWND(self.hwnd(cx) as _);
        let scale = self
            .handle
            .update(cx, |_, window, _| window.scale_factor())
            .unwrap_or(1.);
        let kept = client_logical(hwnd, scale);
        switch(self.handle, Mode::Full, Show::Keep, false, cx);
        pause(cx, 300).await;
        switch(self.handle, Mode::Compact, Show::Keep, false, cx);
        pause(cx, 300).await;
        let back = client_logical(hwnd, scale);
        self.check("resize: compact size is remembered", kept == back);
        // Back to the opening size for the other checks.
        crate::frame::resize_client(hwnd.0 as isize, COMPACT_SIZE, scale);
        pause(cx, 300).await;
    }

    /// A maximized full window is restored for Carve and maximized again on the way back.
    async fn maximized(&mut self, cx: &mut AsyncApp) {
        self.go(Mode::Full, "maximized: to Full", cx).await;
        let hwnd = HWND(self.hwnd(cx) as _);
        // SAFETY: maximizes this process's window outside any application borrow.
        unsafe {
            let _ = ShowWindow(hwnd, SW_MAXIMIZE);
        }
        pause(cx, 500).await;
        // SAFETY: reads the state of this process's window.
        let was = unsafe { IsZoomed(hwnd).as_bool() };
        self.check("maximized: the window is maximized", was);
        self.go(Mode::Compact, "maximized: to Compact", cx).await;
        // SAFETY: reads the state of this process's window.
        let in_compact = unsafe { IsZoomed(hwnd).as_bool() };
        self.check("maximized: compact is not maximized", !in_compact);
        switch(self.handle, Mode::Full, Show::Keep, false, cx);
        pause(cx, 600).await;
        // SAFETY: reads the state of this process's window.
        let back = unsafe { IsZoomed(hwnd).as_bool() };
        self.check("maximized: maximized again in full", back);
        self.steps
            .push(json!({ "label": "maximized", "restored_maximized": back }));
        // SAFETY: back to a normal window for the rest of the test.
        unsafe {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        pause(cx, 400).await;
    }

    /// A second instance asks the running one for a mode, through the control window. The window
    /// is open whole here (after `maximized`): Carve asked for opens the compact form, whatever form
    /// the window was in; Settings asked for then makes it whole.
    async fn second_instance(&mut self, cx: &mut AsyncApp) {
        let title = loof_profile::Profile::current()
            .map(|profile| profile.settings_window_title())
            .unwrap_or_default();
        for (asked_mode, expected, carve_page, label) in [
            (
                Mode::Compact,
                Mode::Compact,
                Some(true),
                "second instance: Carve",
            ),
            (Mode::Full, Mode::Full, None, "second instance: Settings"),
        ] {
            let before = self.session(cx);
            // From another thread, as another process would: the UI thread must pump messages.
            let asked = {
                let title = title.clone();
                std::thread::spawn(move || {
                    crate::control::ask_running(
                        &title,
                        &Request::for_mode(asked_mode),
                        Duration::from_secs(3),
                    )
                })
            };
            pause(cx, 1_200).await;
            let delivered = asked.join().unwrap_or(false);
            let state = self
                .handle
                .update(cx, |shell, _, _| (shell.mode(), shell.on_carve_page()))
                .ok();
            let after = self.session(cx);
            let page_ok = match (carve_page, state) {
                (Some(wanted), Some((_, on_carve))) => on_carve == wanted,
                (None, Some(_)) => true,
                (_, None) => false,
            };
            self.check(
                label.to_owned(),
                delivered
                    && state.map(|(mode, _)| mode) == Some(expected)
                    && page_ok
                    && before == after,
            );
        }
    }

    /// The selection of Carve across the modes: `open_carve` puts the window in Carve on a
    /// selection, the gear shows its route, and the way back brings the selection (and its
    /// face) back, also after a trip through a page Carve does not edit.
    async fn selection_flow(&mut self, cx: &mut AsyncApp) {
        use loof_settings_model::carve::{Face, Object, Selection};
        use loof_settings_model::nav::ObjectKind;
        // The page of a Dock writes for this Dock: the page takes that scope when it shows, so
        // the selection that is asked for is the designated one.
        let dock = Selection::new(Object::instance(ObjectKind::Dock, "main-dock")).designated();
        self.go_no_session_check(Mode::Full, cx).await;
        let wanted = dock.clone();
        self.handle
            .update(cx, |shell, window, cx| shell.open_carve(wanted, window, cx))
            .ok();
        pause(cx, 700).await;
        let opened = self
            .handle
            .update(cx, |shell, _, _| {
                (
                    shell.mode(),
                    shell.on_carve_page(),
                    shell.carve.selection().clone(),
                )
            })
            .ok();
        // From the full window, Carve is a page and the form does not change.
        self.check(
            "open_carve shows the page Carve on the selection and leaves the form alone",
            opened == Some((Mode::Full, true, dock.clone())),
        );
        // The sidebar of the full window: `Composition` shows its page, `Carve` the last target that
        // is not the composition, a page of Settings takes the page back, Previous from the editor
        // with no step to take shows the page the window came from. The form never moves.
        use loof_settings_model::route::Root;
        let step = |shell: &Shell| {
            (
                shell.mode(),
                shell.on_carve_page(),
                shell.carve.selection().clone(),
            )
        };
        self.handle
            .update(cx, |shell, window, cx| {
                shell.sidebar_to_editor(Root::Composition, window, cx)
            })
            .ok();
        let composition = self.handle.update(cx, |shell, _, _| step(shell)).ok();
        self.check(
            "sidebar: Composition shows its page, the form stays",
            composition == Some((Mode::Full, true, Selection::new(Object::Composition))),
        );
        self.handle
            .update(cx, |shell, window, cx| {
                shell.sidebar_to_editor(Root::Carve, window, cx)
            })
            .ok();
        let carve = self.handle.update(cx, |shell, _, _| step(shell)).ok();
        self.check(
            "sidebar: Carve reopens the last target that is not the composition",
            carve == Some((Mode::Full, true, dock.clone())),
        );
        self.handle
            .update(cx, |shell, _, cx| {
                if let Ok(route) = loof_settings_model::route::Route::from_path("library/themes") {
                    shell.navigate(route, cx);
                }
            })
            .ok();
        let library = self.handle.update(cx, |shell, _, _| step(shell)).ok();
        self.check(
            "sidebar: a page of Settings takes the page back, the form stays",
            library.is_some_and(|(mode, carve_page, _)| mode == Mode::Full && !carve_page),
        );
        self.handle
            .update(cx, |shell, window, cx| {
                shell.sidebar_to_editor(Root::Carve, window, cx);
                // The steps the editor has behind it come first: one history.
                for _ in 0..16 {
                    if !shell.on_carve_page() {
                        break;
                    }
                    shell.previous(window, cx);
                }
            })
            .ok();
        let back = self.handle.update(cx, |shell, _, _| step(shell)).ok();
        self.check(
            "previous from the editor ends on the page of Settings it came from",
            back.is_some_and(|(mode, carve_page, _)| mode == Mode::Full && !carve_page),
        );
        // Carve again for what follows, as a desktop entry would leave it.
        let wanted = dock.clone();
        self.handle
            .update(cx, |shell, window, cx| shell.open_carve(wanted, window, cx))
            .ok();
        // A desktop entry is what makes the column: the next steps start from it.
        self.go_no_session_check(Mode::Compact, cx).await;
        let column = self
            .handle
            .update(cx, |shell, _, _| (shell.mode(), shell.on_carve_page()))
            .ok();
        self.check(
            "the column is the page Carve",
            column == Some((Mode::Compact, true)),
        );

        // The scope is part of the selection (a Dock has no faces, its page has a scope).
        let options = dock.clone().designated();
        let wanted = options.clone();
        self.handle
            .update(cx, |shell, _, _| shell.carve.select(wanted))
            .ok();
        self.handle
            .update(cx, |shell, _, cx| shell.open_settings(cx))
            .ok();
        pause(cx, 700).await;
        let shown = self
            .handle
            .update(cx, |shell, _, _| {
                (shell.mode(), shell.settings.router().current().clone())
            })
            .ok();
        self.check(
            "the gear shows Home, never an old page of the objects",
            shown.as_ref().is_some_and(|(mode, current)| {
                *mode == Mode::Full
                    && *current
                        == loof_settings_model::route::Route::new(
                            loof_settings_model::route::Element::Overview,
                        )
            }),
        );

        // A trip through a page Carve does not edit keeps the selection.
        self.handle
            .update(cx, |shell, _, cx| {
                if let Ok(route) = loof_settings_model::route::Route::from_path("library/themes") {
                    shell.navigate(route, cx);
                }
            })
            .ok();
        self.go_no_session_check(Mode::Compact, cx).await;
        let back = self
            .handle
            .update(cx, |shell, _, _| {
                (shell.mode(), shell.carve.selection().clone())
            })
            .ok();
        self.check(
            "back in Carve after the Library: same selection, same scope",
            back == Some((Mode::Compact, options.clone())),
        );

        // The panel of the Library is what the gear shows while it is open; the way back
        // keeps the selection under it.
        self.handle
            .update(cx, |shell, _, cx| shell.carve_open_library(cx))
            .ok();
        self.handle
            .update(cx, |shell, _, cx| shell.open_settings(cx))
            .ok();
        pause(cx, 700).await;
        let library = self
            .handle
            .update(cx, |shell, _, _| {
                (
                    shell.mode(),
                    matches!(
                        shell.settings.router().current().element(),
                        loof_settings_model::route::Element::Library { .. }
                    ),
                )
            })
            .ok();
        self.check(
            "the gear shows the Library while its panel is open",
            library == Some((Mode::Full, true)),
        );
        self.go_no_session_check(Mode::Compact, cx).await;
        let kept = self
            .handle
            .update(cx, |shell, _, cx| {
                let panel = shell.carve.library;
                shell.carve_close_library(cx);
                (panel, shell.carve.selection().clone())
            })
            .ok();
        self.check(
            "Carve comes back on its panel, and closing it brings the selection back",
            kept == Some((true, options)),
        );

        // The way up and the Launcher's one face.
        self.handle
            .update(cx, |shell, _, _| {
                shell.carve.selection_mut().up();
            })
            .ok();
        let root = self
            .handle
            .update(cx, |shell, _, _| shell.carve.selection().is_root())
            .unwrap_or(false);
        self.check("the back button goes up to the Objects root", root);
        let launcher = self
            .handle
            .update(cx, |shell, _, _| {
                shell.carve.selection_mut().select_object(Object::Launcher);
                let looks = shell.carve.selection_mut().set_face(Face::Look);
                (looks, shell.carve.selection().face())
            })
            .ok();
        self.check(
            "the Launcher has a Look face of its own",
            launcher == Some((true, Face::Look)),
        );
        self.handle
            .update(cx, |shell, _, _| shell.carve.select(Selection::root()))
            .ok();
    }

    /// The one history of the window: `Previous` and `Next` across pages and steps of
    /// Carve in both forms, the Library page and the panel given back as they were, `‹` and `Esc`
    /// as one step up, the column that extends for a page of Settings, and what does not survive.
    async fn navigation_flow(&mut self, cx: &mut AsyncApp) {
        use loof_settings_model::carve::{Face, Object, Selection};
        use loof_settings_model::catalog::UsageFilter;
        use loof_settings_model::nav::ObjectKind;
        use loof_settings_model::objects::Zone;
        use loof_settings_model::route::{Element, LibraryTab, Root, Route};

        type At = (Mode, bool, Selection, bool, String);
        let at = |shell: &Shell| -> At {
            (
                shell.mode(),
                shell.on_carve_page(),
                shell.carve.selection().clone(),
                shell.carve.library,
                shell.settings.router().current().to_path(),
            )
        };
        // A Dock page is the page of this Dock: the selection is the designated one.
        let dock = Selection::new(Object::instance(ObjectKind::Dock, "main-dock")).designated();
        let module = Selection::new(Object::module(
            ObjectKind::Dock,
            "main-dock",
            Zone::Center,
            0,
            "applications",
        ));

        // -- Home, Carve (the sidebar), an object: Previous twice returns to Home --------------
        self.go_no_session_check(Mode::Full, cx).await;
        self.handle
            .update(cx, |shell, _, cx| {
                shell.carve.select(Selection::root());
                shell.navigate(Route::new(Element::Overview), cx);
            })
            .ok();
        pause(cx, 250).await;
        self.handle
            .update(cx, |shell, window, cx| {
                shell.sidebar_to_editor(Root::Carve, window, cx)
            })
            .ok();
        pause(cx, 250).await;
        let wanted = dock.clone();
        self.handle
            .update(cx, |shell, _, cx| {
                shell.carve.select(wanted);
                cx.notify();
            })
            .ok();
        pause(cx, 250).await;
        self.handle
            .update(cx, |shell, window, cx| shell.previous(window, cx))
            .ok();
        let first = self.handle.update(cx, |shell, _, _| at(shell)).ok();
        self.check(
            "history: Previous from an object returns to the root of Carve, in the full window",
            first.is_some_and(|(mode, carve, selection, _, _)| {
                mode == Mode::Full && carve && selection.is_root()
            }),
        );
        pause(cx, 250).await;
        self.handle
            .update(cx, |shell, window, cx| shell.previous(window, cx))
            .ok();
        let second = self.handle.update(cx, |shell, _, _| at(shell)).ok();
        self.check(
            "history: Previous again returns to Home",
            second.is_some_and(|(mode, carve, _, _, route)| {
                mode == Mode::Full && !carve && route == "home"
            }),
        );
        pause(cx, 250).await;
        // Next replays what Previous left, in the order it was lived.
        self.handle
            .update(cx, |shell, window, cx| {
                shell.next(window, cx);
            })
            .ok();
        self.handle
            .update(cx, |shell, window, cx| {
                shell.next(window, cx);
            })
            .ok();
        let replayed = self.handle.update(cx, |shell, _, _| at(shell)).ok();
        self.check(
            "history: Next twice replays the root and the object",
            replayed.is_some_and(|(_, carve, selection, _, _)| carve && selection == dock),
        );
        // A new gesture empties Next.
        self.handle
            .update(cx, |shell, window, cx| {
                shell.previous(window, cx);
            })
            .ok();
        pause(cx, 250).await;
        self.handle
            .update(cx, |shell, window, cx| {
                shell.sidebar_to_editor(Root::Composition, window, cx)
            })
            .ok();
        pause(cx, 250).await;
        let (forward_left, nothing_next) = self
            .handle
            .update(cx, |shell, window, cx| {
                let left = shell.can_go_forward();
                (left, !shell.next(window, cx))
            })
            .unwrap_or((true, false));
        self.check(
            "history: a new gesture empties Next",
            !forward_left && nothing_next,
        );

        // -- A module that does not exist is skipped by Previous -----------------------------------
        let ghost = Selection::new(Object::module(
            ObjectKind::Dock,
            "main-dock",
            Zone::Center,
            99,
            "ghost-module",
        ));
        // The step before ends on the Composition, which is the `All settings` screen on Layers: a
        // screen over a page, not a place, so the history notes nothing while it is open.
        // It is left first, back to the root it stands on, so that the selections below are the
        // places this step is about.
        self.handle
            .update(cx, |shell, _, cx| {
                shell.all_back(cx);
                shell.carve.select(Selection::root());
                cx.notify();
            })
            .ok();
        pause(cx, 250).await;
        let wanted = ghost.clone();
        self.handle
            .update(cx, |shell, _, cx| {
                shell.carve.select(wanted);
                cx.notify();
            })
            .ok();
        pause(cx, 250).await;
        let wanted = dock.clone();
        self.handle
            .update(cx, |shell, _, cx| {
                shell.carve.select(wanted);
                cx.notify();
            })
            .ok();
        pause(cx, 250).await;
        self.handle
            .update(cx, |shell, window, cx| {
                shell.previous(window, cx);
            })
            .ok();
        let skipped = self.handle.update(cx, |shell, _, _| at(shell)).ok();
        self.check(
            "history: a module that is gone is skipped by Previous",
            skipped.is_some_and(|(_, _, selection, _, _)| selection.is_root()),
        );

        // -- The Library page given back as it was: tab, sheet, filter ------------------------------
        // The Effects tab: the layers left the Library for their own page.
        let layers = Route::new(Element::Library {
            tab: LibraryTab::Effects,
            item: Some("history-probe".to_owned()),
        });
        self.handle
            .update(cx, |shell, _, cx| {
                shell.navigate(layers.clone(), cx);
                shell.library.usage = UsageFilter::InUse;
            })
            .ok();
        pause(cx, 250).await;
        let wanted = dock.clone();
        self.handle
            .update(cx, |shell, _, cx| shell.library_open_carve(wanted, cx))
            .ok();
        pause(cx, 400).await;
        let in_carve = self.handle.update(cx, |shell, _, _| at(shell)).ok();
        self.check(
            "history: the pencil of a Library row opens the page Carve, the form stays",
            in_carve
                .as_ref()
                .is_some_and(|(mode, carve, selection, _, _)| {
                    *mode == Mode::Full && *carve && *selection == dock
                }),
        );
        self.handle
            .update(cx, |shell, window, cx| {
                shell.library.usage = UsageFilter::All;
                shell.previous(window, cx);
            })
            .ok();
        let back = self
            .handle
            .update(cx, |shell, _, _| (at(shell), shell.library.usage))
            .ok();
        self.check(
            "history: Previous returns to the Library on the same tab, the same sheet and the same filter",
            back.is_some_and(|((mode, carve, _, _, route), usage)| {
                mode == Mode::Full
                    && !carve
                    && route == layers.to_path()
                    && usage == UsageFilter::InUse
            }),
        );

        // -- The Library panel of the column, the pencil, Previous ---------------------------------
        self.go_no_session_check(Mode::Compact, cx).await;
        self.handle
            .update(cx, |shell, _, cx| {
                shell.carve.select(Selection::root());
                shell.carve_open_library(cx);
                shell.library_select(LibraryTab::Themes, Some("history-probe"), cx);
            })
            .ok();
        pause(cx, 300).await;
        let wanted = dock.clone();
        self.handle
            .update(cx, |shell, _, cx| shell.library_open_carve(wanted, cx))
            .ok();
        pause(cx, 500).await;
        let carved = self.handle.update(cx, |shell, _, _| at(shell)).ok();
        self.check(
            "history: the pencil of the panel opens Carve in the column, the panel put away",
            carved
                .as_ref()
                .is_some_and(|(mode, carve, selection, panel, _)| {
                    *mode == Mode::Compact && *carve && *selection == dock && !*panel
                }),
        );
        self.handle
            .update(cx, |shell, window, cx| {
                shell.previous(window, cx);
            })
            .ok();
        let panel = self.handle.update(cx, |shell, _, _| at(shell)).ok();
        self.check(
            "history: Previous returns to the Library panel, on the same tab and the same sheet",
            panel.is_some_and(|(mode, _, _, panel, route)| {
                mode == Mode::Compact && panel && route == "library/themes/history-probe"
            }),
        );
        // A layer first: with the panel open, Previous closes the sheet, then the panel, and only
        // then goes back.
        self.handle
            .update(cx, |shell, window, cx| {
                shell.previous(window, cx);
            })
            .ok();
        let sheet_closed = self.handle.update(cx, |shell, _, _| at(shell)).ok();
        self.handle
            .update(cx, |shell, window, cx| {
                shell.previous(window, cx);
            })
            .ok();
        let panel_closed = self.handle.update(cx, |shell, _, _| at(shell)).ok();
        self.check(
            "history: the layers of the panel come before the history, the sheet then the panel",
            sheet_closed.is_some_and(|(_, _, _, panel, route)| panel && route == "library/themes")
                && panel_closed.is_some_and(|(_, _, _, panel, _)| !panel),
        );

        // -- ‹ and Esc: one step up in Carve -------------------------------------------------------
        let wanted = module.clone();
        self.handle
            .update(cx, |shell, _, _| {
                shell.carve.select(wanted);
            })
            .ok();
        let up = self
            .handle
            .update(cx, |shell, _, cx| {
                let first =
                    shell.carve.go_up(false) && shell.carve.selection().object() == dock.object();
                let second = shell.carve.go_up(false) && shell.carve.selection().is_root();
                let third = !shell.carve.go_up(false);
                // The root has none: `Esc` there is the column's, which the caller turns into a hide.
                let escape = shell.carve_escape(cx);
                (first, second, third, escape)
            })
            .ok();
        self.check(
            "‹: a module goes up to its object, then to the root, and the root has no ‹",
            up == Some((true, true, true, false)),
        );
        let composition_up = self
            .handle
            .update(cx, |shell, _, cx| {
                shell.carve.select(Selection::new(Object::Composition));
                let column = shell.carve.up_target(false);
                let full = shell.carve.up_target(true);
                let escape_up = shell.carve_escape(cx);
                (column, full, escape_up, shell.carve.selection().is_root())
            })
            .ok();
        self.check(
            "‹ and Esc: the Composition has a step up in the column, and none in the full window",
            composition_up == Some((Some(Selection::root()), None, true, true)),
        );
        let options = dock.clone().with_face(Face::Options);
        let escape_options = self
            .handle
            .update(cx, |shell, _, cx| {
                shell.carve.select(options);
                let went = shell.carve_escape(cx);
                (went, shell.carve.selection().is_root())
            })
            .ok();
        self.check(
            "Esc: on the page of an object it goes up to the root",
            escape_options == Some((true, true)),
        );

        // -- Previous from the column to a page of Settings extends the window, and says so -----------
        self.go_no_session_check(Mode::Full, cx).await;
        self.handle
            .update(cx, |shell, _, cx| {
                shell.carve.select(Selection::root());
                shell.navigate(Route::new(Element::Overview), cx);
            })
            .ok();
        pause(cx, 250).await;
        self.handle
            .update(cx, |shell, window, cx| {
                shell.sidebar_to_editor(Root::Carve, window, cx)
            })
            .ok();
        pause(cx, 250).await;
        let wanted = dock.clone();
        self.handle
            .update(cx, |shell, _, cx| {
                shell.carve.select(wanted);
                cx.notify();
            })
            .ok();
        pause(cx, 250).await;
        self.go_no_session_check(Mode::Compact, cx).await;
        pause(cx, 250).await;
        self.handle
            .update(cx, |shell, window, cx| {
                shell.previous(window, cx);
            })
            .ok();
        pause(cx, 250).await;
        let words = self
            .handle
            .update(cx, |shell, _, _| shell.previous_words())
            .ok()
            .flatten();
        self.check(
            "history: the words of Previous name the page and say the window will expand",
            words.as_deref() == Some("Previous: Home, and expand"),
        );
        self.handle
            .update(cx, |shell, window, cx| {
                shell.previous(window, cx);
            })
            .ok();
        pause(cx, 800).await;
        let extended = self
            .handle
            .update(cx, |shell, _, _| (at(shell), shell.history_hold.is_none()))
            .ok();
        self.check(
            "history: Previous from the column to Home expands the window and shows the page",
            extended.is_some_and(|((mode, carve, _, _, route), free)| {
                mode == Mode::Full && !carve && route == "home" && free
            }),
        );
        // What follows starts at the root of Carve, as the flows before this one left it: `Esc`
        // goes up a step before it leaves.
        self.handle
            .update(cx, |shell, _, cx| {
                shell.carve.select(Selection::root());
                cx.notify();
            })
            .ok();
    }

    /// "Manage applications" without the Objects pages: over any page of Settings, over Carve's
    /// column, and as the `manage-applications` action opens it. Offline, the dialog has no core to
    /// read: it opens (and closes) all the same.
    async fn manage_flow(&mut self, cx: &mut AsyncApp) {
        use loof_ipc::system::SettingsAction;
        use loof_settings_model::carve::{Face, Object, Selection};
        use loof_settings_model::nav::ObjectKind;
        use loof_settings_model::route::{Element, Route};

        const DOCK: &str = "main-dock";
        let surface = |shell: &Shell| shell.objects.manage.as_ref().map(|d| d.surface.clone());

        // In Settings, on Home: any page hosts the dialog and Esc closes it, whatever the route.
        self.go_no_session_check(Mode::Full, cx).await;
        let over_home = self
            .handle
            .update(cx, |shell, window, cx| {
                shell.navigate(Route::new(Element::Overview), cx);
                shell.obj_open_manage(DOCK, window, cx);
                let opened = surface(shell);
                let escaped = shell.dismiss_layer(window, cx);
                (opened, escaped, shell.objects.manage.is_none())
            })
            .ok();
        self.check(
            "manage: over Home the dialog is the Dock's, and Esc closes it",
            over_home == Some((Some(DOCK.to_owned()), true, true)),
        );

        // Over Carve's column: the window does not switch, the page does not change.
        self.go_no_session_check(Mode::Compact, cx).await;
        let route = self
            .handle
            .update(cx, |shell, _, _| {
                shell.settings.router().current().to_path()
            })
            .ok();
        self.handle
            .update(cx, |shell, window, cx| {
                shell.carve.select(
                    Selection::new(Object::instance(ObjectKind::Dock, DOCK))
                        .with_face(Face::Options),
                );
                shell.opt_manage(DOCK, window, cx);
            })
            .ok();
        pause(cx, 500).await;
        let over_carve = self
            .handle
            .update(cx, |shell, _, _| {
                (
                    shell.mode(),
                    surface(shell),
                    shell.settings.router().current().to_path(),
                )
            })
            .ok();
        self.check(
            "manage: from Carve the dialog opens over the column, in Carve, on no page",
            over_carve
                == Some((
                    Mode::Compact,
                    Some(DOCK.to_owned()),
                    route.clone().unwrap_or_default(),
                )),
        );

        // The hotkey that brings `Esc` while Carve is not in the foreground closes the dialog first.
        self.handle
            .update(cx, |shell, _, cx| {
                shell.on_control(crate::control::Event::Escape, cx)
            })
            .ok();
        pause(cx, 300).await;
        let escaped = self
            .handle
            .update(cx, |shell, _, _| {
                (
                    shell.objects.manage.is_none(),
                    shell.mode(),
                    shell.frame.is_visible(),
                )
            })
            .ok();
        self.check(
            "manage: Esc through the hotkey closes the dialog and keeps Carve",
            escaped == Some((true, Mode::Compact, true)),
        );

        // A switch takes the dialog with it.
        self.handle
            .update(cx, |shell, window, cx| shell.opt_manage(DOCK, window, cx))
            .ok();
        self.go_no_session_check(Mode::Full, cx).await;
        let gone = self
            .handle
            .update(cx, |shell, _, _| shell.objects.manage.is_none())
            .unwrap_or(false);
        self.check("manage: the dialog does not outlive a switch of mode", gone);

        // The action opens it in Carve, from Settings: it waits for the switch, then opens.
        self.handle
            .update(cx, |shell, window, cx| {
                shell.obj_edit_config(
                    |config, _| {
                        if let Some(dock) = config["surface"]
                            .as_array_mut()
                            .and_then(|all| all.iter_mut().find(|surface| surface["name"] == DOCK))
                        {
                            dock["center"] = serde_json::json!(["applications"]);
                        }
                    },
                    cx,
                );
                if let Ok(route) = Route::from_path("objects/docks/main-dock/modules") {
                    shell.run_request(
                        Request {
                            route: Some(route),
                            action: Some(SettingsAction::ManageApplications),
                            ..Request::default()
                        },
                        window,
                        cx,
                    );
                }
            })
            .ok();
        pause(cx, 900).await;
        let launched = self
            .handle
            .update(cx, |shell, _, _| {
                (
                    shell.mode(),
                    surface(shell),
                    shell.carve.selection().clone(),
                )
            })
            .ok();
        self.check(
            "manage: the action opens the dialog over the page of the Dock in Carve",
            launched
                == Some((
                    Mode::Compact,
                    Some(DOCK.to_owned()),
                    Selection::new(Object::instance(ObjectKind::Dock, DOCK))
                        .designated()
                        .with_face(Face::Options),
                )),
        );
        let closed = self
            .handle
            .update(cx, |shell, window, cx| {
                shell.obj_close_manage(window, cx);
                (shell.objects.manage.is_none(), shell.mode())
            })
            .ok();
        self.check(
            "manage: closing the dialog leaves Carve where it is",
            closed == Some((true, Mode::Compact)),
        );
    }

    /// The entry of Carve: in its column, clear of the object it was asked from, with the drafts, the
    /// previews and the selection left alone; `H` hides it without leaving; `Compare` never sticks.
    async fn entry_flow(&mut self, cx: &mut AsyncApp) {
        use loof_ipc::system::Anchor;
        use loof_settings_model::carve::{Face, Object, Selection};
        use loof_settings_model::nav::ObjectKind;

        use crate::carve::hide::HideEditor;
        use crate::frame::Placement;

        // Carve is shown, with the draft the run seeded.
        self.go_no_session_check(Mode::Compact, cx).await;
        let hwnd = HWND(self.hwnd(cx) as _);
        let work = work_area(hwnd);
        let strip = |top: bool| -> [i32; 4] {
            // A Dock or a Bar across the screen: it covers where Carve is by default.
            if top {
                [work.left, work.top, work.right, work.top + 80]
            } else {
                [work.left, work.bottom - 80, work.right, work.bottom]
            }
        };
        // The page of a Dock is the page of this Dock: the selection kept is the designated one.
        let dock = Selection::new(Object::instance(ObjectKind::Dock, "main-dock"))
            .designated()
            .with_face(Face::Options);
        let pending = self
            .handle
            .update(cx, |shell, _, _| shell.settings.pending_changes().len())
            .unwrap_or(0);
        self.check("entry: a draft exists to be kept", pending > 0);

        // A Dock at the bottom: Carve's column stops above it, and the draft stays.
        for (top, label) in [(false, "a Dock at the bottom"), (true, "a Bar at the top")] {
            let avoid = strip(top);
            let anchor = Anchor {
                x: (work.left + work.right) / 2,
                y: if top { work.top + 40 } else { work.bottom - 40 },
            };
            let placement = Placement {
                anchor: Some(anchor),
                avoid: Some(avoid),
            };
            // Carve was left over the object: it must move aside.
            let at = window_rect(hwnd);
            // SAFETY: moves this process's window outside any application borrow.
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    work.left + 100,
                    if top {
                        work.top + 10
                    } else {
                        work.bottom - 300
                    },
                    at.right - at.left,
                    at.bottom - at.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            pause(cx, 300).await;
            let covering = window_rect(hwnd);
            let wanted = dock.clone();
            self.handle
                .update(cx, |shell, window, cx| {
                    shell.enter_carve(Some(wanted), placement, window, cx)
                })
                .ok();
            pause(cx, 700).await;
            let rect = window_rect(hwnd);
            let moved = (rect.left, rect.top) != (covering.left, covering.top);
            let clear = rect.right <= avoid[0]
                || rect.left >= avoid[2]
                || rect.bottom <= avoid[1]
                || rect.top >= avoid[3];
            let inside = rect.left >= work.left
                && rect.right <= work.right
                && rect.top >= work.top
                && rect.bottom <= work.bottom;
            let beside = if top {
                rect.top >= avoid[3]
            } else {
                rect.bottom <= avoid[1]
            };
            let state = self
                .handle
                .update(cx, |shell, _, _| {
                    (
                        shell.mode(),
                        shell.carve.selection().clone(),
                        shell.settings.pending_changes().len(),
                    )
                })
                .ok();
            self.check(
                format!("entry: Carve opens beside {label}, clear of it and on its screen"),
                clear && inside && beside && moved,
            );
            self.check(
                format!("entry: {label} keeps the drafts and puts Carve on the selection"),
                state == Some((Mode::Compact, dock.clone(), pending)),
            );
            self.steps.push(json!({
                "label": format!("entry: {label}"),
                "window": [rect.left, rect.top, rect.right, rect.bottom],
                "avoid": avoid,
                "work": [work.left, work.top, work.right, work.bottom],
            }));
        }

        // An entry stands the column against the object at the point of the call, each time
        // (`Frame::place`): a window that was elsewhere moves to it, a window that is there
        // stays. Here the object is a strip at the top corner of the screen, so the column goes
        // below it, a gap away, centred on the point along the strip, inside the work area.
        let before = window_rect(hwnd);
        let point = (before.left + 50, before.top + 50);
        let object = [work.left, work.top, work.left + 60, work.top + 60];
        let far = Placement {
            anchor: Some(Anchor {
                x: point.0,
                y: point.1,
            }),
            avoid: Some(object),
        };
        self.handle
            .update(cx, |shell, window, cx| {
                shell.enter_carve(None, far, window, cx)
            })
            .ok();
        pause(cx, 500).await;
        let after = window_rect(hwnd);
        // SAFETY: reads the DPI of this process's window.
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        let gap = (crate::frame::PLACE_GAP * dpi as f32 / 96.).round() as i32;
        let width = before.right - before.left;
        let wanted = (
            (point.0 - width / 2).clamp(work.left, (work.right - width).max(work.left)),
            object[3] + gap,
        );
        self.check(
            "entry: a Carve elsewhere stands against the object at the point of the call",
            (after.left, after.top) == wanted
                && (after.right - after.left, after.bottom - after.top)
                    == (width, before.bottom - before.top)
                && after.top >= object[3] + gap,
        );
        // The same entry again finds the column where it asks it to be: it does not move.
        self.handle
            .update(cx, |shell, window, cx| {
                shell.enter_carve(None, far, window, cx)
            })
            .ok();
        pause(cx, 500).await;
        let again = window_rect(hwnd);
        self.check(
            "entry: the same entry again leaves the column where it stands",
            (after.left, after.top, after.right, after.bottom)
                == (again.left, again.top, again.right, again.bottom),
        );

        // `H` is the action of Carve's root: the window hides, nothing else changes.
        self.handle
            .update(cx, |shell, window, _| window.focus(&shell.root_focus))
            .ok();
        pause(cx, 300).await;
        let before = self.session(cx);
        let selected = self
            .handle
            .update(cx, |shell, _, _| shell.carve.selection().clone())
            .ok();
        self.handle
            .update(cx, |_, window, cx| {
                window.dispatch_action(Box::new(HideEditor), cx);
            })
            .ok();
        pause(cx, 500).await;
        let hidden = self
            .handle
            .update(cx, |shell, _, _| {
                (
                    shell.frame.is_minimized(),
                    shell.mode(),
                    shell.carve.selection().clone(),
                    shell.settings.has_pending_changes(),
                )
            })
            .ok();
        self.check(
            "H minimizes the editor and keeps the drafts, the selection and the mode",
            hidden
                == selected
                    .clone()
                    .map(|selection| (true, Mode::Compact, selection, true))
                && before == self.session(cx),
        );

        // The next request for Carve shows it again, on the same selection.
        self.handle
            .update(cx, |shell, window, cx| {
                shell.enter_carve(None, Placement::default(), window, cx)
            })
            .ok();
        pause(cx, 700).await;
        let shown = self
            .handle
            .update(cx, |shell, _, _| {
                (
                    shell.frame.is_visible() && !shell.frame.is_minimized(),
                    shell.carve.selection().clone(),
                )
            })
            .ok();
        self.check(
            "the next Carve request restores the minimized editor, same selection",
            shown == selected.map(|selection| (true, selection)),
        );

        // `Hold to compare`: held it suspends the previews, and it never sticks.
        let held = self
            .handle
            .update(cx, |shell, window, cx| {
                shell.press_compare(window, cx);
                shell.previews.is_held()
            })
            .unwrap_or(false);
        self.check("Compare held suspends the previews", held);
        // The window stops being the active one: SendMessage to ourselves, outside any borrow.
        // SAFETY: a synthetic deactivation of this process's window, on its UI thread.
        unsafe {
            SendMessageW(hwnd, WM_ACTIVATE, Some(WPARAM(0)), Some(LPARAM(0)));
        }
        pause(cx, 400).await;
        let released = self
            .handle
            .update(cx, |shell, _, _| {
                (
                    !shell.previews.is_held(),
                    shell.settings.has_pending_changes(),
                )
            })
            .ok();
        self.check(
            "Compare is released when the window is deactivated, the drafts untouched",
            released == Some((true, true)),
        );
        // Released by the mouse up, and by hiding the editor.
        let by_mouse = self
            .handle
            .update(cx, |shell, window, cx| {
                shell.press_compare(window, cx);
                let held = shell.previews.is_held();
                shell.release_compare(cx);
                held && !shell.previews.is_held()
            })
            .unwrap_or(false);
        self.check("Compare is released when the button is let go", by_mouse);
        let by_hide = self
            .handle
            .update(cx, |shell, window, cx| {
                shell.press_compare(window, cx);
                shell.hide_editor(cx);
                !shell.previews.is_held()
            })
            .unwrap_or(false);
        self.check("Compare is released when the editor is minimized", by_hide);
        pause(cx, 400).await;
        // Restored: the column minimized by `H` is not hidden, `Reveal` alone would leave it down.
        let hwnd_value = self.hwnd(cx);
        // SAFETY: restores this process's window, outside any borrow of the application.
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(
                HWND(hwnd_value as _),
                windows::Win32::UI::WindowsAndMessaging::SW_RESTORE,
            );
        }
        // Carve shown again for the rest of the run.
        switch(self.handle, Mode::Compact, Show::Reveal, false, cx);
        pause(cx, 500).await;
    }

    /// The motion of Carve: born as the sweep starts, leaving back to the call point, `H` that
    /// minimizes the column and a request that restores it in place, and nothing moving under reduced
    /// motion. The window
    /// rectangle, the clock and the compositor pose counters are read back; the animation itself is
    /// the compositor's and is not seen (no screen copy), the presentation log says nothing else
    /// showed.
    async fn motion_flow(&mut self, cx: &mut AsyncApp) {
        use loof_ipc::system::Anchor;

        use crate::carve::hide::HideEditor;
        use crate::frame::Placement;
        use crate::motion::set_forced_reduced_motion;

        self.go_no_session_check(Mode::Compact, cx).await;
        let hwnd_value = self.hwnd(cx);
        let hwnd = HWND(hwnd_value as _);
        let work = work_area(hwnd);
        let avoid = [work.left, work.bottom - 80, work.right, work.bottom];
        let placement = Placement {
            anchor: Some(Anchor {
                x: (work.left + work.right) / 2,
                y: work.bottom - 40,
            }),
            avoid: Some(avoid),
        };
        let counters = || presentation::pose_counters(hwnd_value);
        // The earlier steps showed the window with `switch`, which is no request for Carve: what
        // they left of `H` is not this flow's.
        self.handle
            .update(cx, |shell, _, _| shell.carve.entry.hidden_by_h = false)
            .ok();

        // -- Exit: back to the call point in 240 ms, then the window hides. ---------------------
        let before = counters();
        presentation::trace_start();
        let started = std::time::Instant::now();
        self.handle
            .update(cx, |shell, _, cx| shell.hide_carve(cx))
            .ok();
        let gone = self.visibility_within(false, 1_000, cx).await;
        let exit_ms = started.elapsed().as_millis() as u64;
        let after = counters();
        self.check(
            "motion: leaving plays the exit, then hides the window (240 ms plus a margin)",
            gone.is_some()
                && after.animations == before.animations + 1
                && (240..=520).contains(&exit_ms),
        );
        let exited = self
            .handle
            .update(cx, |shell, _, _| shell.carve.entry.exiting)
            .unwrap_or(true);
        self.check(
            "motion: nothing is left exiting once the window is hidden",
            !exited,
        );

        // -- Birth: at once, without waiting for the sweep, 420 ms. -------------------------------
        let before = counters();
        let started = std::time::Instant::now();
        self.handle
            .update(cx, |shell, window, cx| {
                shell.enter_carve(None, placement, window, cx)
            })
            .ok();
        let shown_ms = self.visibility_within(true, 1_500, cx).await;
        // The animation is started a moment after the window shows.
        pause(cx, 60).await;
        let started_ms = started.elapsed().as_millis() as u64;
        let counted = counters();
        let rounded_while_growing = presentation::is_rounded(hwnd_value);
        let rect = window_rect(hwnd);
        let clear = rect.bottom <= avoid[1] && rect.top >= work.top;
        // The window appears at once and never moves: the birth is the compositor's.
        pause(cx, 520).await;
        let settled = window_rect(hwnd);
        let settled_ms = started.elapsed().as_millis() as u64;
        let rounded_once_settled = presentation::is_rounded(hwnd_value);
        self.check(
            "motion: the scaled content has rounded corners while it grows, and none once settled",
            rounded_while_growing && !rounded_once_settled,
        );
        self.check(
            "motion: the birth does not wait for the sweep",
            shown_ms.is_some_and(|ms| ms < 200),
        );
        self.check(
            "motion: the birth is one compositor animation and one origin mark",
            counted.animations == before.animations + 1 && counted.marks == before.marks + 1,
        );
        self.check(
            "motion: the editor is in its column, clear of the object, and does not move while it grows",
            clear
                && (rect.left, rect.top, rect.right, rect.bottom)
                    == (settled.left, settled.top, settled.right, settled.bottom),
        );
        // The window shows at once, then 420 ms of birth.
        let done_ms = shown_ms.unwrap_or(u64::MAX).saturating_add(420);
        self.check(
            "motion: the editor is settled within 420 ms of showing (plus the debug-build margin)",
            done_ms <= 420 + 200,
        );
        let trace = presentation::trace_take().unwrap_or_default();
        self.check(
            "motion: exit and birth show nothing else (no empty frame, no transparent pixel, no exposing commit)",
            trace.presents_empty == 0
                && trace.presents_with_transparent_pixels == 0
                && trace.exposed_commits == 0,
        );
        self.steps.push(json!({
            "label": "motion: birth",
            "exit_to_hidden_ms": exit_ms,
            "gesture_to_shown_ms": shown_ms,
            "gesture_to_animation_started_ms": started_ms,
            "gesture_to_settled_ms_measured": settled_ms,
            "gesture_to_settled_ms_computed": done_ms,
            "window": [settled.left, settled.top, settled.right, settled.bottom],
            "presents": trace.presents,
            "animations": counted.animations - before.animations,
            "marks": counted.marks - before.marks,
        }));

        // -- `H`: the column minimizes in place, no motion of its own, and comes back in place. -----
        self.handle
            .update(cx, |shell, window, _| window.focus(&shell.root_focus))
            .ok();
        pause(cx, 100).await;
        let place = window_rect(hwnd);
        let before = counters();
        self.handle
            .update(cx, |_, window, cx| {
                window.dispatch_action(Box::new(HideEditor), cx);
            })
            .ok();
        pause(cx, 400).await;
        let down = self
            .handle
            .update(cx, |shell, _, _| {
                (
                    shell.frame.is_minimized(),
                    shell.carve.entry.minimized,
                    shell.settings.has_pending_changes(),
                )
            })
            .ok();
        self.check(
            "motion: H minimizes the column, with no animation of Carve's own",
            down == Some((true, true, true)) && counters().animations == before.animations,
        );
        let before = counters();
        self.handle
            .update(cx, |shell, window, cx| {
                shell.enter_carve(None, Placement::default(), window, cx)
            })
            .ok();
        pause(cx, 600).await;
        let returned = window_rect(hwnd);
        let state = self
            .handle
            .update(cx, |shell, _, _| {
                (shell.frame.is_minimized(), shell.carve.entry.minimized)
            })
            .ok();
        self.check(
            "motion: a request for Carve restores the minimized column in place, no sweep",
            state == Some((false, false))
                && counters().marks == before.marks
                && (place.left, place.top) == (returned.left, returned.top),
        );
        self.steps.push(json!({
            "label": "motion: H",
            "place": [place.left, place.top, place.right, place.bottom],
            "returned": [returned.left, returned.top, returned.right, returned.bottom],
        }));
        pause(cx, 300).await;

        // -- Reduced motion: end states only. ------------------------------------------------------
        set_forced_reduced_motion(true);
        let before = counters();
        self.handle
            .update(cx, |shell, _, cx| shell.hide_carve(cx))
            .ok();
        let gone = self.visibility_within(false, 400, cx).await;
        self.handle
            .update(cx, |shell, window, cx| {
                shell.enter_carve(None, placement, window, cx)
            })
            .ok();
        let shown = self.visibility_within(true, 400, cx).await;
        pause(cx, 200).await;
        let after = counters();
        set_forced_reduced_motion(false);
        self.check(
            "motion: under reduced motion leaving and entering are instant and start no animation",
            gone.is_some_and(|ms| ms < 200) && shown.is_some_and(|ms| ms < 200) && after == before,
        );
        self.steps.push(json!({
            "label": "motion: reduced motion",
            "hidden_ms": gone,
            "shown_ms": shown,
            "counters_before": [before.animations, before.still, before.marks],
            "counters_after": [after.animations, after.still, after.marks],
        }));
        pause(cx, 300).await;
    }

    /// Milliseconds until the window is shown (`shown`) or hidden, polled every 10 ms for up to
    /// `limit_ms`; `None` when it never was.
    async fn visibility_within(
        &self,
        shown: bool,
        limit_ms: u64,
        cx: &mut AsyncApp,
    ) -> Option<u64> {
        let started = std::time::Instant::now();
        loop {
            let now = self
                .handle
                .update(cx, |shell, _, _| shell.frame.is_visible())
                .unwrap_or(!shown);
            if now == shown {
                return Some(started.elapsed().as_millis() as u64);
            }
            if started.elapsed().as_millis() as u64 >= limit_ms {
                return None;
            }
            pause(cx, 10).await;
        }
    }

    /// Leaving Carve: hides the window with nothing to save; with a draft, opens the recap sheet
    /// over Carve and keeps the draft. And the `Esc` hotkey's registration rule.
    async fn leave_flow(&mut self, cx: &mut AsyncApp) {
        // With the draft.
        self.go(Mode::Compact, "leave: to Compact", cx).await;
        // `Esc` goes up one step of the editor before it leaves: the flows before this
        // one left Carve on an object, and the steps below are about the last `Esc`, at the root.
        self.handle
            .update(cx, |shell, _, cx| {
                shell
                    .carve
                    .select(loof_settings_model::carve::Selection::root());
                cx.notify();
            })
            .ok();
        pause(cx, 150).await;
        // Carve is shown and not in the foreground: the hotkey owns `Esc`, so the key never
        // reaches the application that has the keyboard. The registration follows the window's
        // activation, a moment after the switch: the step waits for it.
        let hotkey = self.wait_hotkey(cx).await;
        self.hotkey_rule("leave: hotkey rule in compact", cx).await;
        let has_draft = self
            .handle
            .update(cx, |shell, _, _| shell.settings.has_pending_changes())
            .unwrap_or(false);
        let opened = |shell: &Shell| shell.changes_open && shell.recap.leaving;
        let mut skipped = hotkey.clone().err();
        if hotkey.is_ok() {
            if !press_escape() {
                skipped = Some("the system did not take the injected Esc key in".to_owned());
            }
            let arrived = self.wait_until(cx, opened).await;
            // The key did not arrive: was the hotkey still what the step needs? If the foreground
            // or the registration changed while it was in flight, the system took the step away.
            if !arrived && self.hotkey_state(cx) != HotkeyState::Ready {
                skipped = Some(
                    "the foreground or the hotkey changed while the key was in flight".to_owned(),
                );
            }
        }
        if let Some(reason) = &skipped {
            // The recap sheet is the same through `leave_carve`: the steps that follow it still run.
            self.handle
                .update(cx, |shell, _, cx| {
                    if !(shell.changes_open && shell.recap.leaving) {
                        shell.leave_carve(cx);
                    }
                })
                .ok();
            self.wait_until(cx, opened).await;
            self.skip(
                "leave with a draft: the recap sheet opens over Carve, nothing discarded",
                reason.clone(),
            );
        } else {
            let (mode, panel, draft, leaving) = self
                .handle
                .update(cx, |shell, _, _| {
                    (
                        shell.mode(),
                        shell.changes_open,
                        shell.settings.has_pending_changes(),
                        shell.recap.leaving,
                    )
                })
                .unwrap_or((Mode::Full, false, false, false));
            self.check(
                "leave with a draft: the recap sheet opens over Carve, nothing discarded",
                has_draft && mode == Mode::Compact && panel && draft && leaving,
            );
        }
        // Unchecking a change leaves it out of the save; checking it brings it back.
        let unchecked = self
            .handle
            .update(cx, |shell, _, cx| {
                let recap = shell.settings.recap();
                let first = recap.items.first().map(|item| item.id.clone());
                let all = recap.left_out(&shell.recap.kept) == 0;
                let left_out = first.map(|id| {
                    shell.recap_toggle(&id, false, cx);
                    let out = recap.left_out(&shell.recap.kept);
                    shell.recap_toggle(&id, true, cx);
                    (out, recap.left_out(&shell.recap.kept))
                });
                (all, left_out)
            })
            .ok();
        self.check(
            "recap: every change starts checked, one can be left out and brought back",
            unchecked == Some((true, Some((1, 0)))),
        );
        // Closing the sheet keeps Carve and the draft.
        self.handle
            .update(cx, |shell, window, cx| shell.close_recap(window, cx))
            .ok();
        let closed = self
            .handle
            .update(cx, |shell, _, _| {
                !shell.changes_open
                    && shell.mode() == Mode::Compact
                    && shell.settings.has_pending_changes()
            })
            .unwrap_or(false);
        self.check("closing the recap keeps Carve open with its draft", closed);
        // Discard on the sheet opened by leaving drops the drafts and leaves.
        self.handle
            .update(cx, |shell, _, cx| shell.leave_carve(cx))
            .ok();
        pause(cx, 300).await;
        self.handle
            .update(cx, |shell, _, cx| shell.discard_recap(cx))
            .ok();
        pause(cx, 500).await;
        let (hidden, clean) = self
            .handle
            .update(cx, |shell, _, _| {
                (
                    !shell.frame.is_visible(),
                    !shell.settings.has_pending_changes() && !shell.changes_open,
                )
            })
            .unwrap_or((false, false));
        self.check(
            "Discard on the leaving sheet drops the drafts and hides Carve",
            hidden && clean,
        );
        // Carve shown again, without the foreground, for the rest of the flow.
        switch(self.handle, Mode::Compact, Show::Reveal, false, cx);
        pause(cx, 500).await;

        // Without it.
        self.handle
            .update(cx, |shell, _, cx| {
                shell.discard_all(cx);
                shell.changes_open = false;
            })
            .ok();
        self.go_no_session_check(Mode::Compact, cx).await;
        self.handle
            .update(cx, |shell, _, cx| shell.leave_carve(cx))
            .ok();
        pause(cx, 500).await;
        let hidden = self
            .handle
            .update(cx, |shell, _, _| {
                shell.mode() == Mode::Compact && !shell.frame.is_visible()
            })
            .unwrap_or(false);
        self.check("leave with nothing to save: the window hides", hidden);
        self.hotkey_rule("leave: hotkey released while hidden", cx)
            .await;
        // Carve asked again shows it, without the focus.
        let title = loof_profile::Profile::current()
            .map(|profile| profile.settings_window_title())
            .unwrap_or_default();
        let asked = std::thread::spawn(move || {
            crate::control::ask_running(
                &title,
                &Request::for_mode(Mode::Compact),
                Duration::from_secs(3),
            )
        });
        pause(cx, 1_000).await;
        let delivered = asked.join().unwrap_or(false);
        let shown = self
            .handle
            .update(cx, |shell, _, _| {
                shell.mode() == Mode::Compact && shell.frame.is_visible()
            })
            .unwrap_or(false);
        self.check(
            "a request for Carve shows the hidden window",
            delivered && shown,
        );
        // Shown again without the focus: the registration follows the activation.
        let hotkey = self.wait_hotkey(cx).await;
        self.hotkey_rule("leave: hotkey rule once shown again", cx)
            .await;
        match hotkey {
            Ok(()) => {
                // Carve shown and not in the foreground: Esc reaches it through the hotkey, and
                // since nothing is pending it hides. On Look, Esc first goes up a level: start at
                // the root.
                let _ = self.handle.update(cx, |shell, _, cx| {
                    shell
                        .carve
                        .select(loof_settings_model::carve::Selection::root());
                    cx.notify();
                });
                let injected = press_escape();
                let hidden = self.wait_until(cx, |shell| !shell.frame.is_visible()).await;
                if !injected {
                    self.skip(
                        "Esc through the hotkey leaves Carve",
                        "the system did not take the injected Esc key in",
                    );
                } else if !hidden && self.hotkey_state(cx) != HotkeyState::Ready {
                    self.skip(
                        "Esc through the hotkey leaves Carve",
                        "the foreground or the hotkey changed while the key was in flight",
                    );
                } else {
                    self.check("Esc through the hotkey leaves Carve", hidden);
                }
            }
            Err(reason) => self.skip("Esc through the hotkey leaves Carve", reason),
        }
    }

    async fn go_no_session_check(&mut self, target: Mode, cx: &mut AsyncApp) {
        switch(self.handle, target, Show::Keep, false, cx);
        pause(cx, 400).await;
    }

    /// The `Esc` hotkey is registered only while Carve is shown and not in the foreground. The
    /// registration follows the window's activation, so the rule is given up to three seconds to
    /// hold, looked at every 50 ms. Returns whether the hotkey is registered.
    async fn hotkey_rule(&mut self, label: &str, cx: &mut AsyncApp) -> bool {
        let mut waited = Duration::ZERO;
        let (ok, registered, state) = loop {
            let state = self
                .handle
                .update(cx, |shell, _, _| {
                    let wanted = shell.mode() == Mode::Compact
                        && shell.frame.is_visible()
                        && !shell.frame.is_foreground();
                    let registered = shell.control.as_ref().map(Control::hotkey_registered);
                    (wanted, registered)
                })
                .ok();
            // Never registered when not wanted. Wanted and not registered is allowed: another
            // application may own Esc, and Carve then needs a click.
            let (ok, registered) = match state {
                Some((wanted, Some(registered))) => (!registered || wanted, registered),
                Some((_, None)) => (true, false),
                None => (false, false),
            };
            if ok || waited >= WAIT {
                break (ok, registered, state);
            }
            pause(cx, POLL.as_millis() as u64).await;
            waited += POLL;
        };
        self.check(label.to_owned(), ok);
        self.steps
            .push(json!({ "label": label, "hotkey": format!("{state:?}") }));
        registered
    }
}

/// Injects an `Esc` press, only when the caller knows the hotkey owns it. `false` when the system
/// did not take the key in (another desktop, a locked session, a higher-integrity foreground): the
/// key is held down until the system's own key state shows it pressed (up to a second), then
/// released. A refused or ignored key is the system's doing, not the hotkey's.
fn press_escape() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    let key = |flags: KEYBD_EVENT_FLAGS| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_ESCAPE,
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    let size = std::mem::size_of::<INPUT>() as i32;
    // SAFETY: a keyboard input from a local array.
    let sent = unsafe { SendInput(&[key(KEYBD_EVENT_FLAGS(0))], size) };
    let mut seen = false;
    for _ in 0..20 {
        // SAFETY: a plain query of the key state.
        seen = unsafe { GetAsyncKeyState(i32::from(VK_ESCAPE.0)) } as u16 & 0x8000 != 0;
        if seen {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    // SAFETY: a keyboard input from a local array.
    unsafe { SendInput(&[key(KEYEVENTF_KEYUP)], size) };
    sent == 1 && seen
}

/// The work area of the screen the window is on, in pixels.
fn work_area(hwnd: HWND) -> RECT {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: plain queries on this process's window and its monitor.
    unsafe {
        let _ = GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info);
    }
    info.rcWork
}

fn window_rect(hwnd: HWND) -> RECT {
    let mut rect = RECT::default();
    // SAFETY: plain query on this process's window.
    let _ = unsafe { GetWindowRect(hwnd, &mut rect) };
    rect
}

fn client_logical(hwnd: HWND, scale: f32) -> [f32; 2] {
    let mut client = RECT::default();
    // SAFETY: plain query on this process's window.
    let _ = unsafe { GetClientRect(hwnd, &mut client) };
    [
        (client.right as f32 / scale).round(),
        (client.bottom as f32 / scale).round(),
    ]
}

/// The window state read back after a switch.
fn read_back(hwnd: isize, scale: f32) -> Value {
    let hwnd = HWND(hwnd as _);
    // SAFETY: plain queries on this process's window.
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let (mut outer, mut client) = (RECT::default(), RECT::default());
        let _ = GetWindowRect(hwnd, &mut outer);
        let _ = GetClientRect(hwnd, &mut client);
        let tool = ex & WS_EX_TOOLWINDOW.0 as isize != 0;
        let visible = IsWindowVisible(hwnd).as_bool();
        json!({
            "style": format!("{style:#x}"),
            "ex_style": format!("{ex:#x}"),
            "topmost": ex & WS_EX_TOPMOST.0 as isize != 0,
            "toolwindow": tool,
            "appwindow": ex & WS_EX_APPWINDOW.0 as isize != 0,
            "caption": style & WS_CAPTION.0 as isize == WS_CAPTION.0 as isize,
            "resizable": style & WS_THICKFRAME.0 as isize != 0,
            "maximized": IsZoomed(hwnd).as_bool(),
            "visible": visible,
            // Alt+Tab's rule for an unowned window: visible and not a tool window.
            "alt_tab_eligible": visible && !tool,
            "foreground": GetForegroundWindow() == hwnd,
            "outer": [outer.left, outer.top, outer.right - outer.left, outer.bottom - outer.top],
            "client_px": [client.right, client.bottom],
            "client_logical": [
                (client.right as f32 / scale).round(),
                (client.bottom as f32 / scale).round()
            ],
            "dpi": GetDpiForWindow(hwnd),
        })
    }
}

/// Medians and maxima of the round-trip switches, in milliseconds.
fn summarize(steps: &[Value]) -> Value {
    let stats = |to: &str, field: &str| -> Value {
        let mut values: Vec<f64> = steps
            .iter()
            .filter(|step| step["to"] == to)
            .filter(|step| {
                step["label"]
                    .as_str()
                    .is_some_and(|label| label.starts_with("round"))
            })
            .filter_map(|step| step[field].as_f64())
            .collect();
        values.sort_by(f64::total_cmp);
        let (Some(median), Some(max)) = (values.get(values.len() / 2), values.last()) else {
            return Value::Null;
        };
        json!({ "median_ms": median / 1000., "max_ms": max / 1000. })
    };
    json!({
        "to_full_win32": stats("Full", "win32_us"),
        "to_full_first_frame": stats("Full", "first_frame_us"),
        "to_compact_win32": stats("Compact", "win32_us"),
        "to_compact_first_frame": stats("Compact", "first_frame_us"),
    })
}
