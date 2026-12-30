//! The cover of the Media Module: a track's thumbnail, decoded once, cropped to a square and
//! written as a PNG into the icon cache, so that the topic carries a URL and never pixels.
//!
//! Windows hands the thumbnail as a stream of whatever format the application chose (JPEG for
//! most). The decoding is Windows' own (`BitmapDecoder`); the PNG it is written as is made here,
//! with stored (uncompressed) deflate blocks: a 256 px cover is 256 KiB of cache for as long as the
//! track plays, and the host reads only 8-bit RGBA PNG.

use std::path::{Path, PathBuf};

use windows::Graphics::Imaging::{
    BitmapAlphaMode, BitmapBounds, BitmapDecoder, BitmapInterpolationMode, BitmapPixelFormat,
    BitmapTransform, ColorManagementMode, ExifOrientationMode,
};
use windows::Storage::Streams::{IRandomAccessStream, IRandomAccessStreamReference};
use windows::core::Interface;

/// Side of the square cover, in pixels: the Flyout draws 200 logical pixels, at up to 150 % scale.
pub(super) const SIDE: u32 = 300;
/// A thumbnail wider or taller than this is refused before it is decoded to memory.
const MAX_DIMENSION: u32 = 8_192;
/// Prefix of the cover files in the icon cache.
pub(super) const FILE_PREFIX: &str = "media-cover-";

/// How a `width` × `height` picture becomes the cover: scaled as a whole so that its short side is
/// the cover's (never enlarged), then cut to the centre square. `BitmapTransform` crops the
/// scaled picture, so the bounds are in the scaled picture's pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Plan {
    pub scaled: (u32, u32),
    /// Top left of the square, in the scaled picture.
    pub at: (u32, u32),
    /// Side of the cover.
    pub side: u32,
}

pub(super) fn plan(width: u32, height: u32) -> Plan {
    let short = width.min(height);
    let side = short.min(SIDE);
    let scale = |long: u32| (u64::from(long) * u64::from(side)).div_ceil(u64::from(short)) as u32;
    let scaled = (scale(width).max(side), scale(height).max(side));
    Plan {
        scaled,
        at: ((scaled.0 - side) / 2, (scaled.1 - side) / 2),
        side,
    }
}

/// The name of the cover file of track number `sequence`.
pub(super) fn file_name(sequence: u64) -> String {
    format!("{FILE_PREFIX}{sequence}.png")
}

/// Whether `name` is a cover file of this Module (what a start-up sweep may delete).
pub(super) fn is_cover_file(name: &str) -> bool {
    name.strip_prefix(FILE_PREFIX)
        .and_then(|rest| rest.strip_suffix(".png"))
        .is_some_and(|number| {
            !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
        })
}

