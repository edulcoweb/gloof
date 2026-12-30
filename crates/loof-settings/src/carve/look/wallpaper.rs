//! The main colors of the desktop picture, offered under `Accent color`, first on its line of choice.
//!
//! The colors come from the wallpaper **file**, never from the screen: [`loof_winsys::wallpaper`]
//! reads it, the image is decoded and reduced, and the extractor ([`loof_color::extract`])
//! ranks its colorful clusters ([`loof_color::extract_wallpaper`]): up to three, kept apart by their
//! distance in OKLab and not by hue, so a picture of one hue still gives its light, middle and dark
//! tones. All of it runs in a task, off the thread of the UI; the swatches show when the task has
//! colors to offer and not before, so nothing is drawn for a solid color, a missing file, a format
//! the decoder does not read, or a gray picture.
//!
//! # Cache
//!
//! The colors are kept by [`loof_winsys::wallpaper::current_stamp`] (the path, the size and the
//! modification date of the file, hashed): opening Carve again on the same picture asks the system
//! for the stamp, finds it unchanged, and decodes nothing. Another picture, or the same one edited,
//! has another stamp and is read again. A picture that gave no color is cached like one that did.
//! The cache lives in the process, which stays between two Carves.
//!
//! The screen with a different wallpaper is not looked for: `SPI_GETDESKWALLPAPER` names the
//! picture of the primary screen, and that is the one read.

use futures::channel::oneshot;
use gpui::Context;
use loof_color::{extract_wallpaper, to_hex};

use crate::app::Shell;

/// The side the picture is reduced to before it is read: the extractor samples at most 4096 pixels
/// anyway, and a reduction by averaging keeps the weight of the large areas.
const REDUCED_SIDE: u32 = 128;

/// The largest wallpaper file read: a 4K PNG is a dozen megabytes.
const MAX_FILE_BYTES: usize = 48 * 1024 * 1024;

/// The colors of the wallpaper as Carve knows them.
#[derive(Debug, Default)]
pub(crate) struct WallpaperColors {
    /// The stamp of the file the colors were read from.
    stamp: Option<u64>,
    /// `#rrggbb`, best first. Empty: nothing to offer.
    colors: Vec<String>,
    /// A task is reading.
    running: bool,
}

/// What a task found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Found {
    /// The file is the one the colors are already from.
    Unchanged,
    /// The colors of a file (none, for a picture with no hue to offer).
    Palette { stamp: u64, colors: Vec<String> },
    /// No picture: a solid color, no file, a file that cannot be read.
    Nothing,
}

impl WallpaperColors {
    /// The swatches to draw: empty until there is something to offer.
    pub fn colors(&self) -> &[String] {
        &self.colors
    }

    /// A task starts now, knowing what the cache holds. `None`: one is already running.
    pub fn begin(&mut self) -> Option<Option<u64>> {
        if self.running {
            return None;
        }
        self.running = true;
        Some(self.stamp)
    }

    /// The task's answer. `true` if the swatches changed (the window repaints).
    pub fn adopt(&mut self, found: Found) -> bool {
        self.running = false;
        match found {
            Found::Unchanged => false,
            Found::Palette { stamp, colors } => {
                let changed = self.colors != colors;
                self.stamp = Some(stamp);
                self.colors = colors;
                changed
            }
            Found::Nothing => {
                let changed = !self.colors.is_empty();
                self.stamp = None;
                self.colors.clear();
                changed
            }
        }
    }

    /// For the demos of the captures: the swatches, as if a task had found them.
    pub fn with_colors(colors: &[&str]) -> Self {
        Self {
            stamp: Some(0),
            colors: colors.iter().map(|hex| (*hex).to_owned()).collect(),
            running: false,
        }
    }
}

/// The colors of a picture file, best first, `#rrggbb`: three at most, fewer when the picture has
/// fewer distinct colors. Empty when it cannot be decoded or has no hue to offer (gray, white,
/// black).
pub(crate) fn palette_of(bytes: &[u8]) -> Vec<String> {
    let Ok(picture) = image::load_from_memory(bytes) else {
        return Vec::new();
    };
    let reduced = picture.thumbnail(REDUCED_SIDE, REDUCED_SIDE).to_rgba8();
    extract_wallpaper(reduced.as_raw(), reduced.width(), reduced.height())
        .map(|found| {
            found
                .swatches
                .iter()
                .map(|swatch| to_hex(swatch.rgb))
                .collect()
        })
        .unwrap_or_default()
}

