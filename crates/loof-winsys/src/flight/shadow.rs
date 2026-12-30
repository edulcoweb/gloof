//! The drop shadow of a flying window: the picture of a window flies with the shadow DWM
//! draws around it, so that the real shadow does not pop in when the restored window appears
//! under its picture, nor go at once when a minimized window gives way to it.
//!
//! The shadow is DWM's own, measured over white around a Notepad window
//! (active window, 96 DPI): about 30 px above
//! the window, 46 on its sides and 81 under it, darkest under the bottom edge.
//! Measured on three sizes, DWM stretches it as a nine-grid: its corners keep their size, its
//! edges are stretched with the window, a gradient included (the edges darken toward their
//! middle over the whole length). The texture (`assets/flight-shadow.png`, alpha only) is that
//! measure, its edges brought to [`STRIP`] pixels; [`slices`] lays it around a window the same
//! way, scaled with the monitor's DPI and with the flying picture.
//!
//! DWM does not blend the same alpha the same way on an SDR and an HDR screen: on SDR, the
//! texture's alpha comes out as is (in sRGB values); on HDR, lighter (`1 - a` raised to 0.85),
//! while DWM's own shadow comes out lighter on HDR than on SDR by another law. Hence two
//! textures, each the measure on its kind of screen (the HDR one corrected by that exponent),
//! each checked against the real shadow on its screen (`FLASH_SHADOW=ours`).
//!
//! Drawn by DWM: eight thumbnails of one cloaked layered window holding the texture, each showing
//! one tile, in the flight's overlay under the window's thumbnail. No blur and no drawing per
//! frame, only their rectangles and opacity.

use super::Rect;

/// How far the texture reaches out of the window's frame at 96 DPI, pixels: left, top, right,
/// bottom (the measure, with a few pixels of zeros).
pub const OUTSIDE: [i32; 4] = [50, 36, 50, 88];
/// How far each corner tile reaches into the window, 96 DPI: past it, the edges stretch.
pub const CORNER: i32 = 24;
/// The length the texture's edges are brought to, pixels.
pub const STRIP: i32 = 256;
/// The radius of the window's rounded corners, 96 DPI: under them, outside the window's shape,
/// the shadow shows.
pub const RADIUS: f32 = 8.;

/// The textures, alpha only (8-bit grayscale PNG): for an SDR screen, and for an HDR one.
const TEXTURE_SDR: &[u8] = include_bytes!("../../assets/flight-shadow-sdr.png");
const TEXTURE_HDR: &[u8] = include_bytes!("../../assets/flight-shadow-hdr.png");

/// The size of the texture, pixels.
pub const fn texture_size() -> (i32, i32) {
    let [left, top, right, bottom] = OUTSIDE;
    (
        left + 2 * CORNER + STRIP + right,
        top + 2 * CORNER + STRIP + bottom,
    )
}

/// The texture for an SDR or an `hdr` screen as premultiplied black pixels (`0xAA000000`),
/// top-down rows of [`texture_size`]. `None` if the embedded picture does not have that size.
pub fn pixels(hdr: bool) -> Option<Vec<u32>> {
    let texture = if hdr { TEXTURE_HDR } else { TEXTURE_SDR };
    let mut decoder = png::Decoder::new(std::io::Cursor::new(texture));
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().ok()?;
    let mut buffer = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buffer).ok()?;
    let (width, height) = texture_size();
    if info.width as i32 != width
        || info.height as i32 != height
        || info.color_type != png::ColorType::Grayscale
        || info.bit_depth != png::BitDepth::Eight
    {
        return None;
    }
    Some(
        buffer[..info.buffer_size()]
            .iter()
            .map(|&alpha| u32::from(alpha) << 24)
            .collect(),
    )
}

/// The eight tiles of the shadow around `frame` (where DWM draws the window), at `scale` (the
/// monitor's DPI over 96, times the size of the flying picture over the window's): pairs of the
/// rectangle in the texture and where it is shown. A window narrower or lower than its two
/// corners squeezes them.
pub fn slices(frame: Rect, scale: f32) -> [(Rect, Rect); 8] {
    let [left, top, right, bottom] = OUTSIDE;
    let (width, height) = texture_size();
    let s = |v: i32| (v as f32 * scale).round() as i32;
    let corner_x = s(CORNER).min(frame.width() / 2);
    let corner_y = s(CORNER).min(frame.height() / 2);
    // Columns and rows: in the texture, then on screen.
    let cols = [
        (0, left + CORNER),
        (left + CORNER, left + CORNER + STRIP),
        (left + CORNER + STRIP, width),
    ];
    let rows = [
        (0, top + CORNER),
        (top + CORNER, top + CORNER + STRIP),
        (top + CORNER + STRIP, height),
    ];
    let screen_cols = [
        (frame.left - s(left), frame.left + corner_x),
        (frame.left + corner_x, frame.right - corner_x),
        (frame.right - corner_x, frame.right + s(right)),
    ];
    let screen_rows = [
        (frame.top - s(top), frame.top + corner_y),
        (frame.top + corner_y, frame.bottom - corner_y),
        (frame.bottom - corner_y, frame.bottom + s(bottom)),
    ];
    let mut tiles = [(Rect::default(), Rect::default()); 8];
    let mut n = 0;
    for (row, (screen_row, source_row)) in screen_rows.iter().zip(rows).enumerate() {
        for (col, (screen_col, source_col)) in screen_cols.iter().zip(cols).enumerate() {
            if row == 1 && col == 1 {
                continue;
            }
            tiles[n] = (
                Rect::new(source_col.0, source_row.0, source_col.1, source_row.1),
                Rect::new(screen_col.0, screen_row.0, screen_col.1, screen_row.1),
            );
            n += 1;
        }
    }
    tiles
}

