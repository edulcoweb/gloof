//! What the window remembers from one session to the next: the two rectangles of the
//! one window, the compact form (`Compact`) and the whole of Settings (`Full`), with where the second
//! one came from and whether it was maximized. An entry from the desktop (`Customize …`, `--carve`)
//! always opens the compact form; the tray's `Settings` always opens `Full` ([`start_form`]).
//!
//! Everything lives in `settings-ui.json` ([`ui_prefs`]), under `window-geometry`: the rectangles,
//! in **physical pixels**, each with the DPI of its screen and that screen's rectangle, which is how
//! a rectangle recognizes its screen again. The compact form's rectangle is under `compact_form`:
//! the `compact` of the column attached to the edge, before the redesign of Settings, is ignored, so
//! the compact form opens at its own default size the first time.
//!
//! This module is the pure part: the shape of the file, what a damaged or foreign file means, and
//! whether a remembered rectangle still has its screen ([`usable`]). The Win32 part (which screens
//! exist, when to write) is `frame`. A session of tests never reads nor writes any of it
//! ([`ui_prefs::test_session`]).
//!
//! A value that cannot be believed (a width of 100 000 pixels, a negative width, a float, a text) is
//! not an error: that rectangle is forgotten and the window computes its default, the rest of the
//! file is kept.

use serde_json::{Value, json};

use crate::frame::{FullOrigin, Mode};
use crate::ui_prefs;

const GEOMETRY_KEY: &str = "window-geometry";
/// The compact form's rectangle in `window-geometry`; the old `compact` is never read.
const COMPACT_KEY: &str = "compact_form";

/// No screen is wider than this many physical pixels, nor sits further than [`COORDINATE_LIMIT`]
/// from the origin of the virtual desktop. Past that a number is a damaged file, not a layout.
const SIZE_LIMIT: i64 = 32_000;
const COORDINATE_LIMIT: i64 = 100_000;
/// 50 % to 1000 % of 96 dpi.
const DPI_RANGE: std::ops::RangeInclusive<i64> = 48..=960;

/// Where a request to open comes from, as far as the first form of the window is concerned.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Entry {
    /// The desktop: `Carve this Dock`, `Open Carve`, `--carve`.
    Desktop,
    /// The tray's `Settings`, or a plain launch: Settings, not Carve.
    Tray,
}

/// The form the window starts in: an entry from the desktop always opens the compact form, the tray
/// always opens `Full`.
pub fn start_form(entry: Entry) -> Mode {
    match entry {
        Entry::Desktop => Mode::Compact,
        Entry::Tray => Mode::Full,
    }
}

/// A rectangle with the screen it was on, in physical pixels of the virtual desktop.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Placed {
    /// `[left, top, right, bottom]`.
    pub rect: [i32; 4],
    /// The effective DPI of the screen the rectangle was on.
    pub dpi: u32,
    /// The rectangle of that screen.
    pub monitor: [i32; 4],
}

/// A screen as it is now.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Screen {
    pub monitor: [i32; 4],
    pub dpi: u32,
}

/// What the file says of the window's rectangles.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Saved {
    pub compact: Option<Placed>,
    pub full: Option<Placed>,
    pub origin: FullOrigin,
    pub maximized: bool,
}

impl Default for Saved {
    fn default() -> Self {
        Self {
            compact: None,
            full: None,
            origin: FullOrigin::Default,
            maximized: false,
        }
    }
}

/// The rectangle is still where it was: its screen is plugged in, at the same place and the same
/// DPI, and the rectangle is on it. Otherwise (screen gone, resolution or scale changed) the
/// rectangle means nothing any more and the window computes its default.
pub fn usable(placed: &Placed, screens: &[Screen]) -> bool {
    let [left, top, right, bottom] = placed.rect;
    let (x, y) = ((left + right) / 2, (top + bottom) / 2);
    screens.iter().any(|screen| {
        screen.monitor == placed.monitor
            && screen.dpi == placed.dpi
            && x >= screen.monitor[0]
            && x < screen.monitor[2]
            && y >= screen.monitor[1]
            && y < screen.monitor[3]
    })
}

impl Saved {
    /// The JSON the file holds under `window-geometry`.
    pub fn to_json(self) -> Value {
        let placed = |placed: &Option<Placed>| {
            placed.map_or(Value::Null, |placed| {
                json!({ "rect": placed.rect, "dpi": placed.dpi, "monitor": placed.monitor })
            })
        };
        json!({
            COMPACT_KEY: placed(&self.compact),
            "full": placed(&self.full),
            "full_origin": origin_name(self.origin),
            "full_maximized": self.maximized,
        })
    }

