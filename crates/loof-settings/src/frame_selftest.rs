//! Frame test (`LOOF_SETTINGS_GPUI_FRAME_SELFTEST=<report.json>`), never active
//! without the variable. Full Settings has no native title bar: gloof draws one header and tells the
//! system what each part of it is (`frame::header_hit`, rectangles published by the render,
//! `caption`). The question: does the window keep everything Windows gives a window with a title bar
//! (Snap, `Win+←`, the maximize animation, the shadow, the rounded corners), and does the header answer
//! for what it draws?
//!
//! It runs on the **real screen** (the window is shown, not parked: the monitor's work area is
//! needed) and measures **its own window** with Win32 calls, criterion by criterion:
//!
//! - the styles Snap needs, the non-client area really gone;
//! - `WM_NCHITTEST` sent with screen points: `Go to…`, the toggle and `Pick` are the client's
//!   (`HTCLIENT`), a blank of the header moves the window (`HTCAPTION`), the three buttons are where
//!   they are drawn (`HTMINBUTTON`, `HTMAXBUTTON`, `HTCLOSE`, from the rectangles the render
//!   published, never from constants), each edge and corner, the top rows over a button are the button;
//! - a `WM_NCMOUSEMOVE` over a button reaches GPUI (it lights the button);
//! - the double click of the header and the three buttons (the mouse messages the system would send,
//!   as messages: the buttons are pressed and released through the window procedure);
//! - the maximized window: the client area inside the work area, no resize edge at the screen top;
//! - the DWM corner preference and the visible frame bounds;
//! - Compact ⇄ Full round trips: clean frames, the same Full client size, Compact without frame, the
//!   header hit-tests right after each return, and **the toggle at the same place on the screen**
//!   in both forms (the distance of its right edge to the window's, and its screen position).
//!
//! No input is injected (no `SendInput`, no `keybd_event`): `Win+←`, the real drag to an edge, the
//! hover of the maximize button (the Snap Layouts flyout) and the look of the shadow are the owner's,
//! and the report says `not verifiable` for them.
//!
//! Each criterion is `ok`, `failed` or `not verifiable`, with what was measured. The process exits with
//! code 1 if one failed.
//!
//! ```text
//! $env:LOOF_PROFILE="n537-frame"; $env:LOOF_SETTINGS_GPUI_OFFLINE=1
//! $env:LOOF_SETTINGS_GPUI_FRAME_SELFTEST="frame.json"
//! ```

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::{App, AsyncApp, WindowHandle};
use loof_gpui_kit::presentation;
use loof_settings_model::carve::Selection;
use serde_json::{Value, json};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_EXTENDED_FRAME_BOUNDS, DWMWA_WINDOW_CORNER_PREFERENCE, DwmGetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GWL_STYLE, GetClientRect, GetWindowLongPtrW, GetWindowRect, HTBOTTOM,
    HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTCLOSE, HTLEFT, HTMAXBUTTON, HTMINBUTTON,
    HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, IsIconic, IsZoomed, SW_MAXIMIZE, SW_RESTORE,
    SWP_NOACTIVATE, SWP_NOZORDER, SendMessageW, SetWindowPos, ShowWindow, WM_NCHITTEST,
    WM_NCLBUTTONDBLCLK, WM_NCLBUTTONDOWN, WM_NCLBUTTONUP, WM_NCMOUSEMOVE, WS_CAPTION,
    WS_EX_APPWINDOW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_SYSMENU,
    WS_THICKFRAME,
};

use crate::app::Shell;
use crate::frame::{self, Bounds4, COMPACT_SIZE, HeaderHits, Mode, Show};
use crate::mode::switch;

const VARIABLE: &str = "LOOF_SETTINGS_GPUI_FRAME_SELFTEST";
const ROUND_TRIPS: usize = 6;
const OK: &str = "ok";
const FAILED: &str = "failed";
const UNVERIFIABLE: &str = "not verifiable";

pub fn spawn_if_requested(handle: WindowHandle<Shell>, cx: &mut App) {
    let Ok(report_path) = std::env::var(VARIABLE) else {
        return;
    };
    cx.spawn(async move |cx: &mut AsyncApp| {
        let started = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_millis() as u64);
        pause(cx, 2_500).await;
        let mut run = Run {
            handle,
            criteria: Vec::new(),
        };
        run.execute(cx).await;
        let failed: Vec<&str> = run
            .criteria
            .iter()
            .filter(|criterion| criterion["status"] == FAILED)
            .filter_map(|criterion| criterion["name"].as_str())
            .collect();
        let report = json!({
            "ok": failed.is_empty(),
            "started_unix_ms": started,
            "failed": failed,
            "frameless": frame::frameless(),
            "build": if cfg!(debug_assertions) { "debug" } else { "release" },
            "criteria": run.criteria,
            "for_the_owner": [
                "Win+Left / Win+Right / Win+Up / Win+Down on the focused window (Snap by keyboard)",
                "drag the header to a screen edge or corner (Snap by mouse), and to the top (maximize)",
                "hover the maximize button: the Snap Layouts flyout of Windows 11",
                "double click the header with the real mouse; click each of the three buttons",
                "the shadow and the rounded corners, maximized and not (looked at by eye)",
                "a second monitor at another scale, and a taskbar set to auto-hide",
            ],
        });
        let _ = std::fs::write(
            &report_path,
            serde_json::to_string_pretty(&report).unwrap_or_default(),
        );
        eprintln!(
            "[frame-selftest] {}",
            if failed.is_empty() { "OK" } else { "FAILED" }
        );
        std::process::exit(i32::from(!failed.is_empty()));
    })
    .detach();
}

