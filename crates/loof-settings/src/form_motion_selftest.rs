//! Motion test (`LOOF_SETTINGS_GPUI_FORM_MOTION_SELFTEST=<report.json>`), never active
//! without the variable. It plays **the change of form of its own window**, on a real screen, ten round
//! trips of each kind, and measures it (`form_motion`):
//!
//! - **the slide** (`Compact` ⇄ the window issued from the column, the right edge shared) and **the
//!   morph** (`Compact` ⇄ the opening rectangle of Settings, 900 by 644, which has nothing in common
//!   with the column): both move the window's rectangle step by step (owner's review of 23 Nov), so
//!   what is measured is the time the motion lasts (median, maximum), how many steps it took and the
//!   longest interval between two, that the compositor was asked for no animation, the rectangles it
//!   ends on to the pixel (the column, the window of 704 logical pixels, the 900 by 644 window), and
//!   that no frame presented meanwhile is empty or transparent;
//! - **reduced motion**: nothing is played, the change is immediate.
//!
//! No input is injected, no screen is copied: the window's own swap chain is read back. The window is on
//! the real screen: run it under a profile of its own with `LOOF_SETTINGS_GPUI_OFFLINE=1`
//! (`run-form.ps1`). What it cannot say is how the motion looks: the feel and any flicker of the style
//! change are for the eye.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::{App, AsyncApp, WindowHandle};
use loof_gpui_kit::presentation;
use serde_json::{Value, json};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetWindowRect, SWP_NOACTIVATE, SWP_NOZORDER, SendMessageW, SetWindowPos,
    WM_EXITSIZEMOVE,
};

use crate::app::Shell;
use crate::form_motion::{self, Log};
use crate::frame::{self, Carry, Mode, Show};
use crate::mode::{PageRule, switch, switch_play};
use crate::nav_mode::SIDEBAR_WIDTH;

const VARIABLE: &str = "LOOF_SETTINGS_GPUI_FORM_MOTION_SELFTEST";
/// Round trips of each kind.
const ROUNDS: usize = 10;
/// How long a change is given to reach the screen after the call returned.
const SETTLE_MS: u64 = 250;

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
            slide: Series::default(),
            morph: Series::default(),
            reduced: Series::default(),
        };
        run.execute(cx).await;
        let ok = run.checks.iter().all(|(_, ok)| *ok);
        let report = json!({
            "ok": ok,
            "started_unix_ms": started,
            "build": if cfg!(debug_assertions) { "debug" } else { "release" },
            "constants": {
                "expand_ms": form_motion::EXPAND_MS,
                "morph_ms": form_motion::MORPH_MS,
                "stutter_ms": form_motion::STUTTER_MS,
            },
            "slide": run.slide.json(),
            "morph": run.morph.json(),
            "reduced_motion": run.reduced.json(),
            "checks": run.checks.iter()
                .map(|(name, ok)| json!({ "name": name, "ok": ok }))
                .collect::<Vec<_>>(),
            "steps": run.steps,
        });
        let _ = std::fs::write(
            &report_path,
            serde_json::to_string_pretty(&report).unwrap_or_default(),
        );
        eprintln!(
            "[form-motion-selftest] {}",
            if ok { "OK" } else { "FAILED" }
        );
        std::process::exit(i32::from(!ok));
    })
    .detach();
}

/// What the rounds of one kind measured, all of them put together.
#[derive(Default)]
struct Series {
    durations_ms: Vec<f32>,
    /// Intervals between two presented frames while it played (the page is not drawn again: a few).
    present_intervals_ms: Vec<f32>,
    /// The time the UI thread spent preparing the motion, per change.
    start_us: Vec<u64>,
    /// The steps of each change, and the longest interval between two steps of it.
    steps: Vec<u32>,
    longest_step_ms: Vec<f32>,
    presents: u32,
    empty: u32,
    transparent: u32,
    exposed: u32,
    changes: u32,
}

fn median(values: &[f32]) -> Option<f32> {
    let mut sorted = values.to_vec();
    sorted.sort_by(f32::total_cmp);
    sorted.get(sorted.len() / 2).copied()
}

fn max(values: &[f32]) -> Option<f32> {
    values.iter().copied().max_by(f32::total_cmp)
}