    /// What `value` says, whatever it is: each part that cannot be believed is forgotten, the
    /// others are kept.
    pub fn from_json(value: &Value) -> Self {
        let origin = match value.get("full_origin").and_then(Value::as_str) {
            Some("column") => FullOrigin::Column,
            Some("user") => FullOrigin::User,
            _ => FullOrigin::Default,
        };
        let full = value.get("full").and_then(placed_from);
        let compact = value.get(COMPACT_KEY).and_then(placed_from);
        Self {
            compact,
            // Without a rectangle to keep, "as the user left it" means nothing: the default.
            origin: if full.is_some() {
                origin
            } else {
                FullOrigin::Default
            },
            maximized: value.get("full_maximized") == Some(&Value::Bool(true)),
            full,
        }
    }
}

fn origin_name(origin: FullOrigin) -> &'static str {
    match origin {
        FullOrigin::Column => "column",
        FullOrigin::User => "user",
        FullOrigin::Default => "default",
    }
}

/// An integer within `limit`, and nothing else: a float, a text or a number out of range is not a
/// coordinate (JSON has no NaN, but a file edited by hand has anything).
fn integer(value: &Value, limit: i64) -> Option<i32> {
    let number = value.as_i64()?;
    (-limit..=limit).contains(&number).then_some(number as i32)
}

fn four(value: &Value) -> Option<[i32; 4]> {
    let list = value.as_array()?;
    if list.len() != 4 {
        return None;
    }
    let mut out = [0; 4];
    for (slot, item) in out.iter_mut().zip(list) {
        *slot = integer(item, COORDINATE_LIMIT)?;
    }
    Some(out)
}

fn has_size(rect: &[i32; 4]) -> bool {
    let (width, height) = (
        i64::from(rect[2]) - i64::from(rect[0]),
        i64::from(rect[3]) - i64::from(rect[1]),
    );
    (1..=SIZE_LIMIT).contains(&width) && (1..=SIZE_LIMIT).contains(&height)
}

fn placed_from(value: &Value) -> Option<Placed> {
    let rect = four(value.get("rect")?)?;
    let monitor = four(value.get("monitor")?)?;
    let dpi = value
        .get("dpi")?
        .as_i64()
        .filter(|dpi| DPI_RANGE.contains(dpi))? as u32;
    (has_size(&rect) && has_size(&monitor)).then_some(Placed { rect, dpi, monitor })
}

// --- The file -----------------------------------------------------------------------------------

/// The rectangles of the last session, `None` in a session of tests or when there is no file.
pub fn load() -> Option<Saved> {
    if ui_prefs::test_session() {
        return None;
    }
    ui_prefs::read(GEOMETRY_KEY).map(|value| Saved::from_json(&value))
}

