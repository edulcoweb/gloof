//! Does `Change Theme` hold in the window? (`LOOF_SETTINGS_GPUI_THEME_MODAL_SELFTEST=<report.json>`,
//! never active without the variable.) Run it offline and off screen, in a profile of its own:
//! `LOOF_PROFILE=<name>`, `LOOF_SETTINGS_GPUI_OFFLINE=1`, `LOOF_SETTINGS_GPUI_OFFSCREEN=1`.
//!
//! It opens the modal at each size of the full window, then in the compact form, and reads where
//! the card of the dialog was laid out ([`super::theme_modal::ThemeModal::laid_out`]). A size fails
//! when the card stands past the page (the window, less the sidebar of the full form): its title,
//! its cards and its actions were then out of sight and the page looked empty. It fails too when
//! the grid is narrower than one Theme's card at its least width. The
//! exit code is 1 when a size fails.

use std::time::Duration;

use gpui::{App, AsyncApp, WindowHandle};
use loof_settings_model::carve::Selection;
use serde_json::{Value, json};

use super::theme_modal::{CARD_MIN, CARD_MIN_NARROW, DESKTOP, RING};
use crate::app::Shell;
use crate::frame::{self, COMPACT_MIN, COMPACT_SIZE, Mode};

/// The sizes of the full window: near its least, as it opens, the owner's, a large one.
const FULL: [(f32, f32); 5] = [
    (800., 700.),
    (900., 644.),
    (1_130., 890.),
    (1_400., 900.),
    (1_900., 1_000.),
];
/// What the frame of the window takes at most off the size asked.
const FRAME: f32 = 24.;
const SETTLE: Duration = Duration::from_millis(400);

pub fn spawn_if_requested(handle: WindowHandle<Shell>, cx: &mut App) {
    let Ok(path) = std::env::var("LOOF_SETTINGS_GPUI_THEME_MODAL_SELFTEST") else {
        return;
    };
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_secs(2)).await;
        let mut sizes = Vec::new();
        for size in FULL {
            sizes.push(at(handle, Mode::Full, size, cx).await);
        }
        for size in [COMPACT_SIZE, COMPACT_MIN] {
            sizes.push(at(handle, Mode::Compact, size, cx).await);
        }
        let ok = sizes.iter().all(|size| size["ok"] == json!(true));
        let report = json!({ "ok": ok, "sizes": sizes });
        let text = serde_json::to_string_pretty(&report).unwrap_or_default();
        if let Err(error) = std::fs::write(&path, &text) {
            eprintln!("[theme-modal-selftest] report not written: {error}");
            std::process::exit(1);
        }
        eprintln!(
            "[theme-modal-selftest] {}",
            if ok { "OK" } else { "FAILED" }
        );
        std::process::exit(i32::from(!ok));
    })
    .detach();
}

/// Opens the modal afresh in a window of `size` in the form `mode`, and judges what it laid out.
async fn at(handle: WindowHandle<Shell>, mode: Mode, size: (f32, f32), cx: &mut AsyncApp) -> Value {
    let window = handle.update(cx, |shell, window, cx| {
        shell.look_theme_modal_cancel(window, cx);
        shell.set_mode(mode);
        if mode == Mode::Full {
            shell.show_carve_page();
        }
        shell.carve.select(Selection::root());
        cx.notify();
        (shell.frame.hwnd(), window.scale_factor())
    });
    let Ok((hwnd, scale)) = window else {
        return json!({ "ok": false, "error": "no window" });
    };
    // The compact form has rules of its own: no frame, a smaller least size.
    frame::force_compact_rules(mode == Mode::Compact);
    // Outside any borrow of the application: the resize re-enters the window's procedure.
    frame::resize_client(hwnd, size, scale);
    cx.background_executor().timer(SETTLE).await;
    let _ = handle.update(cx, |shell, _, cx| shell.look_theme_modal_open(None, cx));
    cx.background_executor().timer(SETTLE).await;
    handle
        .update(cx, |shell, window, _| judge(shell, window, size))
        .unwrap_or_else(|_| json!({ "ok": false, "error": "no window" }))
}

fn judge(shell: &Shell, window: &gpui::Window, asked: (f32, f32)) -> Value {
    let Some((card, grid)) = shell
        .look
        .theme_modal
        .as_ref()
        .and_then(|modal| modal.laid_out())
    else {
        return json!({ "ok": false, "asked": [asked.0, asked.1], "error": "no card laid out" });
    };
    let viewport = window.viewport_size();
    let (width, height) = (f32::from(viewport.width), f32::from(viewport.height));
    // The frame of the full form comes off the size asked: a window that kept another size (a least
    // size, say) proves nothing about this one.
    let sized = (asked.0 - width).abs() <= FRAME && (asked.1 - height).abs() <= FRAME;
    let left = if shell.is_extended() {
        shell.sidebar_shown_width()
    } else {
        0.
    };
    let (x, y) = (f32::from(card.origin.x), f32::from(card.origin.y));
    let (right, bottom) = (
        x + f32::from(card.size.width),
        y + f32::from(card.size.height),
    );
    let inside = x >= left && y >= 0. && right <= width && bottom <= height;
    // The grid shares the card with the desktop, or has its whole width.
    let beside = grid < right - x - DESKTOP;
    let least = RING + if beside { CARD_MIN } else { CARD_MIN_NARROW };
    json!({
        "ok": sized && inside && grid >= least,
        "asked": [asked.0, asked.1],
        "full": shell.is_extended(),
        "viewport": [width, height],
        "sized": sized,
        "page_left": left,
        "card": { "left": x, "top": y, "right": right, "bottom": bottom },
        "card_inside": inside,
        "desktop_beside": beside,
        "grid_width": grid,
        "grid_least": least,
    })
}
