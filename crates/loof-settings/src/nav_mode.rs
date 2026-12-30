//! The Settings navigation: a sidebar and nothing else. It lists the roots
//! (Home, Carve, Composition, Library, Updates, System), holds the left of the window over its full
//! height with the
//! wordmark, and folds into a column of icons (button at its foot, Ctrl+B).
//!
//! The navigation mode (breadcrumb, top bar) is gone: `navigation` in
//! `settings-ui.json` may still be there from an older version, nothing reads it any more.
//!
//! The fold is a preference of the Settings application, not of the shell configuration: it goes
//! neither through `gloof.toml` nor through the draft, applies at once and lives in
//! `settings-ui.json` of the profile's local folder (`ui_prefs`).

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use serde_json::Value;

use crate::ui_prefs;

/// Width of the sidebar (`spacing.sidebar_width` of the kit tokens).
pub const SIDEBAR_WIDTH: f32 = 184.;
/// Width of the sidebar folded into a column of icons (`spacing.sidebar_width_compact`).
pub const SIDEBAR_COMPACT_WIDTH: f32 = 64.;

/// The folded sidebar: same preferences file, no test variable.
const COLLAPSED_KEY: &str = "sidebar-collapsed";
/// The width the user dragged the column to, in logical pixels.
const WIDTH_KEY: &str = "column-width";

/// The column's width until the user drags its edge: `Top bar · Screen 1` and a name like
/// `main_dock` hold whole in it, `Off` included.
pub const COLUMN_DEFAULT_WIDTH: f32 = 272.;
/// How narrow and how wide the column can be dragged. Beyond the widest a name ends in `…`.
pub const COLUMN_WIDTH_RANGE: (f32, f32) = (SIDEBAR_WIDTH, 360.);

/// The column's width as the user left it (logical pixels, as `f32` bits). One window per process.
static COLUMN_WIDTH: AtomicU32 = AtomicU32::new(COLUMN_DEFAULT_WIDTH.to_bits());
/// The width changed by a drag and is not written yet.
static WIDTH_UNSAVED: AtomicBool = AtomicBool::new(false);

/// The width the column is given, `stored` within its range, and narrower still in a window that
/// would otherwise leave the page less than its minimum (`crate::MIN_SIZE`): never under the range.
pub fn column_width(stored: f32, window_width: f32) -> f32 {
    let (least, most) = COLUMN_WIDTH_RANGE;
    let stored = if stored.is_finite() {
        stored.clamp(least, most)
    } else {
        COLUMN_DEFAULT_WIDTH
    };
    stored.min(window_width - crate::MIN_SIZE.0).max(least)
}

/// The width the column was dragged to (or its default).
pub fn stored_column_width() -> f32 {
    f32::from_bits(COLUMN_WIDTH.load(Ordering::Relaxed))
}

/// The column follows a drag of its edge: written once the drag is over ([`save_column_width`]).
pub fn drag_column_width(width: f32) {
    let (least, most) = COLUMN_WIDTH_RANGE;
    COLUMN_WIDTH.store(width.clamp(least, most).to_bits(), Ordering::Relaxed);
    WIDTH_UNSAVED.store(true, Ordering::Relaxed);
}

/// Reads the width of the last session (nothing during a test).
pub fn load_column_width() {
    if ui_prefs::test_session() {
        return;
    }
    if let Some(width) = ui_prefs::read(WIDTH_KEY)
        .and_then(|value| value.as_f64())
        .map(|width| width as f32)
        .filter(|width| width.is_finite())
    {
        let (least, most) = COLUMN_WIDTH_RANGE;
        COLUMN_WIDTH.store(width.clamp(least, most).to_bits(), Ordering::Relaxed);
    }
}

/// Writes a dragged width, once, when no drag is going on any more (nothing during a test).
pub fn save_column_width() {
    if !WIDTH_UNSAVED.swap(false, Ordering::Relaxed) || ui_prefs::test_session() {
        return;
    }
    let width = stored_column_width();
    if let Err(error) = ui_prefs::write(WIDTH_KEY, Value::from(f64::from(width.round()))) {
        eprintln!("[loof-settings] the width of the column is not saved: {error}");
    }
}

/// What the column takes around the name of an object: its own padding, the guide of its section,
/// the padding of the entry and `Off`.
const NAME_CHROME: f32 = 2. * 13. + 20. + 2. * 8. + 40.;