/// Saves the rectangles, except during a test. Never to be called for every pixel of a move.
pub fn store(saved: &Saved) -> std::io::Result<()> {
    if ui_prefs::test_session() {
        return Ok(());
    }
    ui_prefs::write(GEOMETRY_KEY, saved.to_json())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placed(rect: [i32; 4]) -> Placed {
        Placed {
            rect,
            dpi: 96,
            monitor: [0, 0, 1_920, 1_080],
        }
    }

    fn screens() -> Vec<Screen> {
        vec![
            Screen {
                monitor: [0, 0, 1_920, 1_080],
                dpi: 96,
            },
            Screen {
                monitor: [1_920, 0, 3_840, 1_080],
                dpi: 144,
            },
        ]
    }

    #[test]
    fn a_desktop_entry_opens_the_compact_form_and_the_tray_always_opens_settings() {
        assert_eq!(start_form(Entry::Desktop), Mode::Compact);
        assert_eq!(start_form(Entry::Tray), Mode::Full);
    }

    #[test]
    fn the_column_of_before_the_redesign_is_forgotten() {
        // The column attached to the edge, the whole height of the screen: not the compact form.
        let column =
            json!({ "rect": [1_400, 0, 1_920, 1_032], "dpi": 96, "monitor": [0, 0, 1_920, 1_080] });
        let before = Saved::from_json(&json!({ "compact": column, "attached": true }));
        assert_eq!(before.compact, None);
        let now = Saved::from_json(&json!({ "compact_form": column }));
        assert_eq!(
            now.compact.map(|placed| placed.rect),
            Some([1_400, 0, 1_920, 1_032])
        );
    }

    #[test]
    fn the_rectangles_round_trip_through_the_file() {
        let saved = Saved {
            compact: Some(placed([1_400, 0, 1_920, 1_032])),
            full: Some(Placed {
                rect: [2_000, 100, 2_900, 744],
                dpi: 144,
                monitor: [1_920, 0, 3_840, 1_080],
            }),
            origin: FullOrigin::User,
            maximized: true,
        };
        assert_eq!(Saved::from_json(&saved.to_json()), saved);
        // Through the text, as the file holds it.
        let text = saved.to_json().to_string();
        assert_eq!(
            Saved::from_json(&serde_json::from_str(&text).unwrap()),
            saved
        );
        for origin in [FullOrigin::Column, FullOrigin::User, FullOrigin::Default] {
            let one = Saved { origin, ..saved };
            assert_eq!(Saved::from_json(&one.to_json()).origin, origin);
        }
    }

    #[test]
    fn a_file_from_before_has_none_of_the_keys_and_means_the_defaults() {
        // The key absent: `load` returns `None` and the window computes everything.
        assert_eq!(Saved::from_json(&json!({})), Saved::default());
        // Other preferences of the file are not ours.
        assert_eq!(
            Saved::from_json(&json!({ "navigation": "sidebar" })),
            Saved::default()
        );
        for odd in [json!(null), json!(7), json!("x"), json!([1, 2])] {
            assert_eq!(Saved::from_json(&odd), Saved::default());
        }
    }

    #[test]
    fn absurd_numbers_forget_their_rectangle_and_nothing_else() {
        let good =
            json!({ "rect": [10, 10, 530, 700], "dpi": 96, "monitor": [0, 0, 1_920, 1_080] });
        let with = |rect: Value| {
            json!({
                "rect": rect, "dpi": 96, "monitor": [0, 0, 1_920, 1_080]
            })
        };
        let cases = [
            // A negative width, an empty one, one of 100 000 pixels, far from any desktop.
            with(json!([500, 10, 100, 700])),
            with(json!([10, 10, 10, 700])),
            with(json!([0, 0, 100_000, 700])),
            with(json!([900_000, 0, 900_500, 700])),
            // Floats, texts, nulls, the wrong number of numbers.
            with(json!([10.5, 10, 530, 700])),
            with(json!([10.0, 10.0, 530.0, 700.0])),
            with(json!(["10", 10, 530, 700])),
            with(json!([null, 10, 530, 700])),
            with(json!([f64::NAN, 10, 530, 700])),
            with(json!("NaN")),
            with(json!([10, 10, 530])),
            with(json!([10, 10, 530, 700, 5])),
            // A DPI that is no scale.
            json!({ "rect": [10, 10, 530, 700], "dpi": 0, "monitor": [0, 0, 1_920, 1_080] }),
            json!({ "rect": [10, 10, 530, 700], "dpi": 100_000, "monitor": [0, 0, 1_920, 1_080] }),
            json!({ "rect": [10, 10, 530, 700], "dpi": -96, "monitor": [0, 0, 1_920, 1_080] }),
            // A screen with no size.
            json!({ "rect": [10, 10, 530, 700], "dpi": 96, "monitor": [0, 0, 0, 0] }),
            json!({ "rect": [10, 10, 530, 700], "dpi": 96 }),
        ];
        for (index, bad) in cases.into_iter().enumerate() {
            let value = json!({ "compact_form": bad, "full": good, "full_origin": "user",
                "full_maximized": true });
            let saved = Saved::from_json(&value);
            assert_eq!(saved.compact, None, "case {index}");
            // The good one next to it survives, with its origin and its maximized state.
            assert_eq!(saved.full.map(|full| full.rect), Some([10, 10, 530, 700]));
            assert_eq!(saved.origin, FullOrigin::User);
            assert!(saved.maximized);
        }
    }

    #[test]
    fn without_a_full_rectangle_the_origin_and_the_maximized_state_are_the_defaults() {
        let saved = Saved::from_json(&json!({
            "full": { "rect": [0, 0, 0, 0], "dpi": 96, "monitor": [0, 0, 1_920, 1_080] },
            "full_origin": "user",
            "full_maximized": true,
        }));
        assert_eq!(saved.full, None);
        assert_eq!(saved.origin, FullOrigin::Default);
        // Maximized with nothing to restore to is still what the user left: kept.
        assert!(saved.maximized);
        // An origin nobody knows is the default.
        let odd = Saved::from_json(&json!({
            "full": { "rect": [0, 0, 900, 644], "dpi": 96, "monitor": [0, 0, 1_920, 1_080] },
            "full_origin": "elsewhere",
        }));
        assert_eq!(odd.origin, FullOrigin::Default);
    }

    #[test]
    fn a_rectangle_is_usable_only_on_its_own_screen_at_its_own_scale() {
        let screens = screens();
        let here = placed([1_400, 0, 1_920, 1_032]);
        assert!(usable(&here, &screens));
        // The second screen, at 150 %.
        let there = Placed {
            rect: [3_000, 50, 3_840, 1_000],
            dpi: 144,
            monitor: [1_920, 0, 3_840, 1_080],
        };
        assert!(usable(&there, &screens));
        // The screen was unplugged: the second one is gone.
        assert!(!usable(&there, &screens[..1]));
        // The screen is there but its scale changed from 150 % to 125 %.
        let rescaled = [
            screens[0],
            Screen {
                monitor: [1_920, 0, 3_840, 1_080],
                dpi: 120,
            },
        ];
        assert!(!usable(&there, &rescaled));
        // The resolution changed: the same screen is not the same rectangle.
        let smaller = [Screen {
            monitor: [0, 0, 1_366, 768],
            dpi: 96,
        }];
        assert!(!usable(&here, &smaller));
        // A rectangle whose centre left its screen (the file says one thing, the rectangle another).
        assert!(!usable(&placed([5_000, 0, 5_520, 600]), &screens));
        assert!(!usable(&here, &[]));
    }
}
