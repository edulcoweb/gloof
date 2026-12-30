//! Automatic test of the blocking prerequisites, in the real window: on demand through
//! `LOOF_SETTINGS_GPUI_SELFTEST=<report file>`, it opens the Gates page, replays keystrokes, mouse
//! wheel gestures and IME calls, writes a JSON report and exits (code 1 if a
//! check fails).
//!
//! What this test proves, and what it does not:
//!
//! - the keystrokes go through `Window::dispatch_keystroke` (GPUI keyboard, `KeyBinding`, actions,
//!   input handler registered at paint), or through real Win32 messages (`WM_KEYDOWN`,
//!   `WM_CHAR`) sent to the HWND;
//! - the IME is played at two levels: the calls GPUI makes to the field (`replace_and_mark_text…`,
//!   the same as those of `WM_IME_COMPOSITION`), and the real `WM_IME_STARTCOMPOSITION`, whose
//!   composition-window position set by GPUI in the IMM context is read back;
//! - it does not replace a real IME (Japanese, Korean) nor the emoji panel: none is installed on
//!   the test machines, and installing one would modify the system settings. The final validation
//!   is done by the user.

use std::time::Duration;

use gpui::{
    App, AppContext, AsyncApp, ClipboardItem, Entity, EntityInputHandler, Focusable, Keystroke,
    Pixels, Window, WindowHandle,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde_json::{Value, json};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::Input::Ime::{
    CFS_POINT, COMPOSITIONFORM, ImmGetCompositionWindow, ImmGetContext, ImmReleaseContext,
    ImmSetCompositionWindow,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SendMessageW, WM_CHAR, WM_IME_STARTCOMPOSITION, WM_KEYDOWN, WM_MOUSEWHEEL,
};

use crate::app::{DevPage, Shell};
use crate::gates::Gates;

/// Time left to GPUI to paint and register the input handler after a gesture.
const SETTLE: Duration = Duration::from_millis(90);

/// Freezes the Gates page in a demonstration state, for the screenshots
/// (`LOOF_SETTINGS_GPUI_DEMO`: see `Gates::apply_demo`).
pub fn apply_demo_if_requested(handle: WindowHandle<Shell>, cx: &mut App) {
    let Ok(name) = std::env::var("LOOF_SETTINGS_GPUI_DEMO") else {
        return;
    };
    cx.spawn(async move |cx| {
        // After the first frames: the field must have been painted once.
        cx.background_executor()
            .timer(Duration::from_millis(1200))
            .await;
        let _ = handle.update(cx, |root, window, cx| {
            root.show_dev(Some(DevPage::Gates), window, cx);
            root.gates
                .update(cx, |gates, cx| gates.apply_demo(&name, window, cx));
        });
    })
    .detach();
}

/// Writes the state of field A to a file every 400 ms (`LOOF_SETTINGS_GPUI_DUMP`), for the
/// tests driven from outside (emoji panel).
pub fn dump_if_requested(handle: WindowHandle<Shell>, cx: &mut App) {
    let Ok(path) = std::env::var("LOOF_SETTINGS_GPUI_DUMP") else {
        return;
    };
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            let state = handle.update(cx, |root, window, cx| {
                let gates = root.gates.read(cx);
                let buffer = gates.text_a.read(cx).buffer();
                json!({
                    "field_a": buffer.content(),
                    "selection": [buffer.selection().start, buffer.selection().end],
                    "marked": buffer.marked().map(|marked| [marked.start, marked.end]),
                    "focused": gates.focused_name(window, cx),
                })
            });
            match state {
                Ok(state) => {
                    let _ = std::fs::write(&path, state.to_string());
                }
                Err(_) => break,
            }
        }
    })
    .detach();
}

pub fn spawn_if_requested(handle: WindowHandle<Shell>, cx: &mut App) {
    let Ok(report_path) = std::env::var("LOOF_SETTINGS_GPUI_SELFTEST") else {
        return;
    };
    cx.spawn(async move |cx| {
        // First frames and connection to the core (if there is one).
        cx.background_executor()
            .timer(Duration::from_millis(1500))
            .await;
        let mut harness = Harness {
            handle,
            cx,
            steps: Vec::new(),
        };
        let extra = run(&mut harness).await;
        let failed = harness
            .steps
            .iter()
            .filter(|step| !step["ok"].as_bool().unwrap_or(false))
            .count();
        let report = json!({
            "passed": failed == 0,
            "failed": failed,
            "steps": harness.steps,
            "extra": extra,
        });
        let _ = std::fs::write(
            &report_path,
            serde_json::to_string_pretty(&report).unwrap_or_default(),
        );
        eprintln!(
            "[loof-settings] selftest: {} step(s), {failed} failed, report {report_path}",
            harness.steps.len()
        );
        let _ = harness.cx.update(|cx| cx.quit());
        std::process::exit(if failed == 0 { 0 } else { 1 });
    })
    .detach();
}