/// Whether the name of an object, at `size` px, is likely cut in a column `width` wide: no window
/// measures it here, so a generous mean advance of a glyph is counted.
pub fn name_is_cut(name: &str, size: f32, width: f32) -> bool {
    name.chars().count() as f32 * size * 0.55 > width - NAME_CHROME
}

/// The width of the sidebar, unfolded (as dragged, [`column_width`], in a window `window_width`
/// wide) or folded.
pub fn sidebar_width_in(collapsed: bool, window_width: f32) -> f32 {
    if collapsed {
        SIDEBAR_COMPACT_WIDTH
    } else {
        column_width(stored_column_width(), window_width)
    }
}

/// The minimum width of the client area: the sidebar is added to the width that keeps the header
/// on one line (704 px: the sidebar and Carve's 520). It is the unfolded sidebar's: the window does
/// not shrink when the sidebar folds.
pub fn min_width() -> f32 {
    crate::MIN_SIZE.0 + SIDEBAR_WIDTH
}

/// The width the header leaves to its parts (the sidebar takes its own on the left, folded or
/// not). The shell asks `Shell::header_width`, which counts the sidebar that shows while the form
/// changes.
#[cfg(test)]
pub fn header_width(window_width: f32, collapsed: bool) -> f32 {
    (window_width - sidebar_width_in(collapsed, window_width)).max(0.)
}

/// Is the sidebar folded? Unfolded by default, and always during a test.
pub fn load_sidebar_collapsed() -> bool {
    !ui_prefs::test_session() && ui_prefs::read(COLLAPSED_KEY) == Some(Value::Bool(true))
}

/// Saves the sidebar fold, except during a test.
pub fn store_sidebar_collapsed(collapsed: bool) -> std::io::Result<()> {
    if ui_prefs::test_session() {
        return Ok(());
    }
    ui_prefs::write(COLLAPSED_KEY, Value::Bool(collapsed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sidebar_widens_the_minimum_window() {
        assert_eq!(min_width(), crate::MIN_SIZE.0 + SIDEBAR_WIDTH);
        assert_eq!(min_width(), 704.);
        assert_eq!(header_width(1_400., true), 1_336.);
        assert_eq!(header_width(100., false), 0.);
    }

    #[test]
    fn the_column_keeps_its_width_within_its_range_and_leaves_the_page_its_minimum() {
        let (least, most) = COLUMN_WIDTH_RANGE;
        // At the opening size of the window (900), the default holds whole.
        assert_eq!(
            column_width(COLUMN_DEFAULT_WIDTH, 900.),
            COLUMN_DEFAULT_WIDTH
        );
        assert!(900. - COLUMN_DEFAULT_WIDTH >= crate::MIN_SIZE.0);
        // Dragged too far either way: its limits.
        assert_eq!(column_width(1_000., 1_600.), most);
        assert_eq!(column_width(20., 1_600.), least);
        // A narrow window takes from the column before the page, never under the column's least.
        assert_eq!(column_width(most, 800.), 800. - crate::MIN_SIZE.0);
        assert_eq!(column_width(most, 704.), least);
        assert_eq!(column_width(f32::NAN, 1_600.), COLUMN_DEFAULT_WIDTH);
    }

    #[test]
    fn the_default_column_holds_the_names_gloof_gives() {
        let size = loof_gpui_kit::tokens::Tokens::fallback().typography.label;
        for name in [
            "Top bar \u{b7} Screen 1",
            "Bottom dock \u{b7} Screen 2",
            "main_dock",
        ] {
            assert!(!name_is_cut(name, size, COLUMN_DEFAULT_WIDTH), "{name}");
        }
        // At the narrowest the long one does not.
        assert!(name_is_cut(
            "Bottom dock \u{b7} Screen 2",
            size,
            COLUMN_WIDTH_RANGE.0
        ));
    }

    /// The width is written twice, here and in the kit's tokens, which draw the sidebar itself: the
    /// two must agree (184).
    #[test]
    fn the_sidebar_is_184_px_in_the_kit_and_here() {
        let t = loof_gpui_kit::tokens::Tokens::fallback();
        assert_eq!(SIDEBAR_WIDTH, t.spacing.sidebar_width);
        assert_eq!(SIDEBAR_WIDTH, 184.);
        assert_eq!(SIDEBAR_COMPACT_WIDTH, t.spacing.sidebar_width_compact);
    }

    #[test]
    fn the_folded_sidebar_is_narrower() {
        assert!(sidebar_width_in(true, 1_400.) < sidebar_width_in(false, 1_400.));
    }
}
