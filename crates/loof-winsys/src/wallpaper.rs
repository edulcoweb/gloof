//! The desktop wallpaper of the current user, read only when a Setup is shared with it embedded.
//!
//! gloof never changes the wallpaper and never reports its path: the path stays inside this module
//! and the caller gets the bytes, the sniffed image kind and nothing else. A path names the user
//! (`C:\Users\<name>\…`), so it must not travel.

use std::collections::hash_map::DefaultHasher;
use std::fs::File;
use std::hash::{Hash, Hasher};
use std::io::Read;
use std::path::{Path, PathBuf};

use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETDESKWALLPAPER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};

/// The kind of image a wallpaper file holds, from its first bytes (the extension of Windows'
/// `TranscodedWallpaper` is none, and an extension proves nothing).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageKind {
    Png,
    Jpeg,
    Webp,
}

impl ImageKind {
    /// The file extension of the kind, without the dot.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
        }
    }

    /// The kind `bytes` start like, if it is one of the three.
    pub fn sniff(bytes: &[u8]) -> Option<Self> {
        if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
            Some(Self::Png)
        } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            Some(Self::Jpeg)
        } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
            Some(Self::Webp)
        } else {
            None
        }
    }
}

/// The wallpaper file as it is on disk.
#[derive(Debug)]
pub struct WallpaperFile {
    pub kind: ImageKind,
    pub bytes: Vec<u8>,
}

/// Why the wallpaper cannot be handed over.
#[derive(Debug, PartialEq, Eq)]
pub enum WallpaperError {
    /// No picture wallpaper: a solid colour, a slideshow that has no current file, or the system
    /// refused to say.
    None,
    /// The file is larger than the caller allows.
    TooLarge { limit: usize },
    /// The file is not a PNG, a JPEG or a WebP.
    Unsupported,
    /// The file could not be read.
    Unreadable(String),
}

/// The path of the current wallpaper (`SPI_GETDESKWALLPAPER`). Private: see the module doc.
fn current_path() -> Option<PathBuf> {
    let mut buffer = [0u16; 520];
    // SAFETY: `buffer` is writable for the `uiparam` UTF-16 units the call is told about, and it
    // outlives the call.
    unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            buffer.len() as u32,
            Some(buffer.as_mut_ptr().cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .ok()?;
    let length = buffer.iter().position(|unit| *unit == 0)?;
    (length > 0).then(|| PathBuf::from(String::from_utf16_lossy(&buffer[..length])))
}

/// What a cache of the wallpaper's colors is keyed by: a fingerprint of the path, the size and the
/// modification date of the file, in one number. The path does not travel: only its hash does, and
/// only inside the process. `None`: no picture wallpaper, or the file cannot be seen.
pub fn current_stamp() -> Option<u64> {
    stamp_of(&current_path()?)
}

/// The fingerprint of the file at `path`: its path, its size and its modification date.
fn stamp_of(path: &Path) -> Option<u64> {
    let meta = std::fs::metadata(path).ok()?;
    let mut hasher = DefaultHasher::new();
    path.hash(&mut hasher);
    meta.len().hash(&mut hasher);
    meta.modified().ok()?.hash(&mut hasher);
    Some(hasher.finish())
}

/// Reads the current wallpaper file, at most `limit` bytes. Nothing of the path is kept.
pub fn read_current(limit: usize) -> Result<WallpaperFile, WallpaperError> {
    let path = current_path().ok_or(WallpaperError::None)?;
    let file = File::open(&path).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => WallpaperError::None,
        // The message is the OS error without the path.
        _ => WallpaperError::Unreadable(error.kind().to_string()),
    })?;
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| WallpaperError::Unreadable(error.kind().to_string()))?;
    if bytes.len() > limit {
        return Err(WallpaperError::TooLarge { limit });
    }
    let kind = ImageKind::sniff(&bytes).ok_or(WallpaperError::Unsupported)?;
    Ok(WallpaperFile { kind, bytes })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kind_comes_from_the_first_bytes() {
        let png = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0];
        assert_eq!(ImageKind::sniff(&png), Some(ImageKind::Png));
        assert_eq!(
            ImageKind::sniff(&[0xFF, 0xD8, 0xFF, 0xE0]),
            Some(ImageKind::Jpeg)
        );
        assert_eq!(
            ImageKind::sniff(b"RIFF\x10\0\0\0WEBPVP8 "),
            Some(ImageKind::Webp)
        );
        assert_eq!(ImageKind::sniff(b"BM\0\0\0\0"), None);
        assert_eq!(ImageKind::sniff(b"RIFF\x10\0\0\0WAVEfmt "), None);
        assert_eq!(ImageKind::sniff(&[]), None);
        assert_eq!(ImageKind::Jpeg.extension(), "jpg");
    }

    #[test]
    fn the_stamp_follows_the_file_and_its_date() {
        let folder =
            std::env::temp_dir().join(format!("gloof-wallpaper-stamp-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (one, two) = (folder.join("one.png"), folder.join("two.png"));
        std::fs::write(&one, b"abc").unwrap();
        std::fs::write(&two, b"abc").unwrap();
        let first = stamp_of(&one).unwrap();
        assert_eq!(stamp_of(&one), Some(first), "the same file, the same stamp");
        assert_ne!(stamp_of(&two), Some(first), "another path is another stamp");
        std::fs::write(&one, b"abcd").unwrap();
        assert_ne!(
            stamp_of(&one),
            Some(first),
            "a changed file is another stamp"
        );
        assert_eq!(stamp_of(&folder.join("missing.png")), None);
        let _ = std::fs::remove_dir_all(&folder);
    }
}
