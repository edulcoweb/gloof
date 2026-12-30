//! `Picker`: the pointer becomes an eyedropper over the whole desktop, a bubble beside it shows the
//! pixels around the pointer magnified and the code of the one in the middle, and a click takes that
//! color.
//!
//! # The limit
//!
//! This is the only reading of the screen gloof is allowed, and only during this gesture. It reads a
//! **small area around the pointer, 11 by 11 pixels**, in [`native::read_zone`], and nothing else in
//! gloof reads the screen. The area is read while the gesture runs (when the pointer moves, and on
//! the timer, at most about sixty times a second) and for no other reason; it is not kept after the
//! gesture, the image is never stored and no value is logged. The click takes the color of the middle
//! of a reading made by the same function, with no other path to the screen.
//!
//! # Who reads it
//!
//! Settings, not the shell. The gesture belongs to Carve: it starts from a button in its window and
//! its answer is a draft ([`DecisionWrite::Accent`](super::DecisionWrite)), so reading it here needs
//! no message and no second process to trust with the screen. The host's `pick.*` messages outline
//! parts of the shell under the pointer; they have nothing to do with a color. The Settings process
//! already calls Win32 for its windows and its performance recipe (`windows` with `Win32_Graphics_Gdi`
//! and `Win32_UI_WindowsAndMessaging`), so no feature is added.
//!
//! # The gesture
//!
//! [`native::start`] covers the virtual desktop (every screen, Carve's window included) with a
//! window that is all but invisible and takes the pointer: it is what makes the pointer a crosshair
//! and what keeps the click from reaching what lies below. A bubble beside the pointer (never over
//! the area it shows) holds the magnified area, the middle pixel marked, its code `#rrggbb` and
//! [`HINT`]. The first of a left click (take the color), a right click or `Esc` (cancel) decides, and
//! the rest is ignored ([`Gesture`]); the click is held until its button is released, so the release
//! does not reach the desktop either. The outcome comes back as a [`Picked`]: a color becomes the
//! accent as a draft (preview, one Save, Discard, history), a cancel changes nothing, a failure is a
//! toast. The values the bubble is made of (the area, its middle, the geometry, the rate) are in
//! [`zone`] and tested without a screen.

use futures::channel::oneshot;
use gpui::{Context, Hsla};
use loof_gpui_kit::toast::ToastKind;
use loof_gpui_kit::tokens::tokens;

use super::DecisionWrite;
use crate::app::Shell;

pub(crate) mod native;
pub(crate) mod zone;

/// What the bubble near the pointer says under the color.
pub(crate) const HINT: &str = "Click to pick \u{b7} Esc to cancel";

/// What the user did while the eyedropper was on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Input {
    /// The left button went down: take the color.
    Click,
    /// The right button went down.
    RightClick,
    /// `Esc`.
    Escape,
}

/// What the gesture does with an input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// Take the color under the pointer, now.
    Read,
    /// Leave, and change nothing.
    Cancel,
    /// The gesture is over: nothing more is heard.
    Ignore,
}

/// The state of one eyedropper: it decides once.
#[derive(Debug, Default)]
pub(crate) struct Gesture {
    over: bool,
}

impl Gesture {
    /// The gesture has decided: the bubble is gone and nothing more is read.
    pub fn is_over(&self) -> bool {
        self.over
    }

    /// What `input` does. The first input decides; a second click, a late `Esc` or a right click
    /// after the read do nothing, so a color is taken at most once.
    pub fn press(&mut self, input: Input) -> Step {
        if self.over {
            return Step::Ignore;
        }
        self.over = true;
        match input {
            Input::Click => Step::Read,
            Input::RightClick | Input::Escape => Step::Cancel,
        }
    }
}

/// How the gesture ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Picked {
    /// The color under the pointer, `#rrggbb`.
    Color(String),
    /// `Esc` or a right click.
    Cancelled,
    /// The mode could not start or the color could not be read: what to tell the user.
    Failed(String),
}

/// A color as a `COLORREF` (`0x00BBGGRR`), for the bubble.
pub(crate) fn colorref_of(color: Hsla) -> u32 {
    let rgb = color.to_rgb();
    let channel = |value: f32| (value.clamp(0., 1.) * 255.).round() as u32;
    channel(rgb.r) | (channel(rgb.g) << 8) | (channel(rgb.b) << 16)
}

impl Shell {
    /// `Picker`: starts the eyedropper. One at a time.
    pub(crate) fn look_pick_from_desktop(&mut self, cx: &mut Context<Self>) {
        if self.look.eyedropper {
            return;
        }
        let colors = tokens(cx).colors;
        let style = native::Style {
            background: colorref_of(colors.overlay),
            border: colorref_of(colors.control_border_selected),
            text: colorref_of(colors.text),
            muted: colorref_of(colors.text_muted),
        };
        let (sender, receiver) = oneshot::channel();
        native::start(style, sender);
        self.look.eyedropper = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let picked = receiver
                .await
                .unwrap_or_else(|_| Picked::Failed("The eyedropper stopped.".to_owned()));
            let _ = this.update(cx, |shell, cx| shell.look_picked(picked, cx));
        })
        .detach();
    }

    /// The eyedropper ended: a color is the accent, as any other swatch writes it.
    fn look_picked(&mut self, picked: Picked, cx: &mut Context<Self>) {
        self.look.eyedropper = false;
        match picked {
            Picked::Color(anchor) => {
                let with_status = self.look_status_match();
                self.look_decide(
                    DecisionWrite::Accent {
                        anchor,
                        with_status,
                    },
                    true,
                    cx,
                );
            }
            Picked::Cancelled => {}
            Picked::Failed(text) => self.toast(ToastKind::Error, text, cx),
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_takes_one_color_and_nothing_after_it_does() {
        let mut gesture = Gesture::default();
        assert_eq!(gesture.press(Input::Click), Step::Read);
        assert_eq!(
            gesture.press(Input::Click),
            Step::Ignore,
            "never a second color"
        );
        assert_eq!(gesture.press(Input::Escape), Step::Ignore);
        assert_eq!(gesture.press(Input::RightClick), Step::Ignore);
    }

    #[test]
    fn escape_and_the_right_button_cancel_and_nothing_is_read_after() {
        for cancel in [Input::Escape, Input::RightClick] {
            let mut gesture = Gesture::default();
            assert_eq!(gesture.press(cancel), Step::Cancel);
            assert_eq!(gesture.press(Input::Click), Step::Ignore);
        }
    }

    #[test]
    fn the_bubble_colors_become_a_colorref_blue_green_red() {
        // COLORREF is 0x00BBGGRR.
        let color: Hsla = gpui::Rgba {
            r: 32. / 255.,
            g: 107. / 255.,
            b: 160. / 255.,
            a: 1.,
        }
        .into();
        assert_eq!(colorref_of(color), 0x00A0_6B20);
        let red: Hsla = gpui::Rgba {
            r: 1.,
            g: 0.,
            b: 0.,
            a: 1.,
        }
        .into();
        assert_eq!(colorref_of(red), 0x0000_00FF);
    }

    #[test]
    fn the_hint_says_what_the_click_and_escape_do() {
        assert_eq!(HINT, "Click to pick \u{b7} Esc to cancel");
    }
}