struct Harness<'a> {
    handle: WindowHandle<Shell>,
    cx: &'a mut AsyncApp,
    steps: Vec<Value>,
}

impl Harness<'_> {
    /// Runs `f` in the window, on the Gates page. The root view is not borrowed: a simulated
    /// keystroke can paint the window, hence render the root view.
    fn with<R>(&mut self, f: impl FnOnce(&Entity<Gates>, &mut Window, &mut App) -> R) -> R {
        let root = self.handle.entity(self.cx).expect("the window is open");
        self.cx
            .update_window(self.handle.into(), move |_, window, cx| {
                let gates = root.read(cx).gates.clone();
                f(&gates, window, cx)
            })
            .expect("the window is open")
    }

    async fn settle(&mut self) {
        self.cx.background_executor().timer(SETTLE).await;
    }

    /// Types a key (`Keystroke::parse` syntax) then lets GPUI digest.
    async fn key(&mut self, keystroke: &str) {
        let parsed = Keystroke::parse(keystroke).expect("valid keystroke");
        self.with(|_, window, cx| window.dispatch_keystroke(parsed, cx));
        self.settle().await;
    }

    async fn keys(&mut self, keystrokes: &[&str]) {
        for keystroke in keystrokes {
            self.key(keystroke).await;
        }
    }

    fn check(&mut self, name: &str, ok: bool, detail: impl Into<String>) {
        let detail = detail.into();
        eprintln!(
            "[selftest] {} {name}: {detail}",
            if ok { "ok  " } else { "FAIL" }
        );
        self.steps
            .push(json!({"name": name, "ok": ok, "detail": detail}));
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

    fn focused(&mut self) -> &'static str {
        self.with(|gates, window, cx| gates.read(cx).focused_name(window, cx))
    }

    fn field_a(
        &mut self,
    ) -> (
        String,
        std::ops::Range<usize>,
        Option<std::ops::Range<usize>>,
    ) {
        self.with(|gates, _, cx| {
            let input = gates.read(cx).text_a.read(cx);
            let buffer = input.buffer();
            (
                buffer.content().to_owned(),
                buffer.selection(),
                buffer.marked(),
            )
        })
    }
}

async fn run(h: &mut Harness<'_>) -> Value {
    // The clipboard is the user's: we give it back as we found it.
    let saved_clipboard = h.with(|_, _, cx| cx.read_from_clipboard().and_then(|item| item.text()));

    h.handle
        .update(h.cx, |root, window, cx| {
            root.show_dev(Some(DevPage::Gates), window, cx);
        })
        .expect("the window is open");
    h.settle().await;

    tab_order(h).await;
    activation_keys(h).await;
    list_keyboard(h).await;
    text_editing(h).await;
    ime_handler_calls(h).await;
    win32_messages(h).await;
    wheel_scroll(h).await;
    let bench = scroll_bench(h).await;

    if let Some(text) = &saved_clipboard {
        h.with(|_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(text.clone())));
    }
    json!({ "scroll_bench": bench, "clipboard_restored": saved_clipboard.is_some() })
}

/// Prerequisite 2: Tab and Shift+Tab in visual order, looping.
async fn tab_order(h: &mut Harness<'_>) {
    const FORWARD: [&str; 9] = [
        "back",
        "field A",
        "field B",
        "Alpha",
        "Beta",
        "Gamma",
        "benchmark",
        "list",
        "back",
    ];
    h.with(|gates, window, cx| gates.read(cx).focus_first(window));
    h.settle().await;
    let mut seen = vec![h.focused()];
    for _ in 1..FORWARD.len() {
        h.key("tab").await;
        seen.push(h.focused());
    }
    h.check(
        "tab walks the controls in visual order",
        seen == FORWARD,
        format!("{seen:?}"),
    );

    let mut back = vec![h.focused()];
    for _ in 1..FORWARD.len() {
        h.key("shift-tab").await;
        back.push(h.focused());
    }
    let mut expected = FORWARD.to_vec();
    expected.reverse();
    h.check(
        "shift+tab walks them backwards",
        back == expected,
        format!("{back:?}"),
    );
}

