//! The Scratchpad in a real GPUI window, driven in-process.
//!
//! The window is the real one, created hidden and parked left of the whole virtual desktop, shown
//! without activation; keys reach it through `Window::dispatch_keystroke` (the key bindings, the
//! actions and the IME path of a typed character) and pixels are read from its own swap chain
//! (`loof_gpui_kit::capture`), never from the screen. The notes go to a folder of the temporary
//! directory, the clipboard is not touched (no Ctrl+C, X or V here) and the desktop is not used.
//!
//! It opens windows for a few seconds, so it is ignored by default:
//! `cargo test scratchpad_in_a_window -- --ignored`. With `LOOF_SCRATCHPAD_SHOTS=<folder>` it also
//! leaves the images there, to look at.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{Application, Focusable, Keystroke};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetClientRect, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SWP_NOACTIVATE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SetWindowLongPtrW, SetWindowPos, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

use super::*;

/// Puts the hidden window left of the whole virtual desktop, shown without activation.
fn park(window: &Window, size: (f32, f32)) {
    let Some(hwnd) = crate::native::hwnd_of(window) else {
        return;
    };
    let scale = window.scale_factor();
    let (width, height) = (
        (size.0 * scale).round() as i32,
        (size.1 * scale).round() as i32,
    );
    // SAFETY: the window of this process, on its own thread: styles and position only.
    unsafe {
        let hwnd = HWND(hwnd as *mut _);
        let (mut outer, mut client) = (RECT::default(), RECT::default());
        let _ = GetWindowRect(hwnd, &mut outer);
        let _ = GetClientRect(hwnd, &mut client);
        let (width, height) = (
            width + (outer.right - outer.left) - (client.right - client.left),
            height + (outer.bottom - outer.top) - (client.bottom - client.top),
        );
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let style = (style & !(WS_EX_APPWINDOW.0 as isize))
            | WS_EX_TOOLWINDOW.0 as isize
            | WS_EX_NOACTIVATE.0 as isize;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style);
        let _ = SetWindowPos(
            hwnd,
            None,
            GetSystemMetrics(SM_XVIRTUALSCREEN) - width - 4_000,
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            width,
            height,
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW,
        );
    }
}

