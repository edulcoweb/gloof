//! Icons of the installed and pinned applications: where the core caches them, and how
//! one is reduced to the size a tile or a row shows. "Manage applications" (`manage.rs`) and the
//! kit's application picker both read them from here.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{Image, ImageFormat};

/// Side of an icon in the thumbnails: twice the 24 px of a row, for a 200 % display.
const ICON_SIDE: u32 = 48;

/// The icon cache of the session profile, where the core writes the PNG behind each icon URL.
pub(super) fn icon_cache() -> Option<PathBuf> {
    loof_profile::Profile::current().ok()?.icon_cache_dir()
}

/// The cache file behind an icon URL of the core; `None` for anything but a plain file name.
fn icon_file(cache: &Path, url: &str) -> Option<PathBuf> {
    let name = url.strip_prefix("https://loof.icons/")?;
    let plain = !name.is_empty()
        && !name.contains("..")
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'));
    plain.then(|| cache.join(name))
}

fn decode_rgba(bytes: &[u8]) -> Option<(Vec<u8>, usize, usize)> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .ok()?;
    let mut buffer = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buffer).ok()?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    buffer.truncate(info.buffer_size());
    Some((buffer, info.width as usize, info.height as usize))
}

/// Box-filters `rgba` down to a square of `side` pixels, colours weighted by their alpha. An
/// image already that small is returned as is.
fn downsample(rgba: Vec<u8>, width: usize, height: usize, side: usize) -> (Vec<u8>, usize, usize) {
    if width <= side || height <= side || rgba.len() < width * height * 4 {
        return (rgba, width, height);
    }
    let mut out = vec![0u8; side * side * 4];
    for y in 0..side {
        let (y0, y1) = (y * height / side, ((y + 1) * height / side).min(height));
        for x in 0..side {
            let (x0, x1) = (x * width / side, ((x + 1) * width / side).min(width));
            let (mut sum, mut alpha_sum, mut count) = ([0f32; 3], 0f32, 0f32);
            for source_y in y0..y1 {
                for source_x in x0..x1 {
                    let pixel = &rgba[(source_y * width + source_x) * 4..][..4];
                    let alpha = f32::from(pixel[3]) / 255.;
                    for channel in 0..3 {
                        sum[channel] += f32::from(pixel[channel]) * alpha;
                    }
                    alpha_sum += alpha;
                    count += 1.;
                }
            }
            let target = &mut out[(y * side + x) * 4..][..4];
            if alpha_sum > 0. {
                for channel in 0..3 {
                    target[channel] = (sum[channel] / alpha_sum).round() as u8;
                }
                target[3] = (alpha_sum / count * 255.).round() as u8;
            }
        }
    }
    (out, side, side)
}

/// The row icon behind `url`: the cached PNG (256 px) reduced to what a row shows, so that a long
/// list does not keep megabytes of pixels.
pub(super) fn thumbnail(cache: &Path, url: &str) -> Option<Arc<Image>> {
    let bytes = std::fs::read(icon_file(cache, url)?).ok()?;
    let (rgba, width, height) = decode_rgba(&bytes)?;
    let (rgba, width, height) = downsample(rgba, width, height, ICON_SIDE as usize);
    let png = loof_gpui_kit::png::encode_rgba(width as u32, height as u32, &rgba);
    Some(Arc::new(Image::from_bytes(ImageFormat::Png, png)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_icon_url_only_names_a_plain_file_of_the_cache() {
        let cache = Path::new("C:\\cache");
        assert_eq!(
            icon_file(cache, "https://loof.icons/ab12.png"),
            Some(cache.join("ab12.png"))
        );
        for refused in [
            "https://loof.icons/",
            "https://loof.icons/../secret.png",
            "https://loof.icons/a/b.png",
            "https://loof.icons/a\\b.png",
            "https://example.com/ab12.png",
            "C:\\Windows\\icon.png",
        ] {
            assert_eq!(icon_file(cache, refused), None, "{refused}");
        }
    }

    #[test]
    fn a_large_icon_is_reduced_and_a_small_one_is_kept() {
        // 4×4, left half opaque red, right half transparent: reduced to 2×2.
        let mut rgba = Vec::new();
        for _ in 0..4 {
            rgba.extend_from_slice(&[255, 0, 0, 255, 255, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0, 0]);
        }
        let (small, width, height) = downsample(rgba.clone(), 4, 4, 2);
        assert_eq!((width, height), (2, 2));
        assert_eq!(&small[0..4], &[255, 0, 0, 255]);
        assert_eq!(&small[4..8], &[0, 0, 0, 0]);
        let (kept, width, height) = downsample(rgba.clone(), 4, 4, 8);
        assert_eq!((kept, width, height), (rgba, 4, 4));
    }
}