async fn pause(cx: &mut AsyncApp, ms: u64) {
    cx.background_executor()
        .timer(Duration::from_millis(ms))
        .await;
}

struct Run {
    handle: WindowHandle<Shell>,
    criteria: Vec<Value>,
}

/// The window's geometry now, in physical pixels of the virtual desktop.
#[derive(Clone, Copy, Debug)]
struct Geometry {
    window: RECT,
    /// The client area, in screen coordinates.
    client: RECT,
    work: RECT,
    scale: f32,
}

fn rect_json(rect: RECT) -> Value {
    json!([rect.left, rect.top, rect.right, rect.bottom])
}

fn make_lparam(x: i32, y: i32) -> LPARAM {
    LPARAM(((y as i16 as u16 as isize) << 16) | (x as i16 as u16 as isize))
}

fn code_name(code: u32) -> String {
    let name = match code {
        HTCLIENT => "HTCLIENT",
        HTCAPTION => "HTCAPTION",
        HTMINBUTTON => "HTMINBUTTON",
        HTMAXBUTTON => "HTMAXBUTTON",
        HTCLOSE => "HTCLOSE",
        HTLEFT => "HTLEFT",
        HTRIGHT => "HTRIGHT",
        HTTOP => "HTTOP",
        HTBOTTOM => "HTBOTTOM",
        HTTOPLEFT => "HTTOPLEFT",
        HTTOPRIGHT => "HTTOPRIGHT",
        HTBOTTOMLEFT => "HTBOTTOMLEFT",
        HTBOTTOMRIGHT => "HTBOTTOMRIGHT",
        _ => return format!("{code}"),
    };
    name.to_owned()
}

fn hit(hwnd: HWND, point: (i32, i32)) -> u32 {
    // SAFETY: a message to this process's window, from its UI thread, outside any borrow of the
    // application.
    unsafe {
        SendMessageW(
            hwnd,
            WM_NCHITTEST,
            Some(WPARAM(0)),
            Some(make_lparam(point.0, point.1)),
        )
    }
    .0 as i32 as u32
}

fn geometry(hwnd: HWND, scale: f32) -> Geometry {
    let (mut window, mut client_size, mut origin) =
        (RECT::default(), RECT::default(), POINT::default());
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: plain queries on this process's window and its monitor.
    unsafe {
        let _ = GetWindowRect(hwnd, &mut window);
        let _ = GetClientRect(hwnd, &mut client_size);
        let _ = ClientToScreen(hwnd, &mut origin);
        let _ = GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info);
    }
    Geometry {
        window,
        client: RECT {
            left: origin.x,
            top: origin.y,
            right: origin.x + client_size.right,
            bottom: origin.y + client_size.bottom,
        },
        work: info.rcWork,
        scale,
    }
}

impl Geometry {
    /// A point of the published rectangle `bounds` (logical, from the client's corner), in screen
    /// pixels: its middle, or the point `fx`, `fy` of it.
    fn at(&self, bounds: Bounds4, fx: f32, fy: f32) -> (i32, i32) {
        let x = bounds[0] + (bounds[2] - bounds[0]) * fx;
        let y = bounds[1] + (bounds[3] - bounds[1]) * fy;
        (
            self.client.left + (x * self.scale).round() as i32,
            self.client.top + (y * self.scale).round() as i32,
        )
    }

    fn middle(&self, bounds: Bounds4) -> (i32, i32) {
        self.at(bounds, 0.5, 0.5)
    }

    /// The client area is inside the work area of the screen.
    fn client_in_work_area(&self) -> bool {
        self.client.left >= self.work.left
            && self.client.top >= self.work.top
            && self.client.right <= self.work.right
            && self.client.bottom <= self.work.bottom
    }
}

/// What the render published, read once the frame is drawn.
struct Header {
    hits: HeaderHits,
}

impl Header {
    fn caption(&self) -> Option<Bounds4> {
        self.hits.caption
    }

    fn button(&self, index: usize) -> Option<Bounds4> {
        self.hits.buttons[index]
    }

