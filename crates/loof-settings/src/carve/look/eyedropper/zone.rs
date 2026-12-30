//! The plain values of the eyedropper's bubble, with no screen and no window: the small area read
//! around the pointer, the color of its middle, the geometry of the bubble, and how often it is
//! refreshed. [`native`](super::native) turns them into pixels and Win32 calls; everything here is
//! tested without either.

use loof_color::to_hex;

/// Pixels per side of the area read around the pointer, and shown magnified in the bubble.
pub(crate) const SIDE: usize = 11;
/// The cell of the pointer, in the middle of the area, counted from 0 on each axis.
pub(crate) const CENTER: usize = SIDE / 2;

/// A rectangle in physical pixels of the virtual desktop. `right` and `bottom` are outside it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn new(left: i32, top: i32, width: i32, height: i32) -> Self {
        Self {
            left,
            top,
            right: left + width,
            bottom: top + height,
        }
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        (self.left..self.right).contains(&x) && (self.top..self.bottom).contains(&y)
    }

    #[cfg(test)]
    pub fn intersects(&self, other: &Rect) -> bool {
        self.left < other.right
            && other.left < self.right
            && self.top < other.bottom
            && other.top < self.bottom
    }

    /// Whether `other` lies entirely inside this rectangle.
    #[cfg(test)]
    pub fn encloses(&self, other: &Rect) -> bool {
        self.left <= other.left
            && self.top <= other.top
            && other.right <= self.right
            && other.bottom <= self.bottom
    }
}

/// The area of the screen read around the pointer: [`SIDE`] by [`SIDE`] pixels, the pointer's own
/// pixel in the middle.
pub(crate) fn zone_rect(pointer: (i32, i32)) -> Rect {
    Rect::new(
        pointer.0 - CENTER as i32,
        pointer.1 - CENTER as i32,
        SIDE as i32,
        SIDE as i32,
    )
}

/// The pixels around the pointer, as one reading gave them. A pixel the desktop does not have
/// (the area hangs over the edge of the virtual desktop) is `None`: it is drawn neutral and is never
/// taken for a color.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Zone {
    cells: [Option<[u8; 3]>; SIDE * SIDE],
}

impl Zone {
    /// The zone `bgra` holds: [`SIDE`] rows of [`SIDE`] pixels, 4 bytes each (blue, green, red, and
    /// a byte that is ignored), the first pixel at the top left of `area` on the screen. Pixels
    /// outside `desktop` are `None`. `None` if the buffer is not of the right size.
    pub fn from_bgra(area: Rect, bgra: &[u8], desktop: Rect) -> Option<Self> {
        if bgra.len() != SIDE * SIDE * 4 {
            return None;
        }
        let mut cells = [None; SIDE * SIDE];
        for row in 0..SIDE {
            for column in 0..SIDE {
                let at = (row * SIDE + column) * 4;
                let on_desktop = desktop.contains(area.left + column as i32, area.top + row as i32);
                cells[row * SIDE + column] =
                    on_desktop.then(|| [bgra[at + 2], bgra[at + 1], bgra[at]]);
            }
        }
        Some(Self { cells })
    }

    /// The pixel at `column`, `row` (0 to [`SIDE`] - 1), if the desktop has it.
    pub fn cell(&self, column: usize, row: usize) -> Option<[u8; 3]> {
        if column >= SIDE || row >= SIDE {
            return None;
        }
        self.cells[row * SIDE + column]
    }

    /// The pixel under the pointer.
    pub fn center(&self) -> Option<[u8; 3]> {
        self.cell(CENTER, CENTER)
    }

    /// `#rrggbb` of the pixel under the pointer: what a click takes.
    pub fn center_hex(&self) -> Option<String> {
        self.center().map(to_hex)
    }
}

/// Where the bubble goes: at `offset` from the pointer, down and to the right; on the other side of
/// it, `flip_gap` away, where it would leave `bounds` (the screen the pointer is on); and kept in
/// `bounds` in any case. `offset` and `flip_gap` are larger than the half of the area read, so the
/// bubble is never over the pixels it shows.
pub(crate) fn place_bubble(
    pointer: (i32, i32),
    size: (i32, i32),
    bounds: Rect,
    offset: (i32, i32),
    flip_gap: i32,
) -> (i32, i32) {
    let (width, height) = size;
    let mut x = pointer.0 + offset.0;
    let mut y = pointer.1 + offset.1;
    if x + width > bounds.right {
        x = pointer.0 - flip_gap - width;
    }
    if y + height > bounds.bottom {
        y = pointer.1 - flip_gap - height;
    }
    (
        x.min(bounds.right - width).max(bounds.left),
        y.min(bounds.bottom - height).max(bounds.top),
    )
}