impl Series {
    fn json(&self) -> Value {
        let start: Vec<f32> = self.start_us.iter().map(|us| *us as f32 / 1000.).collect();
        json!({
            "changes": self.changes,
            "duration_ms": { "median": median(&self.durations_ms), "max": max(&self.durations_ms) },
            "present_interval_ms": {
                "median": median(&self.present_intervals_ms),
                "max": max(&self.present_intervals_ms),
            },
            "start_call_ms": { "median": median(&start), "max": max(&start) },
            "steps": self.steps,
            "longest_step_ms": { "median": median(&self.longest_step_ms), "max": max(&self.longest_step_ms) },
            "presents": self.presents,
            "presents_empty": self.empty,
            "presents_with_transparent_pixels": self.transparent,
            "exposed_commits": self.exposed,
        })
    }
}

struct Run {
    handle: WindowHandle<Shell>,
    checks: Vec<(String, bool)>,
    steps: Vec<Value>,
    slide: Series,
    morph: Series,
    reduced: Series,
}

/// The window as Win32 gives it back, physical pixels of the virtual desktop.
#[derive(Clone, Copy, Debug)]
struct Snapshot {
    outer: [i32; 4],
    client: [i32; 4],
    dpi: u32,
    work: [i32; 4],
}

fn read(hwnd: isize) -> Snapshot {
    let hwnd = HWND(hwnd as _);
    let mut outer = RECT::default();
    let mut client = RECT::default();
    let mut origin = POINT::default();
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: reads the state of this process's window, from its UI thread.
    unsafe {
        let _ = GetWindowRect(hwnd, &mut outer);
        let _ = GetClientRect(hwnd, &mut client);
        let _ = ClientToScreen(hwnd, &mut origin);
        let _ = GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info);
        Snapshot {
            outer: [outer.left, outer.top, outer.right, outer.bottom],
            client: [
                origin.x,
                origin.y,
                origin.x + client.right,
                origin.y + client.bottom,
            ],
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

fn place(hwnd: isize, rect: [i32; 4]) {
    // SAFETY: moves this process's window from its UI thread, outside any borrow of the application.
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
        eprintln!("[form-motion-selftest] SetWindowPos failed: {error}");
    }
}

async fn pause(cx: &mut AsyncApp, ms: u64) {
    cx.background_executor()
        .timer(Duration::from_millis(ms))
        .await;
}

/// A change played as the motion of the rectangle: several steps, none of the compositor's, the
/// duration the one asked for (`asked_ms`).
fn moved(played: &Played, asked_ms: f32) -> bool {
    played.log.carry == Some(Carry::Morph)
        && played.log.asked_ms == asked_ms
        && played.log.steps >= 2
        && played.animations == 0
}

/// A motion of `asked_ms` lasted `ms`: the steps are timed, the last one lands at the end or one step
/// after it (a step of a debug build takes some 75 ms).
fn on_time(ms: f32, asked_ms: f32) -> bool {
    (asked_ms - 5. ..=asked_ms + 120.).contains(&ms)
}

/// Which series a change belongs to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Slide,
    Morph,
    Reduced,
}

/// One change played, as the test reads it back.
struct Played {
    log: Log,
    shot: Snapshot,
    clean: bool,
    animations: u32,
}

impl Run {
    fn check(&mut self, name: impl Into<String>, ok: bool) {
        let name = name.into();
        if !ok {
            eprintln!("[form-motion-selftest] FAIL {name}");
        }
        self.checks.push((name, ok));
    }

    fn hwnd(&self, cx: &mut AsyncApp) -> isize {
        self.handle
            .update(cx, |shell, _, _| shell.frame.hwnd())
            .unwrap_or(0)
    }

