//! The inert mode of the keyboard run sheet (`keyboard`): while it is set, the gestures that would
//! leave the process (system file dialog, the user's clipboard) do nothing.
//! A run sheet that activates every control of a page must neither open a system window on the
//! user's desktop, nor overwrite their clipboard. Never set outside the run sheet.

use std::sync::atomic::{AtomicBool, Ordering};

static INERT: AtomicBool = AtomicBool::new(false);

pub fn set(on: bool) {
    INERT.store(on, Ordering::SeqCst);
}

/// True during the keyboard run sheet: the gesture must refrain from touching the system.
pub fn is_on() -> bool {
    INERT.load(Ordering::SeqCst)
}