/// Prerequisite 2: Enter, Space, Esc.
async fn activation_keys(h: &mut Harness<'_>) {
    h.with(|gates, window, cx| window.focus(&gates.read(cx).targets[0].clone()));
    h.settle().await;
    h.key("enter").await;
    h.key("space").await;
    let activations = h.with(|gates, _, cx| gates.read(cx).activations);
    h.check(
        "enter and space press the focused button",
        activations == [2, 0, 0],
        format!("{activations:?}"),
    );

    let escapes_before = h.with(|gates, _, cx| gates.read(cx).escapes);
    h.key("escape").await;
    let escapes = h.with(|gates, _, cx| gates.read(cx).escapes);
    h.check(
        "escape on a button reaches the page as the Cancel action",
        escapes == escapes_before + 1,
        format!("{escapes_before} -> {escapes}"),
    );

    // In a field, Space is written and Esc is taken by the field.
    h.with(|gates, window, cx| {
        let input = gates.read(cx).text_b.clone();
        input.update(cx, |input, cx| input.set_value("", cx));
        input.read(cx).focus(window);
    });
    h.settle().await;
    h.keys(&["a", "space", "b"]).await;
    h.key("escape").await;
    let (text, escapes_after, activations_after) = h.with(|gates, _, cx| {
        let gates = gates.read(cx);
        (
            gates.text_b.read(cx).value().to_owned(),
            gates.escapes,
            gates.activations,
        )
    });
    h.check(
        "space types a space in a field and escape stays in the field",
        text == "a b" && escapes_after == escapes && activations_after == [2, 0, 0],
        format!("text {text:?}, escapes {escapes_after}"),
    );
}

/// Prerequisite 2: arrows in the list; prerequisite 3: the selection stays visible.
async fn list_keyboard(h: &mut Harness<'_>) {
    h.with(|gates, window, cx| window.focus(&gates.read(cx).list.focus_handle(cx)));
    h.settle().await;
    h.keys(&["down", "down", "down", "up"]).await;
    let selected = h.with(|gates, _, cx| gates.read(cx).list.read(cx).selected());
    h.check(
        "arrows move the list selection (first Down picks row 0)",
        selected == Some(1),
        format!("{selected:?}"),
    );

    h.key("pagedown").await;
    let after_page = h.with(|gates, _, cx| gates.read(cx).list.read(cx).selected());
    h.check(
        "page down jumps by the visible row count",
        after_page.is_some_and(|row| row > 5),
        format!("{after_page:?}"),
    );

    h.key("end").await;
    h.settle().await;
    let (selected, visible, count) = h.with(|gates, _, cx| {
        let list = gates.read(cx).list.read(cx);
        (list.selected(), list.visible_range(), list.count())
    });
    h.check(
        "end selects the last row and scrolls it into view",
        selected == Some(count - 1) && visible.contains(&(count - 1)),
        format!("selected {selected:?}, visible {visible:?}, count {count}"),
    );

    h.key("home").await;
    h.settle().await;
    let (selected, visible) = h.with(|gates, _, cx| {
        let list = gates.read(cx).list.read(cx);
        (list.selected(), list.visible_range())
    });
    h.check(
        "home goes back to the first row",
        selected == Some(0) && visible.contains(&0),
        format!("selected {selected:?}, visible {visible:?}"),
    );

    h.key("enter").await;
    let activated = h.with(|gates, _, cx| gates.read(cx).activated_row);
    h.check(
        "enter activates the selected row",
        activated == Some(0),
        format!("{activated:?}"),
    );
}

