//! Images a cache of the host lets go of, released from GPUI as well.
//!
//! An image drawn through `img(Arc<Image>)` is decoded once into GPUI's asset cache, keyed by the
//! hash of its bytes, and laid in the sprite atlas of each window that paints it; neither lets go
//! of it for the life of the host. Pixels painted straight from a canvas (`Arc<RenderImage>`) stay
//! in the atlas the same way. A cache of the host that forgets an image only drops its own handle:
//! the decoded pixels and the atlas tile stay. What a cache forgets is queued here, and leaves GPUI
//! before the next frame of a Bar or a Dock, once nothing else holds it.
//!
//! "Nothing else" is read from the handle count, which only means something if every holder of
//! the same pixels shares one handle: GPUI keys them by their bytes, so a second handle released
//! would take the pixels from under the first. The caches that release images (glyphs, tray and
//! application icons, the Dock's built looks) take theirs through [`shared`]. An image still held
//! (a Dock still drawing a look its cache forgot, the same icon on another surface) waits in the
//! queue, and leaves when its last holder lets it go: GPUI never loses an image still drawn.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, Weak};

use gpui::{Image, RenderImage};

/// An image waiting to leave GPUI.
enum Released {
    /// Decoded by GPUI from its bytes (`img(Arc<Image>)`).
    Image(Arc<Image>),
    /// Painted straight from its pixels (`Window::paint_image`).
    Rendered(Arc<RenderImage>),
}

impl Released {
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Image(one), Self::Image(other)) => one.id() == other.id(),
            (Self::Rendered(one), Self::Rendered(other)) => one.id == other.id,
            _ => false,
        }
    }

    /// Held by nobody but the queue.
    fn unheld(&self) -> bool {
        match self {
            Self::Image(image) => Arc::strong_count(image) == 1,
            Self::Rendered(image) => Arc::strong_count(image) == 1,
        }
    }
}

/// The queue: the Dock's built looks are evicted on the threads that build them.
#[cfg(not(test))]
static RELEASED: Mutex<Vec<Released>> = Mutex::new(Vec::new());

// Each test reads the queue of its own thread: the tests run side by side.
#[cfg(test)]
thread_local! {
    static RELEASED: Mutex<Vec<Released>> = const { Mutex::new(Vec::new()) };
}

fn with_queue<T>(work: impl FnOnce(&mut Vec<Released>) -> T) -> T {
    let run = |queue: &Mutex<Vec<Released>>| {
        work(&mut queue.lock().unwrap_or_else(|poison| poison.into_inner()))
    };
    #[cfg(not(test))]
    {
        run(&RELEASED)
    }
    #[cfg(test)]
    {
        RELEASED.with(run)
    }
}

/// The images handed out through [`shared`], by the hash of their bytes.
static SHARED: LazyLock<Mutex<HashMap<u64, Weak<Image>>>> = LazyLock::new(Mutex::default);

/// Entries of [`SHARED`] past which those of images nobody holds any more are swept.
const SHARED_SWEEP: usize = 64;

/// The handle every holder of the same pixels shares: `image`, or the one already handed out for
/// the same bytes while someone still holds it.
pub fn shared(image: Arc<Image>) -> Arc<Image> {
    share_in(
        &mut SHARED.lock().unwrap_or_else(|poison| poison.into_inner()),
        image,
    )
}

fn share_in(handed: &mut HashMap<u64, Weak<Image>>, image: Arc<Image>) -> Arc<Image> {
    if let Some(held) = handed.get(&image.id()).and_then(Weak::upgrade) {
        return held;
    }
    // Swept once the dead entries are as many as the live ones: a sweep per new image at most.
    if handed.len() >= SHARED_SWEEP {
        let live = handed
            .values()
            .filter(|weak| weak.strong_count() > 0)
            .count();
        if handed.len() >= 2 * live {
            handed.retain(|_, weak| weak.strong_count() > 0);
        }
    }
    handed.insert(image.id(), Arc::downgrade(&image));
    image
}

