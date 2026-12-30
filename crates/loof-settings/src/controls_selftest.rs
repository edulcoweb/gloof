//! Test of the controls and of the shell behavior under the mouse (`LOOF_SETTINGS_GPUI_CONTROLS_
//! SELFTEST=<report.json>`), never active without the variable, without a core
//! (`LOOF_SETTINGS_GPUI_OFFLINE`), in a dedicated profile.
//!
//! No screen copy, no real mouse: the gestures are **Win32 messages posted to the test's own
//! window** (`SendMessageW`, the `WM_XBUTTONUP`, `WM_LBUTTONDOWN`, `WM_MOUSEMOVE` path of GPUI),
//! and the toast time is the application's real clock.
//!
//! What it checks:
//!
//! - toasts disappear on their own at the deadline of their kind, stay while the pointer or the
//!   focus holds them, resume afterwards; the adoption keeps its 30 s;
//! - the mouse Previous / Next buttons (`XBUTTON1` / `XBUTTON2`) move the navigation back and
//!   forward, and have no effect behind a modal dialog;
//! - a text field of a scrolling page takes the focus on click and receives real `WM_CHAR`s (the
//!   Library search: the scrolling area used to take the focus back on click);
//! - **no control width depends on the modified or inherited state** (the page of an Effect and
//!   the Look face of Carve, Advanced; Carve's Options has its own check in
//!   `carve/options/selftest.rs`): the kit's layout
//!   probe ([`loof_gpui_kit::probe`]) records the track of each slider and the field of each
//!   numeric control; a slider is **dragged** by real
//!   `WM_LBUTTONDOWN` / `WM_MOUSEMOVE` / `WM_LBUTTONUP` beyond the inherited value and below it,
//!   and each rectangle stays identical at every step.

use std::time::{Duration, Instant};

use std::collections::BTreeMap;

use gpui::{App, AsyncApp, Context, Window, WindowHandle};
use loof_gpui_kit::probe;
use loof_gpui_kit::toast::{INFO_DURATION, ToastKind};
use loof_settings_model::carve::{Object, Selection};
use loof_settings_model::route::{Element, LibraryTab, Route};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde_json::{Value, json};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    SendMessageW, WM_CHAR, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_XBUTTONDOWN,
    WM_XBUTTONUP, XBUTTON1, XBUTTON2,
};

use crate::app::Shell;
use crate::frame::Mode;

pub fn spawn_if_requested(handle: WindowHandle<Shell>, cx: &mut App) {
    let Ok(report_path) = std::env::var("LOOF_SETTINGS_GPUI_CONTROLS_SELFTEST") else {
        return;
    };
    cx.spawn(async move |cx| {
        // After the first frames: the window must have been painted once.
        cx.background_executor().timer(Duration::from_secs(3)).await;
        let mut run = Run {
            handle,
            cx,
            path: report_path,
            steps: Vec::new(),
        };
        run.execute().await;
    })
    .detach();
}

struct Run<'a> {
    handle: WindowHandle<Shell>,
    cx: &'a mut AsyncApp,
    path: String,
    steps: Vec<Value>,
}