/// Prerequisite 1: editing, selection, clipboard, words.
async fn text_editing(h: &mut Harness<'_>) {
    h.with(|gates, window, cx| {
        let input = gates.read(cx).text_a.clone();
        input.update(cx, |input, cx| input.set_value("", cx));
        input.read(cx).focus(window);
    });
    h.settle().await;
    h.keys(&["f", "o", "o", "space", "b", "a", "r"]).await;
    let (text, ..) = h.field_a();
    h.check("typing inserts text", text == "foo bar", text);

    h.key("ctrl-left").await;
    let (_, selection, _) = h.field_a();
    h.check(
        "ctrl+left jumps to the start of the word",
        selection == (4..4),
        format!("{selection:?}"),
    );

    h.key("ctrl-backspace").await;
    let (text, ..) = h.field_a();
    h.check(
        "ctrl+backspace deletes the word before",
        text == "bar",
        text,
    );

    h.keys(&["home", "shift-right", "shift-right"]).await;
    let (_, selection, _) = h.field_a();
    h.check(
        "shift+arrows select",
        selection == (0..2),
        format!("{selection:?}"),
    );

    h.key("ctrl-x").await;
    let (text, ..) = h.field_a();
    let clipboard = h.with(|_, _, cx| cx.read_from_clipboard().and_then(|item| item.text()));
    h.check(
        "ctrl+x cuts to the clipboard",
        text == "r" && clipboard.as_deref() == Some("ba"),
        format!("text {text:?}, clipboard {clipboard:?}"),
    );

    h.keys(&["home", "ctrl-v"]).await;
    let (text, ..) = h.field_a();
    h.check("ctrl+v pastes", text == "bar", text);

    h.keys(&["ctrl-a", "ctrl-c", "end", "ctrl-v"]).await;
    let (text, ..) = h.field_a();
    let clipboard = h.with(|_, _, cx| cx.read_from_clipboard().and_then(|item| item.text()));
    h.check(
        "ctrl+a selects all, ctrl+c copies",
        text == "barbar" && clipboard.as_deref() == Some("bar"),
        format!("text {text:?}, clipboard {clipboard:?}"),
    );

    h.keys(&["ctrl-a", "a->é", "s->世"]).await;
    let (text, ..) = h.field_a();
    h.check("accented and CJK characters type", text == "é世", text);

    // Multi-line paste: a single line as output.
    h.with(|_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string("one\r\ntwo\nthree".into())));
    h.keys(&["ctrl-a", "ctrl-v"]).await;
    let (text, ..) = h.field_a();
    h.check(
        "a multi-line paste becomes one line",
        text == "one two three",
        text,
    );
}

/// Prerequisite 1: the calls GPUI makes to the field during a composition (`WM_IME_COMPOSITION`).
async fn ime_handler_calls(h: &mut Harness<'_>) {
    h.with(|gates, window, cx| {
        let input = gates.read(cx).text_a.clone();
        input.update(cx, |input, cx| input.set_value("ab", cx));
        input.read(cx).focus(window);
    });
    h.keys(&["home", "right"]).await;

    // "kyou" -> きょう -> 今日.
    let observed = h.with(|gates, window, cx| {
        let input = gates.read(cx).text_a.clone();
        let mut trace = Vec::new();
        input.update(cx, |input, cx| {
            input.replace_and_mark_text_in_range(None, "k", Some(1..1), window, cx);
            trace.push((
                "mark k",
                input.value().to_owned(),
                input.marked_text_range(window, cx),
            ));
            input.replace_and_mark_text_in_range(None, "きょう", Some(3..3), window, cx);
            trace.push((
                "mark きょう",
                input.value().to_owned(),
                input.marked_text_range(window, cx),
            ));
            input.replace_and_mark_text_in_range(None, "今日", Some(2..2), window, cx);
            trace.push((
                "convert",
                input.value().to_owned(),
                input.marked_text_range(window, cx),
            ));
            input.replace_text_in_range(None, "今日", window, cx);
            trace.push((
                "commit",
                input.value().to_owned(),
                input.marked_text_range(window, cx),
            ));
        });
        trace
    });
    let expected = [
        ("mark k", "akb", Some(1..2)),
        ("mark きょう", "aきょうb", Some(1..4)),
        ("convert", "a今日b", Some(1..3)),
        ("commit", "a今日b", None),
    ];
    let ok = observed.len() == expected.len()
        && observed
            .iter()
            .zip(expected.iter())
            .all(|(got, want)| got.0 == want.0 && got.1 == want.1 && got.2 == want.2);
    h.check(
        "an IME composition is marked, converted and committed",
        ok,
        format!("{observed:?}"),
    );

    // Cancellation (`lparam == 0` on the Windows side) then emoji panel text.
    let (cancelled, emoji) = h.with(|gates, window, cx| {
        let input = gates.read(cx).text_a.clone();
        input.update(cx, |input, cx| {
            input.replace_and_mark_text_in_range(None, "か", Some(1..1), window, cx);
            input.replace_text_in_range(None, "", window, cx);
            let cancelled = input.value().to_owned();
            input.replace_text_in_range(None, "🙂", window, cx);
            (cancelled, input.value().to_owned())
        })
    });
    h.check(
        "a cancelled composition leaves no text; an emoji commits as plain text",
        cancelled == "a今日b" && emoji == "a今日🙂b",
        format!("{cancelled:?} / {emoji:?}"),
    );
}

