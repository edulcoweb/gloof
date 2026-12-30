//! Image of a multicolor SVG drawing, rasterized at the physical size and memoized.
//!
//! [`crate::icons`] covers single-color icons (GPUI tints the SVG from the text color); a
//! multi-color drawing (a brand, a preview pictogram) goes through here: resvg (GPUI's version)
//! rasterizes it into physical pixels, then it is handed to GPUI as a non-premultiplied PNG. The
//! SVG path of `img()` hands over premultiplied pixels as if they were not (dark smoothed edges,
//! aliased line): we do not take it, like the host's glyphs.
//!
//! The SVG body carries resolved colors (`#rrggbb`): usvg reads neither `currentColor` nor `var()`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use gpui::{Image, ImageFormat};

thread_local! {
    static CACHE: RefCell<HashMap<String, Arc<Image>>> = RefCell::new(HashMap::new());
}

/// Cache bound: a few dozen pictograms per page, at one or two scales.
const CACHE_LIMIT: usize = 256;

/// Forgets every image: what a modal drew on the fly (the icon modal's cells) is released with it.
pub fn clear_cache() {
    CACHE.with_borrow_mut(HashMap::clear);
}

/// Complete SVG document: `body` in `view_box`, at `width` × `height` logical px × `scale`.
pub fn document(body: &str, view_box: &str, width: f32, height: f32, scale: f32) -> String {
    let w = (width * scale).round().max(1.);
    let h = (height * scale).round().max(1.);
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="{view_box}">{body}</svg>"#
    )
}

/// Memoized image of `body` (in `view_box`) drawn at `width` × `height` logical px, at
/// the window's `scale`. An unreadable document gives an empty image.
pub fn svg_image(body: &str, view_box: &str, width: f32, height: f32, scale: f32) -> Arc<Image> {
    let document = document(body, view_box, width, height, scale);
    CACHE.with_borrow_mut(|cache| {
        if let Some(image) = cache.get(&document) {
            return image.clone();
        }
        if cache.len() >= CACHE_LIMIT {
            cache.clear();
        }
        let image = Arc::new(Image::from_bytes(
            ImageFormat::Png,
            rasterize(&document).unwrap_or_default(),
        ));
        cache.insert(document, image.clone());
        image
    })
}

/// Non-premultiplied PNG of an SVG document, at its intrinsic size (already in physical pixels).
pub fn rasterize(document: &str) -> Option<Vec<u8>> {
    let (pixels, width, height) = straight_pixels(document)?;
    Some(crate::png::encode_rgba(width, height, &pixels))
}

/// Non-premultiplied RGBA pixels of an SVG document, and its size.
fn straight_pixels(document: &str) -> Option<(Vec<u8>, u32, u32)> {
    let tree = resvg::usvg::Tree::from_str(document, &resvg::usvg::Options::default()).ok()?;
    let size = tree.size().to_int_size();
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size.width(), size.height())?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::identity(),
        &mut pixmap.as_mut(),
    );
    let straight = pixmap
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let color = pixel.demultiply();
            [color.red(), color.green(), color.blue(), color.alpha()]
        })
        .collect();
    Some((straight, size.width(), size.height()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_document_is_sized_in_physical_pixels() {
        let document = document("<g/>", "0 0 24 24", 15., 10., 1.5);
        assert!(document.contains(r#"width="23" height="15""#), "{document}");
        assert!(document.contains(r#"viewBox="0 0 24 24""#));
    }

    #[test]
    fn a_drawing_rasterises_at_its_physical_size_with_straight_alpha() {
        let disc = document(
            r##"<circle cx="12" cy="12" r="9" fill="#ffffff"/>"##,
            "0 0 24 24",
            20.,
            20.,
            2.,
        );
        let png = rasterize(&disc).expect("PNG");
        // IHDR: 40 × 40, RGBA.
        assert_eq!(&png[16..20], &40u32.to_be_bytes());
        assert_eq!(&png[20..24], &40u32.to_be_bytes());
        assert_eq!(png[25], 6);
        // A smoothed edge of a white disc stays white, only more transparent: without
        // un-premultiplication, it would darken.
        let (pixels, _, _) = straight_pixels(&disc).expect("pixels");
        let edges: Vec<&[u8]> = pixels
            .chunks(4)
            .filter(|pixel| (40..200).contains(&pixel[3]))
            .collect();
        assert!(!edges.is_empty());
        assert!(edges.iter().all(|pixel| pixel[0] >= 250 && pixel[2] >= 250));
    }

    #[test]
    fn an_unreadable_document_gives_no_png() {
        assert!(rasterize("<svg").is_none());
    }
}