impl Run<'_> {
    fn with<R>(&mut self, f: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) -> R) -> R {
        self.handle
            .update(self.cx, f)
            .expect("the Settings window is open")
    }

    async fn sleep(&mut self, duration: Duration) {
        self.cx.background_executor().timer(duration).await;
    }

    fn check(&mut self, name: &str, ok: bool, detail: impl Into<String>) {
        let detail = detail.into();
        eprintln!(
            "[controls-selftest] {} {name}: {detail}",
            if ok { "ok  " } else { "FAIL" }
        );
        self.steps
            .push(json!({ "name": name, "ok": ok, "detail": detail }));
        self.flush("running");
    }

    fn flush(&self, state: &str) {
        let failed = self
            .steps
            .iter()
            .filter(|step| !step["ok"].as_bool().unwrap_or(false))
            .count();
        let report = json!({ "state": state, "failed": failed, "steps": self.steps });
        let _ = std::fs::write(
            &self.path,
            serde_json::to_string_pretty(&report).unwrap_or_default(),
        );
    }

    fn hwnd(&mut self) -> HWND {
        self.with(|_, window, _| {
            let RawWindowHandle::Win32(handle) =
                window.window_handle().expect("window handle").as_raw()
            else {
                panic!("not a Win32 window");
            };
            HWND(handle.hwnd.get() as *mut _)
        })
    }

    async fn execute(&mut self) {
        self.toasts().await;
        self.mouse_navigation().await;
        self.typing_in_a_page_field().await;
        self.layout().await;
        let failed = self
            .steps
            .iter()
            .filter(|step| !step["ok"].as_bool().unwrap_or(false))
            .count();
        self.flush(if failed == 0 { "passed" } else { "failed" });
        std::process::exit(i32::from(failed != 0));
    }

    // -- toasts -----------------------------------------------------------------------------------

    async fn toasts(&mut self) {
        // 1. The natural deadline, with the real clock: a success toast leaves after 5 s, with no
        //    gesture from the user.
        let id = self.with(|shell, _, cx| {
            shell.toasts.update(cx, |toasts, cx| {
                toasts.push(ToastKind::Success, "Saved.", cx)
            })
        });
        let started = Instant::now();
        self.sleep(INFO_DURATION - Duration::from_millis(1200))
            .await;
        let still = self.with(|shell, _, cx| shell.toasts.read(cx).is_showing(id));
        let mut gone_after = None;
        while started.elapsed() < INFO_DURATION + Duration::from_secs(3) {
            if !self.with(|shell, _, cx| shell.toasts.read(cx).is_showing(id)) {
                gone_after = Some(started.elapsed());
                break;
            }
            self.sleep(Duration::from_millis(100)).await;
        }
        self.check(
            "a Success toast leaves by itself after about 5 s",
            still
                && gone_after
                    .is_some_and(|after| after >= INFO_DURATION - Duration::from_millis(400)),
            format!("still showing at 3.8 s: {still}, gone after {gone_after:?}"),
        );

        // 2. The durations by kind.
        let (info, warn, error) = self.with(|shell, _, cx| {
            shell.toasts.update(cx, |toasts, cx| {
                let info = toasts.push(ToastKind::Info, "info", cx);
                let warn = toasts.push(ToastKind::Warning, "warn", cx);
                let error = toasts.push(ToastKind::Error, "error", cx);
                (
                    toasts.remaining(info),
                    toasts.remaining(warn),
                    toasts.remaining(error),
                )
            })
        });
        self.check(
            "durations: info 5 s, warning 7 s, error 9 s",
            info == Some(Duration::from_secs(5))
                && warn == Some(Duration::from_secs(7))
                && error == Some(Duration::from_secs(9)),
            format!("{info:?} {warn:?} {error:?}"),
        );
        self.with(|shell, _, cx| {
            shell.toasts.update(cx, |toasts, cx| {
                toasts.advance(Duration::from_secs(60), cx);
            })
        });

        // 3. Hovering stops the countdown, leaving resumes it.
        let id = self.with(|shell, _, cx| {
            shell.toasts.update(cx, |toasts, cx| {
                let id = toasts.push(ToastKind::Info, "Reading this", cx);
                toasts.hover(id, true);
                id
            })
        });
        self.with(|shell, _, cx| {
            shell
                .toasts
                .update(cx, |toasts, cx| toasts.advance(Duration::from_secs(30), cx))
        });
        let (kept, paused) = self.with(|shell, _, cx| {
            let toasts = shell.toasts.read(cx);
            (toasts.is_showing(id), toasts.is_paused(id))
        });
        self.with(|shell, _, cx| {
            shell.toasts.update(cx, |toasts, cx| {
                toasts.hover(id, false);
                toasts.advance(Duration::from_secs(4), cx);
            })
        });
        let still = self.with(|shell, _, cx| shell.toasts.read(cx).is_showing(id));
        self.with(|shell, _, cx| {
            shell
                .toasts
                .update(cx, |toasts, cx| toasts.advance(Duration::from_secs(2), cx))
        });
        let gone = self.with(|shell, _, cx| !shell.toasts.read(cx).is_showing(id));
        self.check(
            "a hovered toast stays; it resumes and leaves once the pointer is gone",
            kept && paused && still && gone,
            format!("kept {kept}, paused {paused}, still after 4 s {still}, gone after 6 s {gone}"),
        );

        // 4. The adoption of a core state keeps its 30 s delay.
        let window = self.with(|shell, _, _| shell.undo_window);
        self.check(
            "the adoption toast keeps its 30 s window",
            window == Duration::from_secs(30),
            format!("{window:?}"),
        );
    }

    // -- click then typing in a text field of a scrolling page ------------------------

    /// A click in the search field of the Library, then real `WM_CHAR`s: the field takes the focus
    /// on click (the scrolling area that contains it does not take it back) and each letter stays
    /// in the field. The keyboard run sheet does not see it: Tab places the focus without a click.
    async fn typing_in_a_page_field(&mut self) {
        use loof_settings_model::route::LibraryTab;

        let route = Route::new(Element::Library {
            tab: LibraryTab::Themes,
            item: None,
        });
        self.with(|shell, _, cx| shell.navigate(route, cx));
        self.sleep(Duration::from_millis(500)).await;
        let caret = self.with(|shell, _, cx| shell.library.search.read(cx).caret_bounds());
        let Some(caret) = caret else {
            self.check(
                "a click in the Library search field, then real characters, type the text",
                false,
                "the search field was not drawn",
            );
            return;
        };
        // Well to the right of the placeholder: the click puts the caret at the end of the text.
        let (x, y) = (f32::from(caret.left()) + 60., f32::from(caret.center().y));
        self.mouse(WM_MOUSEMOVE, 0, x, y);
        self.sleep(Duration::from_millis(100)).await;
        self.mouse(WM_LBUTTONDOWN, 1, x, y);
        self.mouse(WM_LBUTTONUP, 0, x, y);
        self.sleep(Duration::from_millis(250)).await;
        let focused = self.with(|shell, window, cx| {
            use gpui::Focusable as _;
            shell.library.search.focus_handle(cx).is_focused(window)
        });
        let hwnd = self.hwnd();
        for letter in ['x', 'y', 'z'] {
            // SAFETY: message sent to the window of this process from its UI thread, outside any
            // borrow of the application (like the mouse messages above).
            unsafe {
                SendMessageW(
                    hwnd,
                    WM_CHAR,
                    Some(WPARAM(letter as usize)),
                    Some(LPARAM(1)),
                );
            }
            self.sleep(Duration::from_millis(250)).await;
        }
        let field = self.with(|shell, _, cx| shell.library.search.read(cx).value().to_owned());
        self.check(
            "a click in the Library search field, then real characters, type the text",
            focused && field == "xyz",
            format!("focused {focused}, field {field:?}"),
        );
        self.with(|shell, _, cx| {
            shell
                .library
                .search
                .update(cx, |input, cx| input.set_value("", cx));
        });
    }

    // -- mouse: Previous / Next ----------------------------------------------------------

    /// `WM_XBUTTON*` posted to the window: the real Win32 path of a side mouse button.
    async fn side_button(&mut self, button: u16) {
        let hwnd = self.hwnd();
        // The cursor is in the client area (the corner of the window, far from any button).
        let position = (400_i32 | (300_i32 << 16)) as isize;
        let wparam = WPARAM(usize::from(button) << 16);
        // SAFETY: messages sent to the window of this process from its UI thread, outside any
        // borrow of the application (like `WM_CLOSE` of the shell test).
        unsafe {
            SendMessageW(hwnd, WM_XBUTTONDOWN, Some(wparam), Some(LPARAM(position)));
            SendMessageW(hwnd, WM_XBUTTONUP, Some(wparam), Some(LPARAM(position)));
        }
        self.sleep(Duration::from_millis(250)).await;
    }

    fn current(&mut self) -> Route {
        self.with(|shell, _, _| shell.settings.router().current().clone())
    }

    async fn mouse_navigation(&mut self) {
        let overview = Route::new(Element::Overview);
        let advanced = Route::new(Element::Advanced);
        // A page that stays as it is.
        let library = Route::new(Element::Library {
            tab: LibraryTab::Themes,
            item: None,
        });
        self.with(|shell, _, cx| {
            shell.navigate(overview.clone(), cx);
            shell.navigate(library.clone(), cx);
            shell.navigate(advanced.clone(), cx);
        });
        self.sleep(Duration::from_millis(300)).await;

        self.side_button(XBUTTON1).await;
        let back = self.current();
        self.side_button(XBUTTON1).await;
        let back_twice = self.current();
        self.side_button(XBUTTON2).await;
        let forward = self.current();
        self.check(
            "mouse Back (XBUTTON1) goes back, Forward (XBUTTON2) goes forward",
            back == library && back_twice == overview && forward == library,
            format!("{back:?} / {back_twice:?} / {forward:?}"),
        );

        // At the ends of the history: nothing moves, nothing breaks.
        self.side_button(XBUTTON2).await;
        self.side_button(XBUTTON2).await;
        let end = self.current();
        let can_forward = self.with(|shell, _, _| shell.can_go_forward());
        self.check(
            "at the end of the history Forward does nothing",
            end == advanced && !can_forward,
            format!("{end:?}"),
        );

        // Behind the recap sheet that a window close opens, the side buttons do not navigate (it
        // needs a draft to review).
        self.with(|shell, _, cx| shell.navigate(overview.clone(), cx));
        self.with(|shell, _, cx| {
            shell.navigate(library.clone(), cx);
            shell.edit_param("dock.frame.radius.top-left", "40px", cx);
            shell.open_close_prompt(cx);
        });
        self.sleep(Duration::from_millis(300)).await;
        self.side_button(XBUTTON1).await;
        let behind = self.current();
        self.with(|shell, window, cx| {
            shell.cancel_close(window, cx);
            shell.discard_all(cx);
        });
        self.check(
            "behind a modal dialog the side buttons do nothing",
            behind == library,
            format!("{behind:?}"),
        );
    }
}