/// What a task does, over the two things it reads: the stamp of the wallpaper file and its bytes.
/// The bytes are only asked for when the stamp is not the one the cache holds.
pub(crate) fn refresh(
    known: Option<u64>,
    stamp: impl FnOnce() -> Option<u64>,
    read: impl FnOnce() -> Option<Vec<u8>>,
) -> Found {
    let Some(stamp) = stamp() else {
        return Found::Nothing;
    };
    if known == Some(stamp) {
        return Found::Unchanged;
    }
    match read() {
        Some(bytes) => Found::Palette {
            stamp,
            colors: palette_of(&bytes),
        },
        None => Found::Nothing,
    }
}

impl Shell {
    /// Carve opens: reads the wallpaper again in a task if its file is not the one the swatches
    /// came from. Nothing runs during a test session, whose machine has any wallpaper.
    pub(crate) fn look_wallpaper_refresh(&mut self, cx: &mut Context<Self>) {
        if crate::ui_prefs::test_session() {
            return;
        }
        let Some(known) = self.look.wallpaper.begin() else {
            return;
        };
        let (sender, receiver) = oneshot::channel();
        std::thread::spawn(move || {
            let found = refresh(known, loof_winsys::wallpaper::current_stamp, || {
                loof_winsys::wallpaper::read_current(MAX_FILE_BYTES)
                    .ok()
                    .map(|file| file.bytes)
            });
            let _ = sender.send(found);
        });
        cx.spawn(async move |this, cx| {
            let found = receiver.await.unwrap_or(Found::Nothing);
            let _ = this.update(cx, |shell, cx| {
                if shell.look.wallpaper.adopt(found) {
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    /// A PNG of `width` by `height`, `pixel(x, y)` for each pixel.
    fn png(width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; 3]) -> Vec<u8> {
        let mut picture = image::RgbImage::new(width, height);
        for (x, y, out) in picture.enumerate_pixels_mut() {
            *out = image::Rgb(pixel(x, y));
        }
        let mut bytes = Vec::new();
        picture
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        bytes
    }

    #[test]
    fn a_two_hue_picture_gives_its_two_hues_biggest_first() {
        // Three quarters teal, one quarter orange, on a large picture (it is reduced).
        let bytes = png(640, 360, |x, _| {
            if x < 480 {
                [0x1f, 0x9d, 0xa6]
            } else {
                [0xe8, 0x7a, 0x1e]
            }
        });
        let colors = palette_of(&bytes);
        assert_eq!(colors.len(), 2, "{colors:?}");
        assert_eq!(colors[0], "#1f9da6");
        assert_eq!(colors[1], "#e87a1e");
    }

    #[test]
    fn a_picture_of_one_brown_gives_three_swatches() {
        // A desk: light, middle and dark brown in bands, as large areas of one hue.
        let bytes = png(640, 360, |x, _| match x / 214 {
            0 => [0xc9, 0xa7, 0x7c],
            1 => [0x8a, 0x6a, 0x45],
            _ => [0x3b, 0x2a, 0x1a],
        });
        let colors = palette_of(&bytes);
        assert_eq!(colors.len(), 3, "{colors:?}");
        for expected in ["#c9a77c", "#8a6a45", "#3b2a1a"] {
            assert!(colors.iter().any(|color| color == expected), "{colors:?}");
        }
    }

    #[test]
    fn a_jpeg_is_read_like_a_png() {
        let mut picture = image::RgbImage::new(256, 144);
        for pixel in picture.pixels_mut() {
            *pixel = image::Rgb([0x30, 0x60, 0xe0]);
        }
        let mut bytes = Vec::new();
        picture
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Jpeg,
            )
            .unwrap();
        let colors = palette_of(&bytes);
        assert_eq!(colors.len(), 1, "{colors:?}");
        // Lossy: the color is the picture's within a few steps.
        let [red, green, blue] = loof_color::parse_hex(&colors[0]).unwrap();
        assert!(red.abs_diff(0x30) <= 8 && green.abs_diff(0x60) <= 8 && blue.abs_diff(0xe0) <= 8);
    }

    #[test]
    fn at_most_three_swatches_each_a_different_color() {
        // Eight vivid hues in vertical bands.
        let hues = [
            [0xe0, 0x30, 0x30],
            [0xe0, 0x90, 0x20],
            [0xd8, 0xd8, 0x20],
            [0x30, 0xc0, 0x30],
            [0x20, 0xc0, 0xc0],
            [0x30, 0x60, 0xe0],
            [0x80, 0x40, 0xe0],
            [0xe0, 0x40, 0xb0],
        ];
        let bytes = png(800, 200, |x, _| hues[(x / 100) as usize]);
        let colors = palette_of(&bytes);
        assert_eq!(colors.len(), 3, "three swatches: {colors:?}");
        let mut distinct = colors.clone();
        distinct.sort();
        distinct.dedup();
        assert_eq!(distinct.len(), colors.len());
    }

    #[test]
    fn a_gray_picture_a_solid_gray_and_a_file_that_is_no_picture_offer_nothing() {
        assert!(palette_of(&png(64, 64, |x, _| [(x * 4) as u8; 3])).is_empty());
        assert!(palette_of(&png(8, 8, |_, _| [0x80; 3])).is_empty());
        assert!(palette_of(b"not a picture").is_empty());
        assert!(palette_of(&[]).is_empty());
        // A PNG cut short is unreadable, not a panic.
        let bytes = png(64, 64, |_, _| [0xe0, 0x30, 0x30]);
        assert!(palette_of(&bytes[..bytes.len() / 2]).is_empty());
    }

    #[test]
    fn the_same_stamp_reads_the_file_once() {
        let bytes = png(32, 32, |_, _| [0x30, 0x60, 0xe0]);
        let reads = Cell::new(0);
        let read = || {
            reads.set(reads.get() + 1);
            Some(bytes.clone())
        };

        let mut colors = WallpaperColors::default();
        let known = colors.begin().unwrap();
        assert_eq!(known, None);
        let found = refresh(known, || Some(7), read);
        assert!(colors.adopt(found), "the group appears");
        assert_eq!(colors.colors(), ["#3060e0"]);
        assert_eq!(reads.get(), 1);

        // Carve opens again on the same file: the stamp is looked at, the file is not.
        let known = colors.begin().unwrap();
        assert_eq!(known, Some(7));
        let found = refresh(known, || Some(7), read);
        assert_eq!(found, Found::Unchanged);
        assert!(!colors.adopt(found));
        assert_eq!(reads.get(), 1);
        assert_eq!(colors.colors(), ["#3060e0"]);

        // The wallpaper changed (another path or date, so another stamp): read again.
        let known = colors.begin().unwrap();
        let other = png(32, 32, |_, _| [0xe0, 0x30, 0x30]);
        let found = refresh(known, || Some(8), || Some(other.clone()));
        assert!(colors.adopt(found));
        assert_eq!(colors.colors(), ["#e03030"]);
    }

    #[test]
    fn a_picture_with_no_hue_is_cached_too() {
        let gray = png(16, 16, |_, _| [0x80; 3]);
        let reads = Cell::new(0);
        let found = refresh(
            None,
            || Some(3),
            || {
                reads.set(reads.get() + 1);
                Some(gray.clone())
            },
        );
        assert_eq!(
            found,
            Found::Palette {
                stamp: 3,
                colors: Vec::new()
            }
        );
        let mut colors = WallpaperColors::default();
        colors.begin();
        assert!(!colors.adopt(found), "nothing to draw, nothing changed");
        let known = colors.begin().unwrap();
        let found = refresh(
            known,
            || Some(3),
            || {
                reads.set(reads.get() + 1);
                None
            },
        );
        assert_eq!(found, Found::Unchanged);
        assert_eq!(reads.get(), 1);
    }

    #[test]
    fn no_file_or_an_unreadable_one_takes_the_group_away() {
        let mut colors = WallpaperColors::with_colors(&["#3060e0"]);
        // No wallpaper file (a solid color, a slideshow with no current picture).
        let known = colors.begin().unwrap();
        let found = refresh(known, || None, || panic!("no stamp, no read"));
        assert_eq!(found, Found::Nothing);
        assert!(colors.adopt(found));
        assert!(colors.colors().is_empty());
        // The file is there but cannot be read: still nothing, and asked again at the next Carve.
        let known = colors.begin().unwrap();
        assert_eq!(known, None);
        let found = refresh(known, || Some(5), || None);
        assert_eq!(found, Found::Nothing);
        assert!(!colors.adopt(found));
    }

    #[test]
    fn one_task_at_a_time() {
        let mut colors = WallpaperColors::default();
        assert!(colors.begin().is_some());
        assert!(colors.begin().is_none());
        colors.adopt(Found::Unchanged);
        assert!(colors.begin().is_some());
    }
}
