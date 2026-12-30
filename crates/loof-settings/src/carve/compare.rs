//! `Compare`: hold the button to see the desktop as it is saved, let go to see the
//! edits again.
//!
//! While the button is held the live previews are suspended ([`crate::previews::Previews::hold`]):
//! the core ends its Theme, Effects and configuration preview sessions and the surfaces show the
//! saved state. The drafts are not touched. Releasing sends the same previews again.
//!
//! A hold must never stick. It ends on:
//!
//! - the mouse up, on the button or anywhere else (GPUI captures the mouse while a button is
//!   down, so an up outside the window still arrives);
//! - the window ceasing to be the active one (a click elsewhere, Alt+Tab);
//! - Carve being hidden or left (`H` or `-`, `Esc`, the close button: [`Shell::hide_editor`]);
//! - the key up, when it was held with Space or Enter.
//!
//! The button is in the footer, next to the one Save, which is where the drafts are summed up: it is
//! shown when there is something to compare (a draft) or while it is held.

use std::fmt;

use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, MouseButton, ParentElement, Styled,
    Subscription, Window, div,
};
use loof_gpui_kit::button::Button;

use crate::app::Shell;

/// What the foot says in the place of the count while the button is held.
pub(crate) const SHOWING_SAVED: &str = "Showing the saved version";

/// Whether `Compare` is held, and what watches the window while it is.
#[derive(Default)]
pub(crate) struct Hold {
    held: bool,
    /// Releases the hold when the window stops being the active one.
    activation: Option<Subscription>,
}

impl Hold {
    pub(crate) fn is_held(&self) -> bool {
        self.held
    }
}

impl fmt::Debug for Hold {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Hold").field("held", &self.held).finish()
    }
}

impl Shell {
    /// The button is pressed: the previews are suspended and the surfaces show the saved state.
    /// Nothing to compare (no draft): nothing happens.
    pub(crate) fn press_compare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.carve.compare.is_held() || !self.settings.has_pending_changes() {
            return;
        }
        self.carve.compare.held = true;
        self.carve.compare.activation =
            Some(cx.observe_window_activation(window, |shell, window, cx| {
                if !window.is_window_active() {
                    shell.release_compare(cx);
                }
            }));
        self.previews.hold(true);
        self.sync_previews_now(false, cx);
        // The desktop shows what is saved: the outline of the edited object goes with the edits.
        self.set_quiet_outline(false, cx);
        cx.notify();
    }

    /// The button is let go (or the hold was cut short): the previews come back as they were.
    pub(crate) fn release_compare(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.carve.compare.held) {
            return;
        }
        self.carve.compare.activation = None;
        self.previews.hold(false);
        self.sync_previews_now(false, cx);
        if !self.carve.entry.hidden_by_h && !self.carve.entry.exiting {
            self.set_quiet_outline(true, cx);
        }
        cx.notify();
    }

    /// The `Compare` button of the header: press and hold. `None` when there is nothing to
    /// compare.
    pub(crate) fn compare_button(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let held = self.carve.compare.is_held();
        if !held && !self.settings.has_pending_changes() {
            return None;
        }
        let release = |shell: &mut Shell,
                       _: &gpui::MouseUpEvent,
                       _: &mut Window,
                       cx: &mut Context<Shell>| { shell.release_compare(cx) };
        // The label says the gesture: a short click that left nothing was read as a bug.
        let button = Button::new("carve-compare", "Hold to compare")
            .small()
            .selected(held)
            .tooltip("Shows the saved version on your desktop while you hold");
        Some(
            div()
                .id("carve-compare-hold")
                .flex_none()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|shell, _, window, cx| shell.press_compare(window, cx)),
                )
                .on_mouse_up(MouseButton::Left, cx.listener(release))
                .on_mouse_up_out(MouseButton::Left, cx.listener(release))
                .on_key_down(
                    cx.listener(|shell, event: &gpui::KeyDownEvent, window, cx| {
                        if !event.is_held && is_hold_key(&event.keystroke.key) {
                            shell.press_compare(window, cx);
                            cx.stop_propagation();
                        }
                    }),
                )
                .on_key_up(cx.listener(|shell, event: &gpui::KeyUpEvent, _, cx| {
                    if is_hold_key(&event.keystroke.key) {
                        shell.release_compare(cx);
                    }
                }))
                .child(button)
                .into_any_element(),
        )
    }
}

/// The keys that hold the button when it has the keyboard, like they press any button.
fn is_hold_key(key: &str) -> bool {
    matches!(key, "space" | "enter")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn space_and_enter_hold_the_button_and_nothing_else_does() {
        assert!(is_hold_key("space") && is_hold_key("enter"));
        assert!(!is_hold_key("h") && !is_hold_key("escape") && !is_hold_key("Space"));
    }

    #[test]
    fn a_new_hold_is_released() {
        assert!(!Hold::default().is_held());
    }
}