/// The size of the texts of the bubble on the screen it is shown on, in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Texts {
    /// The widest `#rrggbb`, and the height of the line it is on.
    pub hex: (i32, i32),
    /// The hint line.
    pub hint: (i32, i32),
}

/// The parts of the bubble, inside its window, in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Layout {
    pub size: (i32, i32),
    /// The radius of the corners of the window.
    pub radius: i32,
    /// A cell of the magnified area, in pixels.
    pub cell: i32,
    /// The magnified area.
    pub grid: Rect,
    /// The swatch before the code.
    pub chip: Rect,
    /// The code `#rrggbb`.
    pub code: Rect,
    /// `Click to pick · Esc to cancel`.
    pub hint: Rect,
    /// Where the bubble sits from the pointer.
    pub offset: (i32, i32),
    /// The gap to the pointer when the bubble is on its other side.
    pub flip_gap: i32,
}

/// `value` (given at 96 dpi) at `dpi`.
pub(crate) fn scaled(value: i32, dpi: u32) -> i32 {
    (value * dpi as i32 + 48) / 96
}

/// The layout of the bubble for a screen of `dpi`, whose texts measure `texts`: the magnified area
/// on top, the swatch and the code under it, the hint at the bottom, all centred.
pub(crate) fn layout(dpi: u32, texts: Texts) -> Layout {
    let px = |value: i32| scaled(value, dpi);
    let (cell, pad, gap) = (px(12), px(10), px(8));
    let grid_side = cell * SIDE as i32;
    let chip_side = px(14);
    let code_group = chip_side + px(6) + texts.hex.0;
    let inner = grid_side.max(texts.hint.0).max(code_group);
    let width = inner + 2 * pad;
    let centered = |extent: i32| (width - extent) / 2;

    let grid = Rect::new(centered(grid_side), pad, grid_side, grid_side);
    let row_height = texts.hex.1.max(chip_side);
    let row_top = grid.bottom + gap;
    let group_left = centered(code_group);
    let chip = Rect::new(
        group_left,
        row_top + (row_height - chip_side) / 2,
        chip_side,
        chip_side,
    );
    let code = Rect::new(
        group_left + chip_side + px(6),
        row_top + (row_height - texts.hex.1) / 2,
        texts.hex.0,
        texts.hex.1,
    );
    let hint = Rect::new(
        centered(texts.hint.0),
        row_top + row_height + px(4),
        texts.hint.0,
        texts.hint.1,
    );
    Layout {
        size: (width, hint.bottom + pad),
        radius: px(8),
        cell,
        grid,
        chip,
        code,
        hint,
        offset: (px(20), px(24)),
        flip_gap: px(14),
    }
}

impl Layout {
    /// The rectangle of the cell at `column`, `row` of the magnified area.
    pub fn cell_rect(&self, column: usize, row: usize) -> Rect {
        Rect::new(
            self.grid.left + column as i32 * self.cell,
            self.grid.top + row as i32 * self.cell,
            self.cell,
            self.cell,
        )
    }
}

/// Lets a refresh through at most once per `every_ms`, so that a pointer sending a thousand moves
/// a second costs what sixty cost.
#[derive(Debug, Default)]
pub(crate) struct Throttle {
    last: Option<u64>,
}