    /// The controls of the line of the header, left to right (the search, `Select on desktop`,
    /// the size). The controls of the title under the line (`‹`, `▾`, `⋯`) are not on it.
    fn controls(&self) -> Vec<Bounds4> {
        let mut controls: Vec<Bounds4> = self
            .hits
            .controls
            .iter()
            .filter(|control| {
                self.caption()
                    .is_none_or(|caption| control[1] >= caption[1] && control[3] <= caption[3])
            })
            .copied()
            .collect();
        controls.sort_by(|a, b| a[0].total_cmp(&b[0]));
        controls
    }

    fn toggle(&self) -> Option<Bounds4> {
        self.controls().last().copied()
    }

    /// A point of the header that is neither a control nor a button: the free room between the search
    /// and `Select on desktop`.
    fn blank(&self) -> Option<Bounds4> {
        let caption = self.caption()?;
        let controls = self.controls();
        let (first, second) = (controls.first()?, controls.get(1)?);
        let left = first[2] + (second[0] - first[2]) * 0.5;
        Some([left, caption[1], left + 1., caption[3]])
    }
}

impl Run {
    fn push(&mut self, name: &str, status: &str, measured: Value) {
        if status == FAILED {
            eprintln!("[frame-selftest] FAIL {name}: {measured}");
        }
        self.criteria
            .push(json!({ "name": name, "status": status, "measured": measured }));
    }

    fn check(&mut self, name: &str, ok: bool, measured: Value) {
        self.push(name, if ok { OK } else { FAILED }, measured);
    }

    fn hwnd(&self, cx: &mut AsyncApp) -> HWND {
        HWND(
            self.handle
                .update(cx, |shell, _, _| shell.frame.hwnd())
                .unwrap_or(0) as _,
        )
    }

    fn scale(&self, cx: &mut AsyncApp) -> f32 {
        self.handle
            .update(cx, |_, window, _| window.scale_factor())
            .unwrap_or(1.)
    }

    /// What the last frame published.
    fn header(&self) -> Header {
        Header {
            hits: frame::header_hits(),
        }
    }

    /// Waits up to two seconds for the window to be (or not be) maximized.
    async fn wait_zoomed(&self, hwnd: HWND, zoomed: bool, cx: &mut AsyncApp) -> bool {
        for _ in 0..40 {
            // SAFETY: plain query on this process's window.
            if unsafe { IsZoomed(hwnd).as_bool() } == zoomed {
                pause(cx, 300).await;
                return true;
            }
            pause(cx, 50).await;
        }
        false
    }