// -- control width --------------------------------------------------------------------

/// The rectangles recorded by the probe, (x, width) in logical pixels, per control.
type Measures = BTreeMap<String, (f32, f32)>;

const MAGNIFICATION: &str = "gloof-dock-organic-motion";
/// The scale of its wave, the number setting whose slider the layout checks measure.
const SCALE: &str = "magnification_scale";

impl Run<'_> {
    /// Lets GPUI repaint (the probe fills up at every frame).
    async fn frames(&mut self) {
        self.sleep(Duration::from_millis(350)).await;
    }

    /// What the probe measured, for the controls whose name contains `filter`.
    fn measured(&self, filter: &str) -> Measures {
        probe::snapshot()
            .into_iter()
            .filter(|(name, _)| name.contains(filter))
            .map(|(name, bounds)| {
                (
                    name,
                    (f32::from(bounds.origin.x), f32::from(bounds.size.width)),
                )
            })
            .collect()
    }

    /// What the probe measured for `filter` once the control is drawn: a page that was just opened
    /// takes a few frames to build.
    async fn measured_once_drawn(&mut self, filter: &str) -> Measures {
        for _ in 0..10 {
            let measured = self.measured(filter);
            if !measured.is_empty() {
                return measured;
            }
            self.frames().await;
        }
        self.measured(filter)
    }

    /// Same controls, same `x` and same widths (to within half a pixel).
    fn same(a: &Measures, b: &Measures) -> bool {
        !a.is_empty()
            && a.len() == b.len()
            && a.iter().all(|(name, (x, w))| {
                b.get(name)
                    .is_some_and(|(bx, bw)| (x - bx).abs() < 0.5 && (w - bw).abs() < 0.5)
            })
    }

    /// A mouse message posted to the window, at a point in logical pixels of the window.
    fn mouse(&mut self, message: u32, buttons: usize, x: f32, y: f32) {
        let hwnd = self.hwnd();
        let scale = self.with(|_, window, _| window.scale_factor());
        let (px, py) = ((x * scale) as i32, (y * scale) as i32);
        let position = ((py << 16) | (px & 0xffff)) as isize;
        // SAFETY: messages sent to the window of this process from its UI thread, outside any
        // borrow of the application.
        unsafe {
            SendMessageW(hwnd, message, Some(WPARAM(buttons)), Some(LPARAM(position)));
        }
    }

    /// Drags the track of a slider (press, drag by `fractions` of the track, release) and
    /// returns, for each step, the measured controls (`filter`).
    async fn drag_slider(&mut self, track: &str, filter: &str, fractions: &[f32]) -> Vec<Measures> {
        const MK_LBUTTON: usize = 1;
        let Some((x, y, width, height)) = probe::snapshot()
            .into_iter()
            .find(|(name, _)| name.contains(track) && name.starts_with("slider"))
            .map(|(_, b)| {
                (
                    f32::from(b.origin.x),
                    f32::from(b.origin.y),
                    f32::from(b.size.width),
                    f32::from(b.size.height),
                )
            })
        else {
            return Vec::new();
        };
        let at = |fraction: f32| (x + 7. + fraction * (width - 14.), y + height / 2.);
        let (hx, hy) = at(fractions[0]);
        self.mouse(WM_MOUSEMOVE, 0, hx, hy);
        self.frames().await;
        self.mouse(WM_LBUTTONDOWN, MK_LBUTTON, hx, hy);
        self.frames().await;
        let mut steps = vec![self.measured(filter)];
        for fraction in &fractions[1..] {
            let (mx, my) = at(*fraction);
            self.mouse(WM_MOUSEMOVE, MK_LBUTTON, mx, my);
            self.frames().await;
            steps.push(self.measured(filter));
        }
        self.mouse(WM_LBUTTONUP, 0, hx, hy);
        self.frames().await;
        steps.push(self.measured(filter));
        steps
    }

    fn all_same(baseline: &Measures, steps: &[Measures]) -> bool {
        steps.iter().all(|step| Self::same(baseline, step))
    }

    /// Carve's column is the window for the Effect and the Look: the shell takes its compact render
    /// branch (the window is not switched), and goes back to full Settings for the Advanced page.
    fn carve_column(&mut self, selection: Selection) {
        self.with(|shell, window, cx| {
            shell.set_mode(Mode::Compact);
            window.focus(&shell.root_focus);
            shell.carve.select(selection);
            cx.notify();
        });
    }

    async fn layout(&mut self) {
        probe::start();
        self.layout_effects().await;
        self.layout_theme().await;
        self.with(|shell, _, cx| {
            shell.set_mode(Mode::Full);
            cx.notify();
        });
        self.layout_advanced().await;
        probe::stop();
    }

    // The page of an Effect in Carve: the row of a setting shows "Reset" when the value is explicit.
    async fn layout_effects(&mut self) {
        probe::clear();
        self.carve_column(Selection::new(Object::effect(MAGNIFICATION)));
        // The scale hangs under its choice, folded with the others: unfolded first.
        self.with(|shell, _, cx| {
            shell.carve.options.effect_open = Some("magnification".to_owned());
            cx.notify();
        });
        self.measured_once_drawn(SCALE).await;
        // As the page reads it: the Theme's view of an Effect it carries.
        let explicit_state = |run: &mut Self| {
            run.with(|shell, _, _| {
                let catalog = shell.settings.effects_catalog();
                catalog.effect(MAGNIFICATION).is_some_and(|effect| {
                    shell
                        .settings
                        .effect_assignment(effect)
                        .has_value(None, SCALE)
                })
            })
        };
        // A value of its own first, written where the page writes it (the Theme): "Reset" shows.
        self.with(|shell, _, cx| {
            shell.edit_effects(cx, |draft| {
                draft.set_parameter(MAGNIFICATION, None, SCALE, json!(2.5));
            })
        });
        self.frames().await;
        let explicit = explicit_state(self);
        let with_reset = self.measured(SCALE);
        self.with(|shell, _, cx| {
            shell.edit_effects(cx, |draft| {
                draft.clear_parameter(MAGNIFICATION, None, SCALE);
            })
        });
        self.frames().await;
        let cleared = explicit_state(self);
        let without_reset = self.measured(SCALE);
        self.check(
            "Effects: the slider keeps its width whether « Reset » shows or not",
            explicit && !cleared && Self::same(&with_reset, &without_reset),
            format!("explicit {explicit}->{cleared}, {with_reset:?} / {without_reset:?}"),
        );
        // The drag, from the default to a value of its own and beyond: "Reset" appears mid-drag.
        let out = self
            .drag_slider("motion-magnification_scale", SCALE, &[0.5, 0.75, 0.95])
            .await;
        let explicit_out = explicit_state(self);
        // Then back onto the default: "Reset" disappears under the mouse.
        let back = self
            .drag_slider("motion-magnification_scale", SCALE, &[0.95, 0.7, 0.5])
            .await;
        let explicit_back = explicit_state(self);
        self.check(
            "Effects: dragging the slider past and back to the default never resizes the control",
            !out.is_empty()
                && !back.is_empty()
                && explicit_out
                && Self::all_same(&without_reset, &out)
                && Self::all_same(&without_reset, &back),
            format!(
                "{}+{} steps, explicit after the first drag {explicit_out}, after the return {explicit_back}",
                out.len(),
                back.len()
            ),
        );
    }

    // The Look face of Carve: the marks of a value of its own appear when it differs from what it
    // inherits, and go when it comes back to it.
    async fn layout_theme(&mut self) {
        probe::clear();
        let frame = self.with(|shell, _, _| {
            let mut selection = shell.look_object_selection("dock");
            selection.descend_part("dock.frame");
            selection
        });
        self.carve_column(frame);
        let baseline = self.measured_once_drawn("dock.frame.margin.bottom").await;
        let keys: Vec<String> = baseline.keys().cloned().collect();
        self.with(|shell, _, cx| {
            shell.look_write("dock.frame.margin.bottom", "12px", cx);
            shell.look_commit("dock.frame.margin.bottom", cx);
        });
        self.frames().await;
        let edited = self.measured("dock.frame.margin.bottom");
        let unsaved = self.with(|shell, _, _| shell.settings.has_pending_changes());
        self.check(
            "Look: the margin slider keeps its width once the value is unsaved",
            unsaved && Self::same(&baseline, &edited),
            format!("{keys:?}: {baseline:?} / {edited:?}"),
        );
        let steps = self
            .drag_slider(
                "dock.frame.margin.bottom",
                "dock.frame.margin.bottom",
                &[0.8, 0.5, 0.05, 0.9, 0.05],
            )
            .await;
        self.check(
            "Look: dragging the margin back to the inherited value and beyond never resizes it",
            Self::all_same(&baseline, &steps),
            format!("{} steps", steps.len()),
        );
        self.with(|shell, _, cx| shell.discard_all(cx));
        self.frames().await;
        let undone = self.measured("dock.frame.margin.bottom");
        self.check(
            "Look: discarding the draft leaves the same width",
            Self::same(&baseline, &undone),
            format!("{undone:?}"),
        );
    }

    // Advanced: the controls keep their place when a value leaves its default. They live in the
    // Windows part, which opens first (the page shows one part at a time).
    async fn layout_advanced(&mut self) {
        probe::clear();
        self.with(|shell, _, cx| {
            shell.navigate(Route::new(Element::Advanced), cx);
            shell.pick_advanced_section("windows", None, cx);
        });
        self.frames().await;
        self.frames().await;
        let before = self.measured("advanced ");
        self.with(|shell, _, cx| {
            shell.edit_param("behavior.hide-taskbar", "true", cx);
            shell.edit_param("behavior.fullscreen-saving", "standby", cx);
        });
        self.frames().await;
        let after = self.measured("advanced ");
        self.check(
            "Advanced: the controls keep their width whether a value is the default or not",
            Self::same(&before, &after),
            format!("{} controls measured", before.len()),
        );
        self.with(|shell, _, cx| shell.discard_all(cx));
    }
}