/// Real Win32 messages: `WM_KEYDOWN`, `WM_CHAR` (surrogate pair) and
/// `WM_IME_STARTCOMPOSITION` with a read back of the composition window position.
async fn win32_messages(h: &mut Harness<'_>) {
    let hwnd = h.hwnd();

    // Real Tab: the Win32 keyboard up to the `FocusNext` action, without subclassing.
    h.with(|gates, window, cx| gates.read(cx).focus_first(window));
    h.settle().await;
    // SAFETY: SendMessageW on the HWND of this thread's window; the message is handled
    // synchronously by GPUI's window handler, outside any borrow of the application.
    unsafe {
        SendMessageW(
            hwnd,
            WM_KEYDOWN,
            Some(WPARAM(0x09)),
            Some(LPARAM(0x000F_0001)),
        );
    }
    h.settle().await;
    let focused = h.focused();
    h.check(
        "a real WM_KEYDOWN(VK_TAB) moves the focus through GPUI's action",
        focused == "field A",
        focused,
    );

    // Real characters in field A: "é" then 🙂 as a surrogate pair.
    h.with(|gates, window, cx| {
        let input = gates.read(cx).text_a.clone();
        input.update(cx, |input, cx| input.set_value("", cx));
        input.read(cx).focus(window);
    });
    h.settle().await;
    let emoji: Vec<u16> = "🙂".encode_utf16().collect();
    // SAFETY: see above.
    unsafe {
        SendMessageW(hwnd, WM_CHAR, Some(WPARAM('é' as usize)), Some(LPARAM(1)));
        for unit in &emoji {
            SendMessageW(
                hwnd,
                WM_CHAR,
                Some(WPARAM(usize::from(*unit))),
                Some(LPARAM(1)),
            );
        }
    }
    h.settle().await;
    let (text, ..) = h.field_a();
    h.check(
        "real WM_CHAR messages type é and a surrogate-pair emoji",
        text == "é🙂",
        text,
    );

    // Composition window anchored to the cursor: we launch `WM_IME_STARTCOMPOSITION` and read back
    // the position GPUI set through `ImmSetCompositionWindow`. Two texts of different lengths: the
    // position must follow the cursor.
    let mut points = Vec::new();
    for text in ["Hi", "Hello world, a longer text"] {
        h.with(|gates, _, cx| {
            let input = gates.read(cx).text_a.clone();
            input.update(cx, |input, cx| input.set_value(text, cx));
        });
        h.settle().await;
        h.settle().await;
        let (caret, scale) = h.with(|gates, window, cx| {
            (
                gates.read(cx).text_a.read(cx).caret_bounds(),
                window.scale_factor(),
            )
        });
        // Reset of the position, so that only the simulated composition can set it.
        reset_composition_window(hwnd);
        // SAFETY: see above.
        unsafe {
            SendMessageW(
                hwnd,
                WM_IME_STARTCOMPOSITION,
                Some(WPARAM(0)),
                Some(LPARAM(0)),
            );
        }
        let anchored = read_composition_window(hwnd);
        match (caret, anchored) {
            (Some(caret), Ok(form)) => {
                // GPUI places the point at the cursor's x and at mid-height of the field, in
                // physical pixels.
                let expected_x = (f32::from(caret.origin.x) * scale) as i32;
                let expected_y = (f32::from(caret.origin.y) * scale) as i32
                    + (f32::from(caret.size.height) * scale) as i32 / 2;
                let ok = form.dwStyle == CFS_POINT
                    && (form.ptCurrentPos.x - expected_x).abs() <= 1
                    && (form.ptCurrentPos.y - expected_y).abs() <= 1;
                points.push(form.ptCurrentPos.x);
                h.check(
                    &format!("WM_IME_STARTCOMPOSITION anchors the composition window at the caret ({text:?})"),
                    ok,
                    format!(
                        "IME point ({}, {}) px, caret expects ({expected_x}, {expected_y}), scale {scale}",
                        form.ptCurrentPos.x, form.ptCurrentPos.y
                    ),
                );
            }
            (caret, anchored) => h.check(
                &format!(
                    "WM_IME_STARTCOMPOSITION anchors the composition window at the caret ({text:?})"
                ),
                false,
                format!("caret {caret:?}, IMM {anchored:?}"),
            ),
        }
    }
    h.check(
        "the composition window follows the caret as the text grows",
        points.len() == 2 && points[1] > points[0] + 20,
        format!("x positions {points:?}"),
    );
}