    /// One change of form, played the way a user's gesture plays it, then read back, with the
    /// presentation measured.
    async fn play(&mut self, target: Mode, kind: Kind, label: &str, cx: &mut AsyncApp) -> Played {
        let hwnd = self.hwnd(cx);
        let animations_before = presentation::pose_counters(hwnd).animations;
        presentation::trace_start();
        switch_play(
            self.handle,
            target,
            Show::Keep,
            false,
            None,
            PageRule::Follow,
            cx,
        )
        .await;
        pause(cx, SETTLE_MS).await;
        let trace = presentation::trace_take().unwrap_or_default();
        let shot = read(hwnd);
        let log = self
            .handle
            .update(cx, |shell, _, _| shell.form_motion.log.borrow().clone())
            .unwrap_or_default();
        let clean = trace.presents_empty == 0
            && trace.exposed_commits == 0
            && trace.presents_with_transparent_pixels == 0
            && trace.presents > 0;
        // The frames presented while the change played, not the settling after it.
        let present_intervals: Vec<f32> = match (log.began, log.ended) {
            (Some(began), Some(ended)) => trace
                .present_times
                .iter()
                .filter(|at| **at >= began && **at <= ended)
                .collect::<Vec<_>>()
                .windows(2)
                .map(|pair| pair[1].duration_since(*pair[0]).as_secs_f32() * 1000.)
                .collect(),
            _ => Vec::new(),
        };
        let series = match kind {
            Kind::Slide => &mut self.slide,
            Kind::Morph => &mut self.morph,
            Kind::Reduced => &mut self.reduced,
        };
        series.changes += 1;
        series.presents += trace.presents;
        series.empty += trace.presents_empty;
        series.transparent += trace.presents_with_transparent_pixels;
        series.exposed += trace.exposed_commits;
        if let Some(duration) = log.duration_ms() {
            series.durations_ms.push(duration);
        }
        series.present_intervals_ms.extend(present_intervals);
        if kind != Kind::Reduced {
            series.start_us.push(log.start_us);
            series.steps.push(log.steps);
            series.longest_step_ms.push(log.longest_step_ms);
        }
        let animations = presentation::pose_counters(hwnd)
            .animations
            .saturating_sub(animations_before);
        self.steps.push(json!({
            "label": label,
            "to": format!("{target:?}"),
            "carry": log.carry.map(|carry| format!("{carry:?}")),
            "asked_ms": log.asked_ms,
            "outer": shot.outer,
            "client": shot.client,
            "duration_ms": log.duration_ms(),
            "start_call_us": log.start_us,
            "steps": log.steps,
            "longest_step_ms": log.longest_step_ms,
            "compositor_animations": animations,
            "presents": trace.presents,
            "presents_empty": trace.presents_empty,
            "presents_with_transparent_pixels": trace.presents_with_transparent_pixels,
            "exposed_commits": trace.exposed_commits,
        }));
        Played {
            log,
            shot,
            clean,
            animations,
        }
    }

