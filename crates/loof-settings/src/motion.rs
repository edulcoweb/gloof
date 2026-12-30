//! What Windows says about animations: "Animation effects" switched off is the equivalent of
//! `prefers-reduced-motion: reduce`. Read from the system at each call (a single, cheap query), so
//! a change made while the window is open applies on the next frame.

use std::sync::atomic::{AtomicBool, Ordering};

/// A demonstration scenario (captures without a core) pretends the system asks for reduced motion.
static FORCED: AtomicBool = AtomicBool::new(false);

/// Pretends, or stops pretending, that Windows asks for reduced motion: the self-tests that play the
/// same flow with and without motion.
pub(crate) fn set_forced_reduced_motion(on: bool) {
    FORCED.store(on, Ordering::Relaxed);
}

/// Windows "Animation effects" is off: nothing loops or pulses, the colour carries the meaning.
pub(crate) fn reduced_motion() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    };
    use windows::core::BOOL;
    if FORCED.load(Ordering::Relaxed) {
        return true;
    }
    let mut enabled = BOOL::default();
    // SAFETY: `SPI_GETCLIENTAREAANIMATION` writes a BOOL into the variable given.
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut enabled as *mut BOOL).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
            && !enabled.as_bool()
    }
}