/// Places the composition window at the origin (outside any field) before a test.
fn reset_composition_window(hwnd: HWND) {
    // SAFETY: IMM context of this thread's HWND, released before returning.
    unsafe {
        let context = ImmGetContext(hwnd);
        if context.is_invalid() {
            return;
        }
        let form = COMPOSITIONFORM {
            dwStyle: CFS_POINT,
            ..Default::default()
        };
        let _ = ImmSetCompositionWindow(context, &form);
        let _ = ImmReleaseContext(hwnd, context);
    }
}

fn read_composition_window(hwnd: HWND) -> Result<COMPOSITIONFORM, String> {
    // SAFETY: IMM context of this thread's HWND, released before returning.
    unsafe {
        let context = ImmGetContext(hwnd);
        if context.is_invalid() {
            return Err("no IMM context for the window".into());
        }
        let mut form = COMPOSITIONFORM::default();
        let read = ImmGetCompositionWindow(context, &mut form);
        let _ = ImmReleaseContext(hwnd, context);
        read.ok().map(|()| form).map_err(|error| error.to_string())
    }
}

/// Prerequisite 3: the mouse wheel scrolls the list, in whole notches as well as in small precision
/// touchpad increments (`WM_MOUSEWHEEL` at 30 out of 120).
async fn wheel_scroll(h: &mut Harness<'_>) {
    h.with(|gates, _, cx| {
        let list = gates.read(cx).list.clone();
        list.update(cx, |list, cx| list.set_scroll_top(Pixels::ZERO, cx));
    });
    h.settle().await;
    let hwnd = h.hwnd();
    // In the middle of the right half of the window: the list, in physical pixels then on screen.
    let at = h.with(|_, window, _| {
        let size = window.viewport_size();
        let scale = window.scale_factor();
        POINT {
            x: (f32::from(size.width) * 0.75 * scale) as i32,
            y: (f32::from(size.height) * 0.5 * scale) as i32,
        }
    });
    let mut screen = at;
    // SAFETY: HWND of this thread's window.
    unsafe {
        let _ = ClientToScreen(hwnd, &mut screen);
    }
    for (name, notch, count, minimum) in [
        ("wheel notches (3 x 120)", -120i16, 3, 20.),
        (
            "precision touchpad increments (12 x 30 of 120)",
            -30,
            12,
            20.,
        ),
    ] {
        let before = h.with(|gates, _, cx| f32::from(gates.read(cx).list.read(cx).scroll_top()));
        for _ in 0..count {
            let wparam = usize::from(notch as u16) << 16;
            let lparam = (usize::from(screen.y as u16) << 16) | usize::from(screen.x as u16);
            // SAFETY: synchronous SendMessageW on this thread's HWND, outside any borrow of the
            // application.
            unsafe {
                SendMessageW(
                    hwnd,
                    WM_MOUSEWHEEL,
                    Some(WPARAM(wparam)),
                    Some(LPARAM(lparam as isize)),
                );
            }
            h.settle().await;
        }
        let after = h.with(|gates, _, cx| f32::from(gates.read(cx).list.read(cx).scroll_top()));
        h.check(
            &format!("{name} scroll the list"),
            after - before >= minimum,
            format!("scroll top {before:.0} -> {after:.0} px"),
        );
    }
}

/// Prerequisite 3: five seconds of fast scrolling, frame time and built rows.
async fn scroll_bench(h: &mut Harness<'_>) -> Value {
    h.with(|gates, window, cx| gates.update(cx, |gates, cx| gates.start_bench(window, cx)));
    while h.with(|gates, _, cx| gates.read(cx).is_benching()) {
        h.cx.background_executor()
            .timer(Duration::from_millis(100))
            .await;
    }
    let summary = h.with(|gates, _, cx| gates.read(cx).bench_summary());
    let count = h.with(|gates, _, cx| gates.read(cx).list.read(cx).count());
    // 400 rows, about 20 visible: virtualization holds if the peak of rows built per
    // frame stays far below the total.
    h.check(
        "the list builds only the visible rows while scrolling fast",
        summary.rows_peak > 0 && summary.rows_peak < count / 4,
        format!("peak {} rows per frame out of {count}", summary.rows_peak),
    );
    h.check(
        "the scroll benchmark drew frames",
        summary.frames > 60,
        summary.describe(),
    );
    summary.as_json()
}