    /// Puts the window back to a normal rectangle on its screen, in the work area.
    async fn place_normal(&self, hwnd: HWND, cx: &mut AsyncApp) -> Geometry {
        let scale = self.scale(cx);
        let before = geometry(hwnd, scale);
        let work = before.work;
        let width = (1_280).min(work.right - work.left - 160);
        let height = (820).min(work.bottom - work.top - 120);
        // SAFETY: moves this process's window outside any borrow of the application.
        unsafe {
            if IsZoomed(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetWindowPos(
                hwnd,
                None,
                work.left + 80,
                work.top + 60,
                width,
                height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        pause(cx, 600).await;
        geometry(hwnd, scale)
    }

    async fn execute(&mut self, cx: &mut AsyncApp) {
        let hwnd = self.hwnd(cx);
        if hwnd.0.is_null() {
            self.check("window_handle", false, json!("no window"));
            return;
        }
        let scale = self.scale(cx);
        // SAFETY: plain query on this process's window.
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        self.push(
            "setup",
            OK,
            json!({ "frameless": frame::frameless(), "scale": scale, "dpi": dpi }),
        );

        // The Full window, normal, on the real screen, on Home.
        let normal = self.place_normal(hwnd, cx).await;
        self.styles(hwnd, normal);
        self.published(normal);
        self.hit_tests(hwnd, normal, "home");
        self.nc_mouse_move(hwnd, scale, cx).await;
        self.dwm(hwnd, normal);
        // The page Carve has Pick: it is the client's too.
        let root = Selection::root();
        self.handle
            .update(cx, |shell, window, cx| shell.open_carve(root, window, cx))
            .ok();
        pause(cx, 500).await;
        self.pick(hwnd, normal);
        self.handle
            .update(cx, |shell, _, cx| {
                let route = loof_settings_model::route::Route::new(
                    loof_settings_model::route::Element::Overview,
                );
                shell.navigate(route, cx);
            })
            .ok();
        pause(cx, 500).await;
        self.double_click(hwnd, scale, cx).await;
        self.buttons(hwnd, scale, cx).await;
        self.maximized(hwnd, scale, cx).await;
        let normal = self.place_normal(hwnd, cx).await;
        self.round_trips(hwnd, scale, normal, cx).await;
        // Leaves the window as found.
        self.place_normal(hwnd, cx).await;

        for (name, why) in [
            (
                "snap_win_arrow_keys",
                "needs a real Win+Left: no keyboard input is injected",
            ),
            (
                "snap_drag_to_edge",
                "needs a real mouse drag to a screen edge: no mouse input is injected",
            ),
            (
                "snap_layouts_flyout_on_maximize_hover",
                "needs the pointer over the maximize button: Windows 11 shows the flyout for HTMAXBUTTON; only the hit-test code is measured here",
            ),
            (
                "real_mouse_double_click_and_buttons",
                "the messages are sent, not the mouse",
            ),
            (
                "shadow_and_rounded_corners_look",
                "needs eyes on the screen; the DWM attributes are measured above",
            ),
            (
                "close_button_action",
                "closing would end this test; the hit-test code is measured, the press posts WM_CLOSE",
            ),
        ] {
            self.push(name, UNVERIFIABLE, json!(why));
        }
    }

    /// The styles Snap and `Win+←` need, and the title bar really gone.
    fn styles(&mut self, hwnd: HWND, geometry: Geometry) {
        // SAFETY: plain queries on this process's window.
        let (style, ex) = unsafe {
            (
                GetWindowLongPtrW(hwnd, GWL_STYLE),
                GetWindowLongPtrW(hwnd, GWL_EXSTYLE),
            )
        };
        let has = |bits: u32| style & bits as isize == bits as isize;
        let measured = json!({
            "style": format!("{style:#x}"),
            "ex_style": format!("{ex:#x}"),
            "WS_CAPTION": has(WS_CAPTION.0),
            "WS_THICKFRAME": has(WS_THICKFRAME.0),
            "WS_MAXIMIZEBOX": has(WS_MAXIMIZEBOX.0),
            "WS_MINIMIZEBOX": has(WS_MINIMIZEBOX.0),
            "WS_SYSMENU": has(WS_SYSMENU.0),
            "WS_EX_APPWINDOW": ex & WS_EX_APPWINDOW.0 as isize != 0,
            "WS_EX_TOOLWINDOW": ex & WS_EX_TOOLWINDOW.0 as isize != 0,
            "WS_EX_TOPMOST": ex & WS_EX_TOPMOST.0 as isize != 0,
        });
        self.check(
            "styles_for_snap",
            has(WS_CAPTION.0) && has(WS_THICKFRAME.0) && has(WS_MAXIMIZEBOX.0),
            measured,
        );
        // The top of the client area is the top of the window plus at most the one-pixel row the
        // system keeps (per 96 dpi); a native title bar would be 30 pixels or more.
        let top = geometry.client.top - geometry.window.top;
        let sides = geometry.client.left - geometry.window.left;
        self.check(
            "no_native_title_bar",
            top <= geometry.scale.ceil() as i32 * 3,
            json!({
                "client_top_below_window_top_px": top,
                "client_left_inside_window_px": sides,
                "window": rect_json(geometry.window),
                "client": rect_json(geometry.client),
            }),
        );
    }

    /// The header published what the controls and the buttons are.
    fn published(&mut self, geometry: Geometry) {
        let header = self.header();
        let controls = header.controls();
        let buttons = [header.button(0), header.button(1), header.button(2)];
        let width = (geometry.client.right - geometry.client.left) as f32 / geometry.scale;
        // The three buttons end at the right edge of the client area, side by side, and the header
        // spans it.
        let adjoining = match buttons {
            [Some(min), Some(max), Some(close)] => {
                (close[2] - width).abs() < 0.6
                    && (max[2] - close[0]).abs() < 0.6
                    && (min[2] - max[0]).abs() < 0.6
                    && (close[2] - close[0] - frame::CAPTION_BUTTON_WIDTH).abs() < 0.6
            }
            _ => false,
        };
        self.check(
            "published_buttons_and_controls",
            header.caption().is_some() && adjoining && controls.len() >= 2,
            json!({
                "caption": header.caption(),
                "buttons": buttons,
                "controls": controls,
                "client_width_logical": width,
            }),
        );
    }

    /// `WM_NCHITTEST` for the controls, the blank of the header, the buttons, the edges, the corners
    /// and the body.
    fn hit_tests(&mut self, hwnd: HWND, geometry: Geometry, page: &str) {
        let window = geometry.window;
        let header = self.header();
        let controls = header.controls();
        let (middle_x, middle_y) = (
            (window.left + window.right) / 2,
            (window.top + window.bottom) / 2,
        );
        let mut cases: Vec<(String, (i32, i32), u32)> = Vec::new();
        if let Some(first) = controls.first() {
            cases.push(("goto".into(), geometry.middle(*first), HTCLIENT));
        }
        if let Some(toggle) = header.toggle() {
            cases.push(("toggle".into(), geometry.middle(toggle), HTCLIENT));
        }
        if let Some(blank) = header.blank() {
            cases.push((
                "blank_of_the_header".into(),
                geometry.middle(blank),
                HTCAPTION,
            ));
        }
        for (name, index, code) in [
            ("minimize_button", 0, HTMINBUTTON),
            ("maximize_button", 1, HTMAXBUTTON),
            ("close_button", 2, HTCLOSE),
        ] {
            if let Some(button) = header.button(index) {
                cases.push((name.into(), geometry.middle(button), code));
                // The top rows of a button are the button, not the resize edge (Windows 11 shows
                // the Snap Layouts there).
                cases.push((
                    format!("{name}_top_row"),
                    geometry.at(button, 0.5, 0.02),
                    code,
                ));
            }
        }
        // The top rows of the header, off the buttons, resize.
        if let Some(blank) = header.blank() {
            cases.push((
                "top_row_of_the_header".into(),
                geometry.at(blank, 0.5, 0.02),
                HTTOP,
            ));
        }
        // Under the header, the page.
        if let Some(caption) = header.caption() {
            cases.push((
                "body".into(),
                geometry.at(
                    [caption[0], caption[3] + 80., caption[2], caption[3] + 81.],
                    0.5,
                    0.5,
                ),
                HTCLIENT,
            ));
        }
        for (name, point, code) in [
            ("edge_left", (window.left + 2, middle_y), HTLEFT),
            ("edge_right", (window.right - 3, middle_y), HTRIGHT),
            ("edge_top", (middle_x, window.top), HTTOP),
            ("edge_bottom", (middle_x, window.bottom - 3), HTBOTTOM),
            (
                "corner_top_left",
                (window.left + 2, window.top + 1),
                HTTOPLEFT,
            ),
            (
                "corner_top_right",
                (window.right - 3, window.top + 1),
                HTTOPRIGHT,
            ),
            (
                "corner_bottom_left",
                (window.left + 2, window.bottom - 3),
                HTBOTTOMLEFT,
            ),
            (
                "corner_bottom_right",
                (window.right - 3, window.bottom - 3),
                HTBOTTOMRIGHT,
            ),
        ] {
            cases.push((name.into(), point, code));
        }
        for (name, point, expected) in cases {
            let got = hit(hwnd, point);
            self.check(
                &format!("hit_test_{page}_{name}"),
                got == expected,
                json!({
                    "point": [point.0, point.1],
                    "expected": code_name(expected),
                    "got": code_name(got),
                }),
            );
        }
    }

    /// The header holds `Select on desktop` on every page: the control after the search.
    fn pick(&mut self, hwnd: HWND, geometry: Geometry) {
        let header = self.header();
        let controls = header.controls();
        let pick = controls.get(1).copied();
        let got = pick.map(|pick| hit(hwnd, geometry.middle(pick)));
        self.check(
            "hit_test_carve_pick",
            controls.len() >= 2 && got == Some(HTCLIENT),
            json!({
                "controls": controls,
                "pick": pick,
                "got": got.map(code_name),
            }),
        );
        self.hit_tests(hwnd, geometry, "carve");
    }

    /// A `WM_NCMOUSEMOVE` over a button reaches GPUI as a pointer move: the button lights (its hover
    /// style) as it would with a title bar of GPUI's own.
    async fn nc_mouse_move(&mut self, hwnd: HWND, scale: f32, cx: &mut AsyncApp) {
        let geometry = geometry(hwnd, scale);
        let header = self.header();
        let (Some(close), Some(max)) = (header.button(2), header.button(1)) else {
            self.check(
                "nc_mouse_move_lights_the_buttons",
                false,
                json!("no buttons"),
            );
            return;
        };
        let mut seen = Vec::new();
        for (name, button, code) in [("close", close, HTCLOSE), ("maximize", max, HTMAXBUTTON)] {
            let point = geometry.middle(button);
            // SAFETY: a message to this process's window, outside any borrow of the application.
            unsafe {
                SendMessageW(
                    hwnd,
                    WM_NCMOUSEMOVE,
                    Some(WPARAM(code as usize)),
                    Some(make_lparam(point.0, point.1)),
                )
            };
            pause(cx, 120).await;
            let position = self
                .handle
                .update(cx, |_, window, _| window.mouse_position())
                .ok();
            let logical = position.map(|p| (f32::from(p.x), f32::from(p.y)));
            let inside = logical.is_some_and(|(x, y)| {
                x >= button[0] - 1.
                    && x <= button[2] + 1.
                    && y >= button[1] - 1.
                    && y <= button[3] + 1.
            });
            seen.push(json!({ "button": name, "pointer": logical, "inside": inside }));
        }
        self.check(
            "nc_mouse_move_lights_the_buttons",
            seen.iter().all(|entry| entry["inside"] == true),
            json!(seen),
        );
    }

    /// The corner preference and the visible bounds of the frame.
    fn dwm(&mut self, hwnd: HWND, geometry: Geometry) {
        let mut preference: i32 = -1;
        let mut bounds = RECT::default();
        // SAFETY: DWM queries on this process's window, into locals of the size they expect.
        let (got_preference, got_bounds) = unsafe {
            (
                DwmGetWindowAttribute(
                    hwnd,
                    DWMWA_WINDOW_CORNER_PREFERENCE,
                    &mut preference as *mut _ as *mut _,
                    std::mem::size_of::<i32>() as u32,
                ),
                DwmGetWindowAttribute(
                    hwnd,
                    DWMWA_EXTENDED_FRAME_BOUNDS,
                    &mut bounds as *mut _ as *mut _,
                    std::mem::size_of::<RECT>() as u32,
                ),
            )
        };
        // 0 = default (rounded on Windows 11 for a top-level window with a frame), 2 = rounded.
        match got_preference {
            Ok(()) => self.check(
                "dwm_corner_preference",
                matches!(preference, 0 | 2),
                json!({ "DWMWA_WINDOW_CORNER_PREFERENCE": preference }),
            ),
            Err(error) => self.push(
                "dwm_corner_preference",
                UNVERIFIABLE,
                json!(format!("DwmGetWindowAttribute: {error}")),
            ),
        }
        match got_bounds {
            Ok(()) => {
                let window = geometry.window;
                let inside_window = bounds.left >= window.left
                    && bounds.top >= window.top
                    && bounds.right <= window.right
                    && bounds.bottom <= window.bottom;
                let covers_client = bounds.left <= geometry.client.left
                    && bounds.top <= geometry.client.top
                    && bounds.right >= geometry.client.right
                    && bounds.bottom >= geometry.client.bottom;
                self.check(
                    "dwm_extended_frame_bounds",
                    inside_window && covers_client,
                    json!({
                        "extended_frame_bounds": rect_json(bounds),
                        "window": rect_json(window),
                        "client": rect_json(geometry.client),
                        "invisible_band_px": [
                            bounds.left - window.left,
                            bounds.top - window.top,
                            window.right - bounds.right,
                            window.bottom - bounds.bottom,
                        ],
                    }),
                );
            }
            Err(error) => self.push(
                "dwm_extended_frame_bounds",
                UNVERIFIABLE,
                json!(format!("DwmGetWindowAttribute: {error}")),
            ),
        }
    }

    /// A point of the header's blank, in screen pixels.
    fn drag_point(&self, geometry: &Geometry) -> (i32, i32) {
        self.header().blank().map_or(
            (geometry.client.left + 40, geometry.client.top + 20),
            |blank| geometry.middle(blank),
        )
    }

    /// A double click on the header maximizes, a second one restores the rectangle of before.
    async fn double_click(&mut self, hwnd: HWND, scale: f32, cx: &mut AsyncApp) {
        let before = geometry(hwnd, scale);
        let point = self.drag_point(&before);
        // SAFETY: a message to this process's window, outside any borrow of the application.
        unsafe {
            SendMessageW(
                hwnd,
                WM_NCLBUTTONDBLCLK,
                Some(WPARAM(HTCAPTION as usize)),
                Some(make_lparam(point.0, point.1)),
            )
        };
        let zoomed = self.wait_zoomed(hwnd, true, cx).await;
        pause(cx, 300).await;
        let maximized = geometry(hwnd, scale);
        let point = self.drag_point(&maximized);
        // SAFETY: as above.
        unsafe {
            SendMessageW(
                hwnd,
                WM_NCLBUTTONDBLCLK,
                Some(WPARAM(HTCAPTION as usize)),
                Some(make_lparam(point.0, point.1)),
            )
        };
        let restored = self.wait_zoomed(hwnd, false, cx).await;
        let after = geometry(hwnd, scale);
        self.check(
            "double_click_header_maximizes",
            zoomed,
            json!({ "is_zoomed": zoomed, "window": rect_json(maximized.window) }),
        );
        self.check(
            "double_click_header_restores_the_rectangle",
            restored && rect_json(before.window) == rect_json(after.window),
            json!({
                "restored": restored,
                "before": rect_json(before.window),
                "after": rect_json(after.window),
            }),
        );
    }

    /// The three buttons, pressed and released as the system would: down and up with the same
    /// hit-test code.
    async fn buttons(&mut self, hwnd: HWND, scale: f32, cx: &mut AsyncApp) {
        let before = geometry(hwnd, scale);
        let click = |code: u32, point: (i32, i32)| {
            let lparam = make_lparam(point.0, point.1);
            // SAFETY: messages to this process's window, outside any borrow of the application.
            unsafe {
                SendMessageW(
                    hwnd,
                    WM_NCLBUTTONDOWN,
                    Some(WPARAM(code as usize)),
                    Some(lparam),
                );
                SendMessageW(
                    hwnd,
                    WM_NCLBUTTONUP,
                    Some(WPARAM(code as usize)),
                    Some(lparam),
                );
            }
        };
        let middle = |header: &Header, index: usize, g: &Geometry| {
            header.button(index).map(|button| g.middle(button))
        };
        let header = self.header();
        let (Some(min), Some(max)) = (middle(&header, 0, &before), middle(&header, 1, &before))
        else {
            self.check("buttons_published", false, json!("no buttons"));
            return;
        };
        click(HTMAXBUTTON, max);
        let zoomed = self.wait_zoomed(hwnd, true, cx).await;
        pause(cx, 300).await;
        let maximized = geometry(hwnd, scale);
        let header = self.header();
        let max_again = middle(&header, 1, &maximized).unwrap_or(max);
        click(HTMAXBUTTON, max_again);
        let restored = self.wait_zoomed(hwnd, false, cx).await;
        let after = geometry(hwnd, scale);
        self.check(
            "maximize_button_maximizes_then_restores",
            zoomed && restored && rect_json(before.window) == rect_json(after.window),
            json!({
                "maximized": zoomed,
                "restored": restored,
                "before": rect_json(before.window),
                "after": rect_json(after.window),
            }),
        );

        click(HTMINBUTTON, min);
        let mut iconic = false;
        for _ in 0..40 {
            // SAFETY: plain query on this process's window.
            iconic = unsafe { IsIconic(hwnd).as_bool() };
            if iconic {
                break;
            }
            pause(cx, 50).await;
        }
        // SAFETY: restores this process's window.
        unsafe {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        pause(cx, 600).await;
        let back = geometry(hwnd, scale);
        self.check(
            "minimize_button_minimizes",
            iconic && rect_json(before.window) == rect_json(back.window),
            json!({
                "iconic": iconic,
                "rectangle_after_restore": rect_json(back.window),
                "before": rect_json(before.window),
            }),
        );
    }

    /// `ShowWindow(SW_MAXIMIZE)`: the client area stays inside the work area.
    async fn maximized(&mut self, hwnd: HWND, scale: f32, cx: &mut AsyncApp) {
        // SAFETY: maximizes this process's window outside any borrow of the application.
        unsafe {
            let _ = ShowWindow(hwnd, SW_MAXIMIZE);
        }
        let zoomed = self.wait_zoomed(hwnd, true, cx).await;
        pause(cx, 300).await;
        let geometry = geometry(hwnd, scale);
        let overflow = [
            geometry.work.left - geometry.client.left,
            geometry.work.top - geometry.client.top,
            geometry.client.right - geometry.work.right,
            geometry.client.bottom - geometry.work.bottom,
        ];
        self.check(
            "maximized_client_inside_work_area",
            zoomed && geometry.client_in_work_area(),
            json!({
                "is_zoomed": zoomed,
                "client": rect_json(geometry.client),
                "work_area": rect_json(geometry.work),
                "window": rect_json(geometry.window),
                "overflow_px_left_top_right_bottom": overflow,
            }),
        );
        // At the very top of the screen the header is still the header (maximized, the screen's edge
        // is a stop, not a resize edge), and the buttons are where they were drawn.
        let header = self.header();
        let blank = self.drag_point(&geometry);
        let got = [
            (
                "top_row",
                hit(hwnd, (blank.0, geometry.work.top)),
                HTCAPTION,
            ),
            ("header", hit(hwnd, blank), HTCAPTION),
            (
                "maximize_button",
                header
                    .button(1)
                    .map_or(0, |button| hit(hwnd, geometry.middle(button))),
                HTMAXBUTTON,
            ),
            (
                "close_button",
                header
                    .button(2)
                    .map_or(0, |button| hit(hwnd, geometry.middle(button))),
                HTCLOSE,
            ),
        ];
        self.check(
            "maximized_hit_tests",
            got.iter().all(|(_, got, expected)| got == expected),
            json!(
                got.iter()
                    .map(|(name, got, expected)| json!({
                        "at": name,
                        "expected": code_name(*expected),
                        "got": code_name(*got),
                    }))
                    .collect::<Vec<_>>()
            ),
        );
        // SAFETY: restores this process's window.
        unsafe {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        self.wait_zoomed(hwnd, false, cx).await;
    }

    /// Compact ⇄ Full, round trips: the frames are clean, Full keeps its client size and its header,
    /// Compact has no frame at all, and the toggle is at the same place on the screen in both forms.
    async fn round_trips(&mut self, hwnd: HWND, scale: f32, normal: Geometry, cx: &mut AsyncApp) {
        let full_client = (
            normal.client.right - normal.client.left,
            normal.client.bottom - normal.client.top,
        );
        let mut clean = true;
        let mut full_sizes = Vec::new();
        let mut compact_sizes = Vec::new();
        let mut headers_ok = true;
        let mut modes_ok = true;
        // The window comes out of the column: the toggle is looked for there, in both forms.
        let mut toggles = Vec::new();
        for round in 0..ROUND_TRIPS {
            for target in [Mode::Compact, Mode::Full] {
                presentation::trace_start();
                let timing = switch(self.handle, target, Show::Keep, false, cx);
                pause(cx, 450).await;
                let trace = presentation::trace_take().unwrap_or_default();
                let _ = timing;
                let in_mode = self
                    .handle
                    .update(cx, |shell, _, _| shell.mode() == target)
                    .unwrap_or(false);
                modes_ok &= in_mode;
                clean &= trace.presents > 0
                    && trace.presents_empty == 0
                    && trace.exposed_commits == 0
                    && trace.presents_with_transparent_pixels == 0;
                let geometry = geometry(hwnd, scale);
                let client = (
                    geometry.client.right - geometry.client.left,
                    geometry.client.bottom - geometry.client.top,
                );
                let toggle = self.header().toggle();
                toggles.push(json!({
                    "round": round,
                    "form": format!("{target:?}"),
                    "toggle": toggle,
                    "distance_to_the_right_edge_logical":
                        toggle.map(|toggle| client.0 as f32 / scale - toggle[2]),
                    "screen_x_of_its_right_edge":
                        toggle.map(|toggle| geometry.client.left as f32 + toggle[2] * scale),
                    "screen_y_of_its_top":
                        toggle.map(|toggle| geometry.client.top as f32 + toggle[1] * scale),
                    "client_right_edge_screen": geometry.client.right,
                }));
                match target {
                    Mode::Full => {
                        full_sizes.push(json!([client.0, client.1]));
                        let header = self.header();
                        headers_ok &= header.button(1).is_some_and(|button| {
                            hit(hwnd, geometry.middle(button)) == HTMAXBUTTON
                        }) && hit(hwnd, self.drag_point(&geometry)) == HTCAPTION;
                    }
                    Mode::Compact => {
                        let outer = (
                            geometry.window.right - geometry.window.left,
                            geometry.window.bottom - geometry.window.top,
                        );
                        compact_sizes.push(json!({
                            "round": round,
                            "client_px": [client.0, client.1],
                            "outer_px": [outer.0, outer.1],
                            "client_width_logical": (client.0 as f32 / scale).round(),
                        }));
                    }
                }
            }
        }
        let same_full = full_sizes
            .iter()
            .all(|size| *size == json!([full_client.0, full_client.1]));
        let compact_no_frame = compact_sizes
            .iter()
            .all(|size| size["client_px"] == size["outer_px"]);
        self.check(
            "round_trips_every_switch_lands_in_its_mode",
            modes_ok,
            json!({ "round_trips": ROUND_TRIPS }),
        );
        self.check(
            "round_trips_no_empty_or_transparent_frame",
            clean,
            json!({ "round_trips": ROUND_TRIPS }),
        );
        self.check(
            "round_trips_full_client_size_is_the_same",
            same_full,
            json!({ "expected_px": [full_client.0, full_client.1], "after_each_return": full_sizes }),
        );
        self.check(
            "round_trips_compact_has_no_frame",
            compact_no_frame,
            json!({
                "compact": compact_sizes,
                "expected_width_logical": COMPACT_SIZE.0,
            }),
        );
        self.check(
            "round_trips_full_header_hit_tests_after_each_return",
            headers_ok,
            json!({ "round_trips": ROUND_TRIPS }),
        );
        // The toggle: in the column and in the whole window, at a fixed distance from the right edge
        // of the window (the Full window here is the user's, not the 704 that comes out of the column:
        // the distance to the edge is what is the same). The column has no `□`: in the whole window
        // the toggle is one button further (owner's review).
        let distance = |form: &str| -> Vec<f64> {
            toggles
                .iter()
                .filter(|entry| entry["form"] == form)
                .filter_map(|entry| entry["distance_to_the_right_edge_logical"].as_f64())
                .collect()
        };
        let (compact_distance, full_distance) = (distance("Compact"), distance("Full"));
        let slot = f64::from(crate::frame::CAPTION_BUTTON_WIDTH);
        let same_distance = !compact_distance.is_empty()
            && compact_distance
                .iter()
                .all(|value| (value - compact_distance[0]).abs() < 0.51)
            && full_distance
                .iter()
                .all(|value| (value - compact_distance[0] - slot).abs() < 0.51);
        self.check(
            "toggle_is_one_button_further_from_the_right_edge_in_the_whole_window",
            same_distance,
            json!({ "compact": compact_distance, "full": full_distance, "all": toggles }),
        );
    }
}