impl Throttle {
    /// Whether a refresh may run at `now_ms` (any clock that only goes up); if so, it is counted.
    pub fn due(&mut self, now_ms: u64, every_ms: u64) -> bool {
        match self.last {
            Some(last) if now_ms < last.saturating_add(every_ms) => false,
            _ => {
                self.last = Some(now_ms);
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DESKTOP: Rect = Rect {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };

    /// An area where the pixel of column `c` and row `r` is `[r, c, 7]` (blue first in the buffer).
    fn gradient() -> Vec<u8> {
        let mut bytes = Vec::new();
        for row in 0..SIDE {
            for column in 0..SIDE {
                bytes.extend_from_slice(&[7, column as u8, row as u8, 0]);
            }
        }
        bytes
    }

    #[test]
    fn the_area_is_eleven_pixels_with_the_pointer_in_the_middle() {
        let area = zone_rect((100, 200));
        assert_eq!((area.right - area.left, area.bottom - area.top), (11, 11));
        assert_eq!((area.left, area.top), (95, 195));
        assert!(area.contains(100, 200));
        assert_eq!(CENTER, 5);
        // The pointer's cell is the 6th of 11 on each axis: the same number of pixels on both sides.
        assert_eq!(100 - area.left, area.right - 1 - 100);
    }

    #[test]
    fn the_color_of_the_center_comes_from_the_same_reading_as_the_zone() {
        let area = zone_rect((100, 200));
        let zone = Zone::from_bgra(area, &gradient(), DESKTOP).unwrap();
        // Bytes are blue, green, red: the cell (c, r) holds red r, green c, blue 7.
        assert_eq!(zone.cell(0, 0), Some([0, 0, 7]));
        assert_eq!(zone.cell(10, 10), Some([10, 10, 7]));
        assert_eq!(zone.cell(3, 8), Some([8, 3, 7]));
        assert_eq!(zone.center(), Some([5, 5, 7]));
        assert_eq!(zone.center_hex().as_deref(), Some("#050507"));
        assert_eq!(zone.cell(11, 0), None);
        assert_eq!(zone.cell(0, 11), None);
    }

    #[test]
    fn a_buffer_of_the_wrong_size_is_no_zone() {
        let area = zone_rect((100, 200));
        assert!(Zone::from_bgra(area, &[], DESKTOP).is_none());
        assert!(Zone::from_bgra(area, &gradient()[..gradient().len() - 4], DESKTOP).is_none());
    }

    #[test]
    fn pixels_outside_the_desktop_are_marked_and_never_a_color() {
        // The pointer at the top left corner: the five rows above and columns to its left are gone.
        let area = zone_rect((0, 0));
        let zone = Zone::from_bgra(area, &gradient(), DESKTOP).unwrap();
        assert_eq!(zone.cell(0, 0), None);
        assert_eq!(zone.cell(4, 9), None);
        assert_eq!(zone.cell(9, 4), None);
        assert_eq!(
            zone.cell(5, 5),
            Some([5, 5, 7]),
            "the pointer's pixel is on it"
        );
        assert_eq!(zone.cell(10, 10), Some([10, 10, 7]));
        // The bottom right corner: the last pixel of the desktop is the pointer's.
        let area = zone_rect((1919, 1079));
        let zone = Zone::from_bgra(area, &gradient(), DESKTOP).unwrap();
        assert_eq!(zone.cell(6, 5), None);
        assert_eq!(zone.cell(5, 6), None);
        assert!(zone.center().is_some());
        // A desktop with its origin on the negative side (a screen left of the main one).
        let desktop = Rect::new(-1920, -200, 3840, 1280);
        let zone = Zone::from_bgra(zone_rect((-1917, 0)), &gradient(), desktop).unwrap();
        assert_eq!(zone.cell(1, 5), None, "x = -1921");
        assert!(zone.cell(2, 5).is_some(), "x = -1920, the first column");
        let zone = Zone::from_bgra(zone_rect((-1920, 0)), &gradient(), desktop).unwrap();
        assert_eq!(zone.cell(4, 5), None);
        assert!(zone.cell(5, 5).is_some());
    }

    #[test]
    fn a_click_off_the_desktop_takes_no_color() {
        // The center itself is off the desktop (a pointer past the last screen).
        let zone = Zone::from_bgra(zone_rect((1925, 500)), &gradient(), DESKTOP).unwrap();
        assert_eq!(zone.center(), None);
        assert_eq!(zone.center_hex(), None);
        // Black is a color, not a missing pixel.
        let black = vec![0; SIDE * SIDE * 4];
        let zone = Zone::from_bgra(zone_rect((50, 50)), &black, DESKTOP).unwrap();
        assert_eq!(zone.center_hex().as_deref(), Some("#000000"));
    }

    fn texts() -> Texts {
        Texts {
            hex: (58, 17),
            hint: (150, 15),
        }
    }

    #[test]
    fn the_bubble_sits_down_and_to_the_right_of_the_pointer() {
        let l = layout(96, texts());
        let (x, y) = place_bubble((400, 300), l.size, DESKTOP, l.offset, l.flip_gap);
        assert_eq!((x, y), (420, 324));
    }

    #[test]
    fn the_bubble_flips_at_the_edges_and_stays_on_the_screen() {
        for dpi in [96, 120, 144, 192] {
            let l = layout(dpi, texts());
            let bounds = DESKTOP;
            let mut points = Vec::new();
            for x in [0, 1, 300, 1700, 1800, 1900, 1919] {
                for y in [0, 1, 300, 900, 1000, 1070, 1079] {
                    points.push((x, y));
                }
            }
            for pointer in points {
                let (x, y) = place_bubble(pointer, l.size, bounds, l.offset, l.flip_gap);
                let bubble = Rect::new(x, y, l.size.0, l.size.1);
                assert!(bounds.encloses(&bubble), "{pointer:?} at {dpi}: {bubble:?}");
                assert!(
                    !bubble.intersects(&zone_rect(pointer)),
                    "{pointer:?} at {dpi}: the bubble covers what it shows"
                );
            }
        }
    }

    #[test]
    fn a_second_screen_on_the_negative_side_keeps_the_bubble_on_it() {
        let l = layout(96, texts());
        let screen = Rect::new(-1920, 0, 1920, 1080);
        let pointer = (-5, 1075);
        let (x, y) = place_bubble(pointer, l.size, screen, l.offset, l.flip_gap);
        let bubble = Rect::new(x, y, l.size.0, l.size.1);
        assert!(screen.encloses(&bubble));
        assert!(!bubble.intersects(&zone_rect(pointer)));
    }

    #[test]
    fn the_layout_fits_in_its_window_and_scales_with_the_screen() {
        let small = layout(96, texts());
        for dpi in [96, 120, 144, 192] {
            let l = layout(dpi, texts());
            let window = Rect::new(0, 0, l.size.0, l.size.1);
            for part in [l.grid, l.chip, l.code, l.hint] {
                assert!(window.encloses(&part), "{dpi}: {part:?} in {window:?}");
            }
            // Nothing overlaps: the grid, then the code row, then the hint.
            assert!(l.grid.bottom <= l.chip.top && l.grid.bottom <= l.code.top);
            assert!(l.chip.bottom <= l.hint.top && l.code.bottom <= l.hint.top);
            assert!(l.chip.right <= l.code.left);
            // The magnified area is eleven square cells and is centred.
            assert_eq!(l.grid.right - l.grid.left, l.cell * 11);
            assert_eq!(l.grid.left, l.size.0 - l.grid.right);
            // The corner of the last cell is the corner of the grid.
            let last = l.cell_rect(10, 10);
            assert_eq!((last.right, last.bottom), (l.grid.right, l.grid.bottom));
            // Larger screens give a larger bubble (the texts here do not grow with it).
            assert!(l.cell >= small.cell && l.size.1 >= small.size.1);
            assert!(
                l.offset.0 > 5 && l.flip_gap > 5,
                "clear of the 11 pixels read"
            );
        }
        assert_eq!(small.cell, 12);
        assert_eq!(layout(192, texts()).cell, 24);
    }

    #[test]
    fn a_wide_hint_widens_the_bubble_and_the_grid_stays_centred() {
        let wide = Texts {
            hex: (58, 17),
            hint: (260, 15),
        };
        let l = layout(96, wide);
        assert_eq!(l.size.0, 260 + 20);
        assert_eq!(l.grid.left, l.size.0 - l.grid.right);
        assert_eq!(l.hint.left, 10);
    }

    #[test]
    fn a_refresh_runs_once_per_interval() {
        let mut throttle = Throttle::default();
        assert!(throttle.due(1000, 16), "the first one always runs");
        assert!(!throttle.due(1001, 16));
        assert!(!throttle.due(1015, 16));
        assert!(throttle.due(1016, 16));
        assert!(!throttle.due(1020, 16));
        assert!(throttle.due(1100, 16));
        // A thousand moves in a second: sixty-odd refreshes.
        let mut throttle = Throttle::default();
        let runs = (0..1000).filter(|ms| throttle.due(*ms, 16)).count();
        assert!((60..=63).contains(&runs), "{runs}");
    }
}