/// The opacity of the shadow at `t` (0 → 1) of a flight: whole at the window's end, none at the
/// icon's, following the picture's own path ([`super::frame`]).
pub fn opacity(t: f32, toward_icon: bool) -> u8 {
    (255. * (1. - super::at_icon(t, toward_icon))).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_textures_are_the_measured_shadow() {
        for hdr in [false, true] {
            the_texture_is_a_shadow(
                &pixels(hdr).expect("the embedded texture has the announced size"),
            );
        }
    }

    fn the_texture_is_a_shadow(pixels: &[u32]) {
        let (width, height) = texture_size();
        let alpha = |x: i32, y: i32| (pixels[(y * width + x) as usize] >> 24) as u8;
        let [left, top, right, bottom] = OUTSIDE;
        let (mid_x, mid_y) = (width / 2, height / 2);
        // Under the window's middle, darker than over it; nothing inside the window.
        assert!(alpha(mid_x, height - bottom) > alpha(mid_x, top - 1));
        assert!(alpha(mid_x, height - bottom) > 80);
        assert_eq!(alpha(mid_x, mid_y), 0);
        // Nothing at the texture's outer edges.
        assert_eq!(alpha(mid_x, 0), 0);
        assert_eq!(alpha(0, mid_y), 0);
        assert_eq!(alpha(width - 1, mid_y), 0);
        assert_eq!(alpha(mid_x, height - 1), 0);
        // Symmetric left and right.
        let (l, r) = (alpha(left - 2, mid_y), alpha(width - right + 1, mid_y));
        assert!(l.abs_diff(r) < 12, "{l} {r}");
        // The pixels are premultiplied black.
        assert!(pixels.iter().all(|p| p & 0x00ff_ffff == 0));
    }

    #[test]
    fn the_tiles_surround_the_window_and_keep_their_corners() {
        let frame = Rect::new(100, 100, 1100, 700);
        let tiles = slices(frame, 1.);
        let [left, top, right, bottom] = OUTSIDE;
        let (width, height) = texture_size();
        // The corners are shown at their size, the edges stretched between them.
        let (source, shown) = tiles[0];
        assert_eq!(source, Rect::new(0, 0, left + CORNER, top + CORNER));
        assert_eq!(
            shown,
            Rect::new(100 - left, 100 - top, 100 + CORNER, 100 + CORNER)
        );
        let (source, shown) = tiles[1];
        assert_eq!(source.width(), STRIP);
        assert_eq!(
            shown,
            Rect::new(100 + CORNER, 100 - top, 1100 - CORNER, 100 + CORNER)
        );
        let (source, shown) = tiles[7];
        assert_eq!(
            source,
            Rect::new(
                width - right - CORNER,
                height - bottom - CORNER,
                width,
                height
            )
        );
        assert_eq!(
            shown,
            Rect::new(1100 - CORNER, 700 - CORNER, 1100 + right, 700 + bottom)
        );
        // Together they cover the frame's surroundings, the frame's middle left out.
        let union = tiles.iter().fold(tiles[0].1, |u, (_, r)| u.union(*r));
        assert_eq!(
            union,
            Rect::new(100 - left, 100 - top, 1100 + right, 700 + bottom)
        );
    }

    #[test]
    fn the_shadow_scales_and_a_small_window_squeezes_its_corners() {
        let tiles = slices(Rect::new(0, 0, 1000, 600), 1.5);
        let [left, ..] = OUTSIDE;
        let expected = (left as f32 * 1.5).round() as i32;
        assert_eq!(tiles[0].1.left, -expected);
        let tiles = slices(Rect::new(0, 0, 20, 10), 1.);
        // The corners meet in the middle, the edges have no length.
        assert_eq!(tiles[0].1.right, 10);
        assert_eq!(tiles[1].1.width(), 0);
        assert_eq!(tiles[3].1.height(), 0);
    }

    #[test]
    fn the_shadow_is_whole_at_the_window_and_gone_at_the_icon() {
        assert_eq!(opacity(0., true), 255);
        assert_eq!(opacity(1., true), 0);
        assert_eq!(opacity(0., false), 0);
        assert_eq!(opacity(1., false), 255);
        // Halfway, the picture is still nearer the window: so is its shadow.
        assert!(opacity(0.5, true) > 128 && opacity(0.5, false) > 128);
    }
}