fn folder(name: &str) -> std::path::PathBuf {
    let folder = std::env::temp_dir().join(format!(
        "loof-scratchpad-window-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

/// Opens a Scratchpad hidden, parked, and painted at least once.
async fn open_parked(cx: &mut gpui::AsyncApp, window_size: (f32, f32)) -> WindowHandle<Scratchpad> {
    let left = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) } as f32 - window_size.0 - 4_300.;
    let at = Bounds::new(
        point(px(left), px(0.)),
        size(px(window_size.0), px(window_size.1)),
    );
    let handle = cx
        .update(|cx| open_with(cx, Some(at), false))
        .ok()
        .flatten()
        .expect("the Scratchpad opens");
    WINDOW.set(Some(handle));
    for _ in 0..2 {
        let _ = handle.update(cx, |_, window, _| park(window, window_size));
        settle(cx).await;
    }
    handle
}

async fn settle(cx: &mut gpui::AsyncApp) {
    cx.background_executor()
        .timer(Duration::from_millis(120))
        .await;
}

/// Presses keys, one frame apart.
async fn press(cx: &mut gpui::AsyncApp, handle: WindowHandle<Scratchpad>, keys: &str) {
    for key in keys.split_whitespace() {
        let keystroke = Keystroke::parse(key).expect("a keystroke");
        // Not `handle.update`: that leases the Scratchpad, which the key handlers update.
        let _ = cx.update_window(handle.into(), |_, window, cx| {
            window.dispatch_keystroke(keystroke, cx)
        });
        settle(cx).await;
    }
}

fn value(cx: &mut gpui::AsyncApp, handle: WindowHandle<Scratchpad>) -> String {
    handle
        .update(cx, |pad, _, cx| pad.notes.read(cx).value().to_owned())
        .expect("the window lives")
}

/// What the keyboard did, as a list of failures (empty when all went well).
#[derive(Default)]
struct Checks(Vec<String>);

impl Checks {
    fn is(&mut self, what: &str, got: impl std::fmt::Debug, wanted: impl std::fmt::Debug) {
        let (got, wanted) = (format!("{got:?}"), format!("{wanted:?}"));
        if got != wanted {
            self.0.push(format!("{what}: got {got}, wanted {wanted}"));
        }
    }
}

#[test]
#[ignore = "opens hidden windows for a few seconds; run with --ignored"]
fn scratchpad_in_a_window() {
    let shots = std::env::var_os("LOOF_SCRATCHPAD_SHOTS").map(std::path::PathBuf::from);
    if let Some(shots) = &shots {
        let _ = std::fs::create_dir_all(shots);
    }
    let notes_folder = folder("notes");
    let notes_file = notes_folder.join("scratchpad.txt");
    notes::use_path(notes_file.clone());
    let checks = Rc::new(RefCell::new(Checks::default()));
    let outcome = checks.clone();
    Application::new().run(move |cx| {
        let registration = loof_gpui_kit::presentation::register().expect("presentation");
        std::mem::forget(registration);
        let notes_file = notes_file.clone();
        let shots = shots.clone();
        let checks = checks.clone();
        cx.spawn(async move |cx| {
            let mut check = Checks::default();
            let shot = |name: &str| shots.as_ref().map(|folder| folder.join(name));
            let handle = open_parked(cx, OPEN_SIZE).await;

            // Empty: the placeholder, no file yet.
            check.is("empty at first", value(cx, handle), "");
            if let Some(target) = shot("scratchpad-381-empty.png") {
                let _ = loof_gpui_kit::capture::capture_to(handle, cx, &target).await;
            }
            check.is("no file before a change", notes_file.exists(), false);

            // Typing: characters go through the IME path, Enter is a line break.
            press(cx, handle, "h e l l o enter w o r l d").await;
            check.is("typed text", value(cx, handle), "hello\nworld");

            // Up and Down keep the column, Home and End are those of the row.
            press(cx, handle, "ctrl-end up").await;
            let cursor = handle
                .update(cx, |pad, _, cx| pad.notes.read(cx).buffer().cursor())
                .unwrap();
            check.is("up from the end of world", cursor, 5);
            press(cx, handle, "home").await;
            let cursor = handle
                .update(cx, |pad, _, cx| pad.notes.read(cx).buffer().cursor())
                .unwrap();
            check.is("home", cursor, 0);
            press(cx, handle, "end down").await;
            let cursor = handle
                .update(cx, |pad, _, cx| pad.notes.read(cx).buffer().cursor())
                .unwrap();
            check.is("down keeps the column", cursor, 11);

            // Select all and replace, then undo and redo.
            press(cx, handle, "ctrl-a x").await;
            check.is("replaced", value(cx, handle), "x");
            press(cx, handle, "ctrl-z").await;
            check.is("undone", value(cx, handle), "hello\nworld");
            press(cx, handle, "ctrl-y").await;
            check.is("redone", value(cx, handle), "x");
            press(cx, handle, "ctrl-z").await;

            // A selection to look at, and Escape that destroys nothing.
            press(cx, handle, "ctrl-end shift-left shift-left shift-left").await;
            press(cx, handle, "escape").await;
            check.is("escape keeps the notes", value(cx, handle), "hello\nworld");
            if let Some(target) = shot("scratchpad-381-text.png") {
                let _ = loof_gpui_kit::capture::capture_to(handle, cx, &target).await;
            }

            // A copied key lands as a line of its own; the caret was not at the end, so it stays.
            let _ = cx.update(|cx| append(cx, "dock.frame.radius"));
            settle(cx).await;
            check.is(
                "appended key",
                value(cx, handle),
                "hello\nworld\ndock.frame.radius\n",
            );
            press(cx, handle, "ctrl-z").await;
            check.is("append is one undo step", value(cx, handle), "hello\nworld");

            // Tab walks the notes, Clear, Close, and Shift+Tab walks back.
            let focus_of = |cx: &mut gpui::AsyncApp| {
                handle
                    .update(cx, |pad, window, cx| {
                        (
                            pad.notes.read(cx).focus_handle(cx).is_focused(window),
                            pad.clear.is_focused(window),
                            pad.close.is_focused(window),
                        )
                    })
                    .unwrap()
            };
            check.is("notes focused at first", focus_of(cx), (true, false, false));
            press(cx, handle, "tab").await;
            check.is("tab to Clear", focus_of(cx), (false, true, false));
            if let Some(target) = shot("scratchpad-381-focus.png") {
                let _ = loof_gpui_kit::capture::capture_to(handle, cx, &target).await;
            }
            press(cx, handle, "tab").await;
            check.is("tab to Close", focus_of(cx), (false, false, true));
            press(cx, handle, "shift-tab").await;
            check.is("shift-tab to Clear", focus_of(cx), (false, true, false));
            check.is("tab inserted nothing", value(cx, handle), "hello\nworld");

            // Enter on Clear empties the notes, the focus returns to them, Ctrl+Z brings them back.
            press(cx, handle, "enter").await;
            check.is("cleared", value(cx, handle), "");
            check.is(
                "focus back in the notes",
                focus_of(cx),
                (true, false, false),
            );
            press(cx, handle, "ctrl-z").await;
            check.is("clear undone", value(cx, handle), "hello\nworld");

            // The notes are written after a pause in the typing.
            cx.background_executor()
                .timer(SAVE_DELAY + Duration::from_millis(400))
                .await;
            check.is(
                "notes on disk",
                std::fs::read_to_string(&notes_file).ok(),
                Some("hello\nworld".to_owned()),
            );

            // Closing writes, and reopening gets the notes back.
            let _ = cx.update(|cx| {
                close(cx);
            });
            settle(cx).await;
            check.is("closed", WINDOW.get().is_none(), true);
            let again = open_parked(cx, OPEN_SIZE).await;
            check.is("notes come back", value(cx, again), "hello\nworld");

            // Keys while closed are ignored.
            let _ = cx.update(|cx| {
                close(cx);
            });
            settle(cx).await;
            let _ = cx.update(|cx| append(cx, "ignored.key"));
            settle(cx).await;
            check.is("nothing opened", WINDOW.get().is_none(), true);
            check.is(
                "file untouched by a closed append",
                std::fs::read_to_string(&notes_file).ok(),
                Some("hello\nworld".to_owned()),
            );

            // The smallest window, with long keys that wrap and notes that scroll.
            let small = open_parked(cx, MIN_SIZE).await;
            let long = "dock.modules.applications.icons.tint-color\n".repeat(12);
            let _ = small.update(cx, |pad, _, cx| {
                pad.notes.update(cx, |notes, cx| notes.set_value(&long, cx));
            });
            settle(cx).await;
            press(cx, small, "ctrl-end").await;
            if let Some(target) = shot("scratchpad-381-small.png") {
                let _ = loof_gpui_kit::capture::capture_to(small, cx, &target).await;
            }
            let _ = cx.update(|cx| {
                close(cx);
            });
            *checks.borrow_mut() = check;
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
    let _ = std::fs::remove_dir_all(&notes_folder);
    let failures = std::mem::take(&mut outcome.borrow_mut().0);
    assert!(
        failures.is_empty(),
        "the Scratchpad misbehaved:\n{}",
        failures.join("\n")
    );
}
