//! The progress chip of the performance recipe: a small window, always on top, that never
//! takes the focus and does not animate, at the top right of the primary screen. It says the step
//! and the time left, updated once per second, and that Esc stops the recipe. Its cost is Settings'
//! own and counts in Settings' figures, not in the shell's. It is hidden behind the black window
//! of the full-screen step and closed when the run ends.

use gpui::{
    App, Bounds, Context, FontWeight, IntoElement, Render, SharedString, Window,
    WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions, div, point,
    prelude::*, px, size,
};
use loof_gpui_kit::tokens::tokens;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetWindowLongPtrW, HWND_TOPMOST, SWP_NOACTIVATE, SWP_SHOWWINDOW,
    SetWindowLongPtrW, SetWindowPos, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};

use super::native;
use super::runner::Progress;

/// Size of the chip, in logical pixels.
const SIZE: (f32, f32) = (430., 36.);
/// Distance to the corner of the screen, in logical pixels.
const MARGIN: f32 = 12.;

/// What the chip says.
pub fn text(progress: &Progress) -> String {
    let place = match progress.step {
        Some(step) => format!("step {step} of {}", progress.steps),
        None => "getting ready".to_owned(),
    };
    format!(
        "Performance recipe \u{b7} {place} \u{b7} {} s left \u{b7} Esc to stop",
        progress.remaining_secs
    )
}

/// The content of the chip window.
pub struct ChipView {
    text: SharedString,
}

impl Render for ChipView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens(cx);
        let (title, rest) = self
            .text
            .split_once(" \u{b7} ")
            .map_or((self.text.to_string(), String::new()), |(title, rest)| {
                (title.to_owned(), format!(" \u{b7} {rest}"))
            });
        div()
            .size_full()
            .flex()
            .items_center()
            .px(px(12.))
            .bg(t.colors.raised)
            .border_1()
            .border_color(t.colors.border)
            .rounded(px(t.radii.md))
            .font_family(t.typography.font.clone())
            .text_size(px(t.typography.body))
            .text_color(t.colors.text)
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.colors.text_strong)
                    .child(title),
            )
            .child(rest)
    }
}

/// The open chip.
pub struct ChipWindow {
    handle: WindowHandle<ChipView>,
    hwnd: isize,
}

impl ChipWindow {
    /// Opens the chip, hidden, places it and shows it without activating it.
    pub fn open(initial: &Progress, cx: &mut App) -> Option<Self> {
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(SIZE.0), px(SIZE.1)));
        let first = SharedString::from(text(initial));
        let handle = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: None,
                    // Created hidden: it is placed and styled before anyone sees it.
                    focus: false,
                    show: false,
                    kind: WindowKind::PopUp,
                    is_movable: false,
                    is_resizable: false,
                    is_minimizable: false,
                    window_background: WindowBackgroundAppearance::Opaque,
                    ..Default::default()
                },
                |_, cx| cx.new(|_| ChipView { text: first }),
            )
            .map_err(|error| log::warn!("performance recipe: the chip did not open: {error}"))
            .ok()?;
        let (hwnd, scale) = handle
            .update(cx, |_, window, _| {
                let RawWindowHandle::Win32(win32) = window.window_handle().ok()?.as_raw() else {
                    return None;
                };
                Some((win32.hwnd.get(), window.scale_factor()))
            })
            .ok()
            .flatten()?;
        place(hwnd, scale);
        Some(Self { handle, hwnd })
    }

    pub fn set_text(&self, text: String, cx: &mut App) {
        let _ = self.handle.update(cx, |view, _, cx| {
            view.text = text.into();
            cx.notify();
        });
    }

    /// Hides the chip (behind the black window) or shows it again, without activating it.
    pub fn set_visible(&self, visible: bool) {
        native::set_visible(self.hwnd, visible);
    }

    pub fn close(self, cx: &mut App) {
        let _ = self
            .handle
            .update(cx, |_, window, _| window.remove_window());
    }
}

/// Makes the window a tool window that does not activate, topmost, and shows it at the top right
/// of the primary screen in a single move, so that it appears nowhere else.
fn place(hwnd: isize, scale: f32) {
    let Some(screen) = native::primary_monitor_rect() else {
        return;
    };
    let physical = |logical: f32| (logical * scale).round() as i32;
    let (width, height) = (physical(SIZE.0), physical(SIZE.1));
    let window = HWND(hwnd as *mut _);
    // SAFETY: the window belongs to this process; styles and position only.
    unsafe {
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
        let style = style
            | WS_EX_TOPMOST.0 as isize
            | WS_EX_NOACTIVATE.0 as isize
            | WS_EX_TOOLWINDOW.0 as isize;
        SetWindowLongPtrW(window, GWL_EXSTYLE, style);
        let _ = SetWindowPos(
            window,
            Some(HWND_TOPMOST),
            screen.right - width - physical(MARGIN),
            screen.top + physical(MARGIN),
            width,
            height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chip_says_the_step_the_time_left_and_how_to_stop() {
        let step = Progress {
            step: Some(1),
            steps: 6,
            remaining_secs: 18,
            chip: true,
        };
        assert_eq!(
            text(&step),
            "Performance recipe \u{b7} step 1 of 6 \u{b7} 18 s left \u{b7} Esc to stop"
        );
        let settling = Progress {
            step: None,
            remaining_secs: 3,
            ..step
        };
        assert_eq!(
            text(&settling),
            "Performance recipe \u{b7} getting ready \u{b7} 3 s left \u{b7} Esc to stop"
        );
    }
}