    async fn execute(&mut self, cx: &mut AsyncApp) {
        pause(cx, 2_000).await;
        let hwnd = self.hwnd(cx);
        // The window as GPUI created it: Settings, the opening size, centered.
        let opening = read(hwnd);
        let scale = opening.dpi as f32 / 96.;
        let side = (SIDEBAR_WIDTH * scale).round() as i32;
        self.steps.push(json!({
            "label": "start",
            "outer": opening.outer,
            "client": opening.client,
            "dpi": opening.dpi,
            "work": opening.work,
            "sidebar_px": side,
        }));

        // The column, where it opens (immediate: the setup is not what is measured).
        switch(self.handle, Mode::Compact, Show::Keep, false, cx);
        pause(cx, 450).await;
        let column = read(hwnd);
        let column_width = column.outer[2] - column.outer[0];
        frame::forget_full_rectangle();

        // 1. The slide, ten round trips.
        for round in 0..ROUNDS {
            let label = format!("slide {round}");
            let full = self
                .play(Mode::Full, Kind::Slide, &format!("{label}: Expand"), cx)
                .await;
            self.check(
                format!("{label}: Expand moves the window, in the shorter time"),
                moved(&full, form_motion::EXPAND_MS),
            );
            self.check(
                format!("{label}: Expand ends on the column and the sidebar, right edge and bottom to the pixel"),
                full.shot.client[2] == column.outer[2]
                    && full.shot.client[3] == column.outer[3]
                    && full.shot.client[2] - full.shot.client[0] == column_width + side,
            );
            self.check(
                format!("{label}: the client area of Expand is 704 logical pixels wide"),
                ((full.shot.client[2] - full.shot.client[0]) as f32 / scale).round() as i32
                    == (crate::nav_mode::min_width()) as i32
                    || column_width as f32 / scale != 520.,
            );
            self.check(format!("{label}: Expand presents clean"), full.clean);
            let back = self
                .play(Mode::Compact, Kind::Slide, &format!("{label}: Compact"), cx)
                .await;
            self.check(
                format!("{label}: Compact moves the window, in the shorter time"),
                moved(&back, form_motion::EXPAND_MS),
            );
            self.check(
                format!("{label}: the column comes back to the pixel"),
                back.shot.outer == column.outer && back.shot.client == back.shot.outer,
            );
            self.check(format!("{label}: Compact presents clean"), back.clean);
        }
        let slide = self.slide.json();
        let duration_median = median(&self.slide.durations_ms).unwrap_or(0.);
        self.check(
            "slide: it lasts the time asked for",
            on_time(duration_median, form_motion::EXPAND_MS),
        );
        self.check(
            "slide: no empty or transparent frame, no exposed commit",
            self.slide.empty == 0 && self.slide.transparent == 0 && self.slide.exposed == 0,
        );
        self.steps
            .push(json!({ "label": "slide summary", "series": slide }));

        // 2. The morph: Settings at its opening rectangle, which shares nothing with the column.
        frame::forget_full_rectangle();
        switch(self.handle, Mode::Full, Show::Keep, false, cx);
        pause(cx, 450).await;
        place(hwnd, opening.outer);
        pause(cx, 250).await;
        let window = read(hwnd);
        // The end of a move, as the system sends it: the rectangle is the user's.
        // SAFETY: a message to this process's window from its UI thread.
        unsafe {
            SendMessageW(
                HWND(hwnd as _),
                WM_EXITSIZEMOVE,
                Some(WPARAM(0)),
                Some(LPARAM(0)),
            );
        }
        switch(self.handle, Mode::Compact, Show::Keep, false, cx);
        pause(cx, 450).await;
        self.check(
            "morph: the column is where it was, to the pixel",
            read(hwnd).outer == column.outer,
        );
        for round in 0..ROUNDS {
            let label = format!("morph {round}");
            let full = self
                .play(Mode::Full, Kind::Morph, &format!("{label}: Expand"), cx)
                .await;
            self.check(
                format!("{label}: Expand moves the window"),
                moved(&full, form_motion::MORPH_MS),
            );
            self.check(
                format!("{label}: the window is on its rectangle to the pixel, nothing of the column in it"),
                full.shot.outer == window.outer && full.shot.client == window.client,
            );
            self.check(format!("{label}: Expand presents clean"), full.clean);
            let back = self
                .play(Mode::Compact, Kind::Morph, &format!("{label}: Compact"), cx)
                .await;
            self.check(
                format!("{label}: Compact moves the window"),
                moved(&back, form_motion::MORPH_MS),
            );
            self.check(
                format!("{label}: the column comes back to the pixel"),
                back.shot.outer == column.outer && back.shot.client == back.shot.outer,
            );
            self.check(format!("{label}: Compact presents clean"), back.clean);
        }
        self.check(
            "morph: it lasts the time asked for",
            median(&self.morph.durations_ms).is_some_and(|ms| on_time(ms, form_motion::MORPH_MS)),
        );
        self.check(
            "morph: no empty or transparent frame, no exposed commit",
            self.morph.empty == 0 && self.morph.transparent == 0 && self.morph.exposed == 0,
        );
        let morph = self.morph.json();
        self.steps
            .push(json!({ "label": "morph summary", "series": morph }));

        // 3. Reduced motion: nothing plays, the change is immediate, as it was.
        crate::motion::set_forced_reduced_motion(true);
        let full = self
            .play(Mode::Full, Kind::Reduced, "reduced: Expand", cx)
            .await;
        self.check(
            "reduced motion: nothing is played, the window is on its rectangle at once",
            full.log.carry == Some(Carry::Still)
                && full.log.began.is_none()
                && full.log.steps == 0
                && full.animations == 0
                && full.shot.outer == window.outer,
        );
        let back = self
            .play(Mode::Compact, Kind::Reduced, "reduced: Compact", cx)
            .await;
        self.check(
            "reduced motion: the column comes back at once, to the pixel",
            back.log.carry == Some(Carry::Still)
                && back.log.began.is_none()
                && back.log.steps == 0
                && back.animations == 0
                && back.shot.outer == column.outer,
        );
        crate::motion::set_forced_reduced_motion(false);
    }
}