/// Deletes the covers a previous run left in `cache`.
pub(super) fn sweep(cache: &Path) {
    let Ok(entries) = std::fs::read_dir(cache) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_str().is_some_and(is_cover_file) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Reads the thumbnail of a track and writes it as `file` of `cache`; `None` without a thumbnail, or
/// when it cannot be read. Blocks on Windows' own asynchronous calls: the caller is a worker thread
/// of the multithreaded apartment.
pub(super) fn save(
    thumbnail: &IRandomAccessStreamReference,
    cache: &Path,
    file: &str,
) -> Option<PathBuf> {
    let stream: IRandomAccessStream = thumbnail.OpenReadAsync().ok()?.join().ok()?.cast().ok()?;
    let decoder = BitmapDecoder::CreateAsync(&stream).ok()?.join().ok()?;
    let (width, height) = (decoder.PixelWidth().ok()?, decoder.PixelHeight().ok()?);
    if width == 0 || height == 0 || width > MAX_DIMENSION || height > MAX_DIMENSION {
        return None;
    }
    let plan = plan(width, height);
    let transform = BitmapTransform::new().ok()?;
    transform.SetScaledWidth(plan.scaled.0).ok()?;
    transform.SetScaledHeight(plan.scaled.1).ok()?;
    transform
        .SetInterpolationMode(BitmapInterpolationMode::Fant)
        .ok()?;
    transform
        .SetBounds(BitmapBounds {
            X: plan.at.0,
            Y: plan.at.1,
            Width: plan.side,
            Height: plan.side,
        })
        .ok()?;
    let pixels = decoder
        .GetPixelDataTransformedAsync(
            BitmapPixelFormat::Rgba8,
            BitmapAlphaMode::Straight,
            &transform,
            ExifOrientationMode::RespectExifOrientation,
            ColorManagementMode::DoNotColorManage,
        )
        .ok()?
        .join()
        .ok()?
        .DetachPixelData()
        .ok()?;
    let png = encode_png(&pixels, plan.side, plan.side)?;
    let path = cache.join(file);
    std::fs::write(&path, png).ok()?;
    Some(path)
}

// ── PNG ──────────────────────────────────────────────────────────────────────────────────────

/// An 8-bit RGBA PNG of `rgba` (`width` × `height` pixels, rows top to bottom), its image data in
/// stored deflate blocks. `None` when the pixels do not fill the picture.
pub(super) fn encode_png(rgba: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    let row = (width as usize).checked_mul(4)?;
    if width == 0 || height == 0 || rgba.len() != row.checked_mul(height as usize)? {
        return None;
    }
    let mut raw = Vec::with_capacity((row + 1) * height as usize);
    for line in rgba.chunks_exact(row) {
        raw.push(0); // filter: none
        raw.extend_from_slice(line);
    }
    // zlib: header, stored blocks of at most 65 535 bytes, Adler-32.
    let mut zlib = vec![0x78, 0x01];
    let mut blocks = raw.chunks(65_535).peekable();
    while let Some(block) = blocks.next() {
        zlib.push(u8::from(blocks.peek().is_none()));
        let length = block.len() as u16;
        zlib.extend_from_slice(&length.to_le_bytes());
        zlib.extend_from_slice(&(!length).to_le_bytes());
        zlib.extend_from_slice(block);
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    let mut header = Vec::with_capacity(13);
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&[8, 6, 0, 0, 0]); // 8 bits, RGBA, deflate, no filter, no interlace
    chunk(&mut png, b"IHDR", &header);
    chunk(&mut png, b"IDAT", &zlib);
    chunk(&mut png, b"IEND", &[]);
    Some(png)
}

fn chunk(png: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    png.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = png.len();
    png.extend_from_slice(kind);
    png.extend_from_slice(data);
    let crc = crc32(&png[start..]);
    png.extend_from_slice(&crc.to_be_bytes());
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for byte in data {
        a = (a + u32::from(*byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for byte in data {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads back what [`encode_png`] writes: the picture's size and its RGBA pixels.
    fn decode(png: &[u8]) -> (u32, u32, Vec<u8>) {
        assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
        let mut at = 8;
        let (mut width, mut height, mut zlib) = (0, 0, Vec::new());
        let mut ended = false;
        while at < png.len() {
            let length = u32::from_be_bytes(png[at..at + 4].try_into().unwrap()) as usize;
            let kind = &png[at + 4..at + 8];
            let data = &png[at + 8..at + 8 + length];
            let crc =
                u32::from_be_bytes(png[at + 8 + length..at + 12 + length].try_into().unwrap());
            assert_eq!(crc, crc32(&png[at + 4..at + 8 + length]), "{kind:?}");
            match kind {
                b"IHDR" => {
                    width = u32::from_be_bytes(data[..4].try_into().unwrap());
                    height = u32::from_be_bytes(data[4..8].try_into().unwrap());
                    assert_eq!(&data[8..], &[8, 6, 0, 0, 0]);
                }
                b"IDAT" => zlib.extend_from_slice(data),
                b"IEND" => ended = true,
                other => panic!("unexpected chunk {other:?}"),
            }
            at += 12 + length;
        }
        assert!(ended);
        assert_eq!(&zlib[..2], &[0x78, 0x01]);
        let mut raw = Vec::new();
        let mut at = 2;
        loop {
            let last = zlib[at] == 1;
            let length = u16::from_le_bytes(zlib[at + 1..at + 3].try_into().unwrap());
            let inverse = u16::from_le_bytes(zlib[at + 3..at + 5].try_into().unwrap());
            assert_eq!(inverse, !length);
            raw.extend_from_slice(&zlib[at + 5..at + 5 + length as usize]);
            at += 5 + length as usize;
            if last {
                break;
            }
        }
        assert_eq!(
            u32::from_be_bytes(zlib[at..at + 4].try_into().unwrap()),
            adler32(&raw)
        );
        assert_eq!(at + 4, zlib.len());
        let row = width as usize * 4 + 1;
        let pixels = raw
            .chunks_exact(row)
            .flat_map(|line| {
                assert_eq!(line[0], 0);
                line[1..].to_vec()
            })
            .collect();
        (width, height, pixels)
    }

    #[test]
    fn a_small_picture_round_trips() {
        let rgba: Vec<u8> = (0..3 * 2 * 4).map(|byte| byte as u8).collect();
        let png = encode_png(&rgba, 3, 2).unwrap();
        assert_eq!(decode(&png), (3, 2, rgba));
    }

    #[test]
    fn a_picture_larger_than_one_stored_block_round_trips() {
        // 300 × 300 × 4 bytes spans several 65 535-byte blocks.
        let rgba: Vec<u8> = (0..SIDE * SIDE * 4).map(|n| (n % 251) as u8).collect();
        let png = encode_png(&rgba, SIDE, SIDE).unwrap();
        assert_eq!(decode(&png), (SIDE, SIDE, rgba));
    }

    #[test]
    fn pixels_that_do_not_fill_the_picture_are_refused() {
        assert!(encode_png(&[0; 8], 3, 1).is_none());
        assert!(encode_png(&[], 0, 0).is_none());
        assert!(encode_png(&[0; 4], 1, 2).is_none());
    }

    #[test]
    fn the_checksums_are_the_standard_ones() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        assert_eq!(adler32(b"Wikipedia"), 0x11e6_0398);
    }

    #[test]
    fn the_cover_is_the_centre_square_of_the_scaled_picture() {
        // 16:9: scaled to 533 × 300, the middle 300 columns.
        assert_eq!(
            plan(1280, 720),
            Plan {
                scaled: (534, 300),
                at: (117, 0),
                side: 300
            }
        );
        // A thumbnail smaller than the cover is not enlarged.
        assert_eq!(
            plan(336, 188),
            Plan {
                scaled: (336, 188),
                at: (74, 0),
                side: 188
            }
        );
        assert_eq!(
            plan(500, 500),
            Plan {
                scaled: (300, 300),
                at: (0, 0),
                side: 300
            }
        );
        // Portrait.
        let tall = plan(200, 640);
        assert_eq!((tall.scaled.0, tall.side), (200, 200));
        assert!(tall.scaled.1 >= tall.side);
        // The square always lies inside the scaled picture.
        for (w, h) in [(1, 1), (7, 3), (1920, 1080), (333, 4000), (4000, 333)] {
            let p = plan(w, h);
            assert!(
                p.at.0 + p.side <= p.scaled.0 && p.at.1 + p.side <= p.scaled.1,
                "{w}x{h}"
            );
        }
    }

    #[test]
    fn only_this_modules_files_are_covers() {
        assert_eq!(file_name(7), "media-cover-7.png");
        assert!(is_cover_file(&file_name(7)));
        for other in [
            "media-cover-.png",
            "media-cover-x.png",
            "media-cover-7.jpg",
            "app.png",
            "media-cover-7.png.tmp",
        ] {
            assert!(!is_cover_file(other), "{other}");
        }
    }
}
