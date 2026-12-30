//! Capture of the window by reading back **its own** swap chain (`LOOF_SETTINGS_GPUI_CAPTURE=
//! <image.png>`), never active without the variable. Neither the other windows nor the desktop
//! appear in it: it is not a screen copy. The implementation is the kit's, shared with the gallery:
//! [`loof_gpui_kit::capture`] (variables, on-demand mode, "no screen copy" rule).

pub use loof_gpui_kit::capture::{capture_to, spawn_if_requested};