fn queue(images: impl IntoIterator<Item = Released>) {
    with_queue(|released| {
        for image in images {
            if !released.iter().any(|other| other.same(&image)) {
                released.push(image);
            }
        }
    });
}

/// Queues `evicted` to leave GPUI, except an image with the same pixels as one of `kept`: GPUI
/// keys an image by its bytes, so the cover of the next track of the same album, under another
/// URL, is the same entry, still shown.
pub fn release<'a>(evicted: Vec<Arc<Image>>, kept: impl IntoIterator<Item = &'a Arc<Image>>) {
    if evicted.is_empty() {
        return;
    }
    let kept: Vec<u64> = kept.into_iter().map(|image| image.id()).collect();
    queue(
        evicted
            .into_iter()
            .filter(|image| !kept.contains(&image.id()))
            .map(Released::Image),
    );
}

/// Queues pixels painted from a canvas that a cache let go of.
pub fn release_rendered(evicted: Vec<Arc<RenderImage>>) {
    queue(evicted.into_iter().map(Released::Rendered));
}

/// The queued images nobody holds any more, out of the queue; the others stay.
fn take_unheld() -> Vec<Released> {
    with_queue(|released| {
        if released.is_empty() {
            return Vec::new();
        }
        let (unheld, held) = std::mem::take(released)
            .into_iter()
            .partition(Released::unheld);
        *released = held;
        unheld
    })
}

/// Lets the queued images nobody holds leave GPUI's asset cache and the atlas of every window,
/// before the surface drawn in `window` paints its next frame: the frames they were shown in are
/// out.
pub fn drain(window: &mut gpui::Window, cx: &mut gpui::App) {
    for image in take_unheld() {
        match image {
            Released::Image(image) => {
                if let Some(pixels) = image.clone().get_render_image(window, cx) {
                    cx.drop_image(pixels, Some(window));
                }
                image.remove_asset(cx);
            }
            Released::Rendered(pixels) => cx.drop_image(pixels, Some(window)),
        }
    }
}

/// The images waiting to leave GPUI, for the tests.
#[cfg(test)]
pub fn queued() -> Vec<u64> {
    with_queue(|released| {
        released
            .iter()
            .filter_map(|image| match image {
                Released::Image(image) => Some(image.id()),
                Released::Rendered(_) => None,
            })
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(byte: u8) -> Arc<Image> {
        Arc::new(Image::from_bytes(gpui::ImageFormat::Png, vec![byte; 4]))
    }

    #[test]
    fn an_image_still_kept_under_another_handle_is_not_released() {
        let (old, same, other) = (image(1), image(2), image(3));
        release(vec![old.clone(), same.clone()], [&image(2), &other]);
        assert_eq!(queued(), vec![old.id()], "the pixels still shown stay");
        // Released twice before a frame: queued once.
        release(vec![image(1)], []);
        assert_eq!(queued(), vec![old.id()]);
    }

    #[test]
    fn an_image_leaves_only_once_its_last_holder_lets_it_go() {
        let drawn = shared(image(10));
        let forgotten = shared(image(10));
        assert!(
            Arc::ptr_eq(&drawn, &forgotten),
            "one handle for the same pixels"
        );
        release(vec![forgotten], []);
        assert!(take_unheld().is_empty(), "still drawn elsewhere");
        assert_eq!(queued(), vec![drawn.id()], "it waits in the queue");
        drop(drawn);
        assert_eq!(take_unheld().len(), 1);
        assert!(queued().is_empty());
    }

    #[test]
    fn the_shared_handles_of_images_nobody_holds_are_let_go() {
        let mut handed = HashMap::new();
        for byte in 0..200 {
            drop(share_in(&mut handed, image(byte)));
        }
        let held = share_in(&mut handed, image(200));
        assert!(handed.len() <= SHARED_SWEEP, "{} entries", handed.len());
        assert!(Arc::ptr_eq(&held, &share_in(&mut handed, image(200))));
    }
}
