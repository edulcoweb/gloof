//! Vector glyphs of the Bar and the Dock, taken from the `bar.html` SVGs: each glyph is an SVG
//! with resolved colors (usvg reads neither `currentColor` nor `var()`), sized in physical
//! pixels and rasterized here by resvg, then memoized as PNG. The SVG path of `img()` hands GPUI
//! premultiplied pixels as if they were not (and R/B swapped): the smoothed edges
//! darkened and the line looked aliased.

use loof_style::icons::gloof::{self, ETHERNET, PLANE, SLASH};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use gpui::{Image, ImageFormat, RenderImage};
use loof_style::{IconPack, IconRole, Rgba};

thread_local! {
    static CACHE: RefCell<Memo<Arc<Image>>> = RefCell::new(Memo::default());
    static RENDERED: RefCell<Memo<Arc<RenderImage>>> = RefCell::new(Memo::default());
}

/// Cache bound: the radial gauges create one image per percentage and per color, and a Theme fade
/// one per glyph and per frame, its inks blending.
const CACHE_LIMIT: usize = 512;

/// Glyphs the bound evicts at once, the least recently asked for: a sort per quarter of the bound,
/// not per new glyph.
const CACHE_EVICTION: usize = CACHE_LIMIT / 4;

/// Images by SVG document, each with the turn it was last asked for. Past
/// [`CACHE_LIMIT`], the least recently asked for go, and leave GPUI too: until then the cache was
/// emptied whole, the glyphs shown included, and GPUI kept every image it had ever decoded.
struct Memo<V> {
    images: HashMap<String, (u64, V)>,
    turn: u64,
}

impl<V> Default for Memo<V> {
    fn default() -> Self {
        Self {
            images: HashMap::new(),
            turn: 0,
        }
    }
}

impl<V: Clone> Memo<V> {
    fn get(&mut self, document: &str) -> Option<V> {
        self.turn += 1;
        let turn = self.turn;
        self.images.get_mut(document).map(|(used, image)| {
            *used = turn;
            image.clone()
        })
    }

    /// Keeps `image` under `document`, and hands back what the bound evicts.
    fn insert(&mut self, document: String, image: V) -> Vec<V> {
        self.turn += 1;
        self.images.insert(document, (self.turn, image));
        if self.images.len() <= CACHE_LIMIT {
            return Vec::new();
        }
        let mut turns: Vec<u64> = self.images.values().map(|(used, _)| *used).collect();
        turns.sort_unstable();
        let last_evicted = turns[CACHE_EVICTION - 1];
        let mut evicted = Vec::with_capacity(CACHE_EVICTION);
        self.images.retain(|_, (used, image)| {
            let keep = *used > last_evicted;
            if !keep {
                evicted.push(image.clone());
            }
            keep
        });
        evicted
    }
}

/// SVG color `#rrggbb` and its separate opacity.
fn paint(color: Rgba) -> (String, f32) {
    let hex = color.to_u32() >> 8;
    (format!("#{hex:06x}"), color.a.clamp(0., 1.))
}

/// Complete SVG: `body` in `view_box`, rendered at `width` × `height` logical px × `scale`.
pub fn svg_document(body: &str, view_box: &str, width: f32, height: f32, scale: f32) -> String {
    let w = (width * scale).round().max(1.);
    let h = (height * scale).round().max(1.);
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="{view_box}">{body}</svg>"#
    )
}

/// Memoized image of an SVG document.
pub fn image(document: String) -> Arc<Image> {
    CACHE.with_borrow_mut(|cache| {
        if let Some(image) = cache.get(&document) {
            return image;
        }
        // The handle of a glyph evicted but still drawn, if any: a second one of the same pixels
        // would let GPUI drop them under the first when the first goes.
        let image = crate::image_release::shared(Arc::new(Image::from_bytes(
            ImageFormat::Png,
            rasterize(&document).unwrap_or_default(),
        )));
        let evicted = cache.insert(document, image.clone());
        crate::image_release::release(evicted, [&image]);
        image
    })
}

/// Memoized pixels of an SVG document, for what is painted straight from a canvas
/// (`Window::paint_image`, where there is no `img()` element): BGRA, straight alpha, as GPUI reads
/// a [`RenderImage`].
pub fn rendered(document: String) -> Option<Arc<RenderImage>> {
    RENDERED.with_borrow_mut(|cache| {
        if let Some(image) = cache.get(&document) {
            return Some(image);
        }
        let image = render_document(&document)?;
        crate::image_release::release_rendered(cache.insert(document, image.clone()));
        Some(image)
    })
}

/// The pixels of an SVG document, not memoized: BGRA, straight alpha, bled ([`bleed`]), the same
/// pixels as the PNG of [`image`] once GPUI has decoded it.
fn render_document(document: &str) -> Option<Arc<RenderImage>> {
    let tree = resvg::usvg::Tree::from_str(document, &resvg::usvg::Options::default()).ok()?;
    let size = tree.size().to_int_size();
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size.width(), size.height())?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::identity(),
        &mut pixmap.as_mut(),
    );
    let mut pixels: Vec<u8> = pixmap
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let color = pixel.demultiply();
            [color.blue(), color.green(), color.red(), color.alpha()]
        })
        .collect();
    bleed(&mut pixels, size.width() as usize, size.height() as usize);
    let buffer = image::RgbaImage::from_raw(size.width(), size.height(), pixels)?;
    Some(Arc::new(RenderImage::new([image::Frame::new(buffer)])))
}

/// The frames the Brand modules of a surface show, each owned by its module.
///
/// Each frame of a Gloofy animation is a new image (the drawing is rounded to 0.004 px), and so
/// is each step of a Dock's magnification. Drawn as an `Arc<Image>`, every one of them stayed in
/// GPUI's asset cache and in the sprite atlas for the life of the host: about 40 MB an hour with
/// Gloofy playing, which is what the host's private memory showed (+32.5 MB in 65 min). A module
/// now keeps only the frame it shows, as pixels GPUI paints without its asset cache; the frame it
/// replaces waits in `released` until the surface drops it from the atlas, before its next frame.
#[derive(Default)]
pub struct GloofyFrames {
    shown: HashMap<String, (String, Arc<RenderImage>)>,
    released: Vec<Arc<RenderImage>>,
}

impl GloofyFrames {
    /// The frame of module `id` in `pose`: the one shown if the drawing is the same.
    pub fn frame(
        &mut self,
        id: &str,
        pose: &crate::gloofy::Pose,
        palette: Palette,
        scale: f32,
    ) -> Option<Arc<RenderImage>> {
        let document = gloofy_document(pose, palette, scale);
        if let Some((drawn, image)) = self.shown.get(id)
            && *drawn == document
        {
            return Some(image.clone());
        }
        let image = render_document(&document)?;
        if let Some((_, replaced)) = self.shown.insert(id.to_owned(), (document, image.clone())) {
            self.released.push(replaced);
        }
        Some(image)
    }

    /// Drops the replaced frames from the sprite atlas, before the surface draws its next frame:
    /// the one they were shown in is out.
    pub fn release(&mut self, window: &mut gpui::Window, cx: &mut gpui::App) {
        for image in self.released.drain(..) {
            cx.drop_image(image, Some(window));
        }
    }
}

/// A glyph of the drag shelf of Pick, white, `side` logical px across: the kit's grammar (18 px grid,
/// 1.5 stroke, round caps), drawn here because the host has no `KitAssets`.
pub fn shelf(body: &str, side: f32, scale: f32) -> Option<Arc<RenderImage>> {
    let body = format!(
        r##"<g fill="none" stroke="#ffffff" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">{body}</g>"##
    );
    rendered(svg_document(&body, "0 0 18 18", side, side, scale))
}

/// Non-premultiplied PNG of an SVG document, at its intrinsic size (already in physical pixels).
pub fn rasterize(document: &str) -> Option<Vec<u8>> {
    let tree = resvg::usvg::Tree::from_str(document, &resvg::usvg::Options::default()).ok()?;
    let size = tree.size().to_int_size();
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size.width(), size.height())?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::identity(),
        &mut pixmap.as_mut(),
    );
    let mut straight: Vec<u8> = pixmap
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let color = pixel.demultiply();
            [color.red(), color.green(), color.blue(), color.alpha()]
        })
        .collect();
    bleed(&mut straight, size.width() as usize, size.height() as usize);
    crate::dock::encode_rgba(&straight, size.width(), size.height())
}

/// Gives each transparent pixel the colour of its visible neighbours, keeping it transparent. GPUI
/// samples the image with straight alpha: between a white stroke and a transparent black pixel,
/// the filtering drew a grey fringe around the glyph (a micro-border on a light Bar), and around a
/// Dock icon scaled by the magnification.
pub(crate) fn bleed(rgba: &mut [u8], width: usize, height: usize) {
    let source = rgba.to_vec();
    for y in 0..height {
        for x in 0..width {
            let at = (y * width + x) * 4;
            if source[at + 3] != 0 {
                continue;
            }
            let (mut sum, mut weight) = ([0u32; 3], 0u32);
            for (dx, dy) in [
                (-1, -1),
                (0, -1),
                (1, -1),
                (-1, 0),
                (1, 0),
                (-1, 1),
                (0, 1),
                (1, 1),
            ] {
                let (nx, ny) = (x as i64 + dx, y as i64 + dy);
                if nx < 0 || ny < 0 || nx >= width as i64 || ny >= height as i64 {
                    continue;
                }
                let near = (ny as usize * width + nx as usize) * 4;
                let alpha = u32::from(source[near + 3]);
                for channel in 0..3 {
                    sum[channel] += u32::from(source[near + channel]) * alpha;
                }
                weight += alpha;
            }
            if weight > 0 {
                for channel in 0..3 {
                    rgba[at + channel] = (sum[channel] / weight) as u8;
                }
            }
        }
    }
}

/// Badge of an icon dragged off the Dock, `side` px across: a pushpin crossed out (unpinned on
/// release) or a chain broken in two (a group, ungrouped on release), in `ink` on a `disc`.
pub fn leave_badge(ungroup: bool, disc: Rgba, ink: Rgba, side: f32, scale: f32) -> Arc<Image> {
    let (disc, disc_opacity) = paint(disc);
    let (ink, ink_opacity) = paint(ink);
    let glyph = if ungroup {
        "<rect x=\"1.5\" y=\"15\" width=\"9\" height=\"5.5\" rx=\"2.75\" transform=\"rotate(-45 6 17.75)\"/>\
         <rect x=\"13.5\" y=\"3.5\" width=\"9\" height=\"5.5\" rx=\"2.75\" transform=\"rotate(-45 18 6.25)\"/>"
    } else {
        "<path d=\"M9 4h6l-.8 5.2 2.8 3.3H7l2.8-3.3z\"/><path d=\"M12 12.5V20\"/>\
         <path d=\"M4.5 4.5l15 15\"/>"
    };
    let body = format!(
        r#"<circle cx="12" cy="12" r="11.5" fill="{disc}" fill-opacity="{disc_opacity}"/><g transform="translate(4.5 4.5) scale(0.625)" fill="none" stroke="{ink}" stroke-opacity="{ink_opacity}" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round">{glyph}</g>"#
    );
    square(body, side, scale)
}

/// Pushpin of the pin button of the systray Flyout list, the one of `leave_badge` uncrossed.
pub fn pin(color: Rgba, side: f32, scale: f32) -> Arc<Image> {
    system_action(
        "<path d=\"M9 4h6l-.8 5.2 2.8 3.3H7l2.8-3.3z\"/><path d=\"M12 12.5V20\"/>",
        color,
        side,
        scale,
    )
}

/// 24 × 24 square glyph of side `side` logical px.
fn square(body: String, side: f32, scale: f32) -> Arc<Image> {
    image(svg_document(&body, "0 0 24 24", side, side, scale))
}

/// Drawing of `role` in `pack`, in the 24-unit box of the gloof glyphs, in `color` (`#rrggbb`) at
/// `opacity`. `None` for gloof and for a role the pack does not draw: the caller draws gloof's own.
/// A glyph of a pack keeps its own optical weight (Lucide and Phosphor are drawn on the same 24 and
/// 256 unit grids as their upstream, Fluent on 20), only the unit is normalised.
fn pack_body(pack: IconPack, role: IconRole, color: &str, opacity: f32) -> Option<String> {
    loof_style::icons::glyph(pack, role, color, opacity).map(|glyph| glyph.in_24_box())
}

/// A free icon (`modules.<type>.icon`) as a body of the 24-unit box the glyphs share: the
/// catalogue's own SVG nested at 24 × 24, so its view box (24, 20 or 256 units) is normalised like a
/// pack's, recoloured in `color` at `opacity`. `None` when the catalogue no longer holds the icon.
pub fn free_body(key: loof_style::IconKey, color: &str, opacity: f32) -> Option<String> {
    Some(loof_style::icons::free_body(&key.svg()?, color, opacity))
}

/// The 15 px image of a free icon, `side` logical px across, in `color`. The same icon draws every
/// state of its module. Nothing is inflated until the first one is drawn.
pub fn free(key: loof_style::IconKey, color: Rgba, side: f32, scale: f32) -> Option<Arc<Image>> {
    let (c, a) = paint(color);
    Some(square(free_body(key, &c, a)?, side, scale))
}

/// 15 px icon of the resource modules (`RESOURCE_GLYPHS`), rounded 1.8 line, or its `pack` icon.
pub fn resource(
    topic: &str,
    pack: IconPack,
    color: Rgba,
    side: f32,
    scale: f32,
) -> Option<Arc<Image>> {
    let (c, a) = paint(color);
    let role = match topic {
        "cpu" => Some(IconRole::Cpu),
        "ram" => Some(IconRole::Ram),
        "disk" => Some(IconRole::Disk),
        "net" => Some(IconRole::Wifi3),
        _ => None,
    };
    let body = role
        .and_then(|role| pack_body(pack, role, &c, a))
        .or_else(|| loof_style::artwork::resource_svg(topic, &c, a))?;
    Some(square(body, side, scale))
}

/// Live glyph of the network module (mockup).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NetGlyph {
    /// Today's fixed glyph: nothing known yet, or a link drawn later (cellular).
    Static,
    /// Wi-Fi with `arcs` lit of three; the unlit ones stay as a 22 % track, so the width never
    /// changes.
    Wifi {
        arcs: u8,
    },
    Ethernet,
    /// The last known link, struck through.
    Offline {
        wired: bool,
    },
    Airplane,
}

/// No-internet dot, bottom right of any link, and the ring cut around it.
const DOT: (f32, f32, f32, f32) = (19.6, 18.4, 3.6, 5.3);

/// Network glyph in `color`, with the no-internet dot in `warn` when given. The cut-outs around the
/// dot and the stroke are a mask, not a background-coloured stroke: the Bar may be translucent or
/// glass, and the hover passes beneath.
pub fn network(
    glyph: NetGlyph,
    pack: IconPack,
    color: Rgba,
    warn: Option<Rgba>,
    side: f32,
    scale: f32,
) -> Arc<Image> {
    network_with(glyph, pack, None, color, warn, side, scale)
}

/// [`network`] with the module's free icon: when set, it is the icon of every state (no Wi-Fi level,
/// no strike-through), and the no-internet dot still sits over it.
pub fn network_with(
    glyph: NetGlyph,
    pack: IconPack,
    free: Option<loof_style::IconKey>,
    color: Rgba,
    warn: Option<Rgba>,
    side: f32,
    scale: f32,
) -> Arc<Image> {
    let (c, a) = paint(color);
    let stroke = |body: &str, width: f32| gloof::stroke(body, width, &c, a);
    let wifi = |lit: u8| gloof::wifi(lit, &c, a);
    let role = match glyph {
        NetGlyph::Static => IconRole::Wifi3,
        NetGlyph::Wifi { arcs } => IconRole::wifi(arcs),
        NetGlyph::Ethernet => IconRole::Ethernet,
        NetGlyph::Offline { wired: true } => IconRole::Offline,
        NetGlyph::Offline { wired: false } => IconRole::WifiOff,
        NetGlyph::Airplane => IconRole::Airplane,
    };
    // A pack icon of a struck-through role is struck through already: gloof's slash is only for
    // gloof's own drawing.
    let (body, slashed) = if let Some(body) = free.and_then(|key| free_body(key, &c, a)) {
        (body, false)
    } else if let Some(body) = pack_body(pack, role, &c, a) {
        (body, false)
    } else {
        match glyph {
            NetGlyph::Static => (
                loof_style::artwork::resource_svg("net", &c, a).unwrap_or_default(),
                false,
            ),
            NetGlyph::Wifi { arcs } => (wifi(arcs.min(3)), false),
            NetGlyph::Ethernet => (stroke(ETHERNET, 1.8), false),
            NetGlyph::Offline { wired: true } => (stroke(ETHERNET, 1.8), true),
            NetGlyph::Offline { wired: false } => (wifi(3), true),
            NetGlyph::Airplane => (stroke(&format!(r#"<path d="{PLANE}"/>"#), 1.6), false),
        }
    };
    let (x, y, dot, ring) = DOT;
    let mut cuts = String::new();
    let mut over = String::new();
    if slashed {
        cuts.push_str(&format!(
            r##"<path d="{SLASH}" stroke="#000" stroke-width="4.2" stroke-linecap="round"/>"##
        ));
        over.push_str(&stroke(&format!(r#"<path d="{SLASH}"/>"#), 1.8));
    }
    if let Some(warn) = warn {
        let (w, wa) = paint(warn);
        cuts.push_str(&format!(
            r##"<circle cx="{x}" cy="{y}" r="{ring}" fill="#000"/>"##
        ));
        over.push_str(&format!(
            r#"<circle cx="{x}" cy="{y}" r="{dot}" fill="{w}" fill-opacity="{wa}"/>"#
        ));
    }
    let body = if cuts.is_empty() {
        body
    } else {
        format!(
            r##"<defs><mask id="cut" maskUnits="userSpaceOnUse" x="0" y="0" width="24" height="24"><rect width="24" height="24" fill="#fff"/>{cuts}</mask></defs><g mask="url(#cut)">{body}</g>{over}"##
        )
    };
    square(body, side, scale)
}

/// What the speaker of the volume module says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Speaker {
    Muted,
    /// Up to a third of the range. gloof's own speaker has no low state: it draws its waves.
    Low,
    Full,
}

impl Speaker {
    /// The speaker for a volume of `percent` (unknown reads as full), muted or not.
    pub fn of(muted: bool, percent: Option<i64>) -> Self {
        match (muted, percent) {
            (true, _) => Self::Muted,
            (false, Some(percent)) if percent < 34 => Self::Low,
            _ => Self::Full,
        }
    }
}

/// 15 px speaker of the volume module: waves, or a cross when muted, or its `pack` icon.
pub fn volume(speaker: Speaker, pack: IconPack, color: Rgba, side: f32, scale: f32) -> Arc<Image> {
    let (c, a) = paint(color);
    let role = match speaker {
        Speaker::Muted => IconRole::VolMuted,
        Speaker::Low => IconRole::VolLow,
        Speaker::Full => IconRole::Vol,
    };
    let body = pack_body(pack, role, &c, a)
        .unwrap_or_else(|| loof_style::artwork::volume_svg(speaker == Speaker::Muted, &c, a));
    square(body, side, scale)
}

/// 15 px microphone of the Microphone module: struck through when the input is muted.
pub fn mic(muted: bool, color: Rgba, side: f32, scale: f32) -> Arc<Image> {
    let (c, a) = paint(color);
    square(loof_style::artwork::mic_svg(muted, &c, a), side, scale)
}

/// 15 px glyph of the Windows Update module: a circular arrow (a restart is due), or an arrow into
/// a tray (`download`: updates are ready to install).
pub fn windows_update(download: bool, color: Rgba, side: f32, scale: f32) -> Arc<Image> {
    let (c, a) = paint(color);
    square(
        loof_style::artwork::windows_update_svg(download, &c, a),
        side,
        scale,
    )
}

/// 15 px camera of the Privacy module.
pub fn camera(color: Rgba, side: f32, scale: f32) -> Arc<Image> {
    let (c, a) = paint(color);
    square(loof_style::artwork::camera_svg(&c, a), side, scale)
}

/// 15 px glyph of a lock of the Keyboard language module, shown while that lock is on.
pub fn lock(lock: loof_style::artwork::Lock, color: Rgba, side: f32, scale: f32) -> Arc<Image> {
    let (c, a) = paint(color);
    square(loof_style::artwork::lock_svg(lock, &c, a), side, scale)
}

/// A transport glyph of the Media Module (`side` px): play, pause, previous or next, solid.
pub fn transport(
    transport: loof_style::artwork::Transport,
    pack: IconPack,
    color: Rgba,
    side: f32,
    scale: f32,
) -> Arc<Image> {
    let (c, a) = paint(color);
    let body = pack_body(pack, IconRole::transport(transport), &c, a)
        .unwrap_or_else(|| loof_style::artwork::transport_svg(transport, &c, a));
    square(body, side, scale)
}

/// The musical note of the Media Module, for an application that has no icon.
pub fn note(color: Rgba, side: f32, scale: f32) -> Arc<Image> {
    let (c, a) = paint(color);
    square(loof_style::artwork::note_svg(&c, a), side, scale)
}

/// 20 px radial gauge: track at 22% of the color, arc from the top in the clockwise direction.
pub fn radial_gauge(percent: u8, color: Rgba, side: f32, scale: f32) -> Arc<Image> {
    let (c, a) = paint(color);
    let circumference = 2. * std::f32::consts::PI * 9.;
    let arc = if percent == 0 {
        String::new()
    } else {
        let dash = circumference * f32::from(percent.min(100)) / 100.;
        format!(
            r#"<circle cx="12" cy="12" r="9" fill="none" stroke="{c}" stroke-opacity="{a}" stroke-width="3" stroke-linecap="round" stroke-dasharray="{dash:.3} {circumference:.3}" transform="rotate(-90 12 12)"/>"#
        )
    };
    square(
        format!(
            r#"<circle cx="12" cy="12" r="9" fill="none" stroke="{c}" stroke-opacity="{track:.3}" stroke-width="3"/>{arc}"#,
            track = a * 0.22
        ),
        side,
        scale,
    )
}

/// 14 px bell of the notifications module, or its `pack` icon: with its dot when `unread` and the
/// pack draws one (the count badge of the Bar sits over it), the plain bell otherwise.
pub fn bell(unread: bool, pack: IconPack, color: Rgba, side: f32, scale: f32) -> Arc<Image> {
    let (c, a) = paint(color);
    let role = if unread {
        IconRole::BellUnread
    } else {
        IconRole::Bell
    };
    if let Some(body) = pack_body(pack, role, &c, a) {
        return square(body, side, scale);
    }
    square(gloof::bell(&c, a), side, scale)
}

/// 14 px pictogram of the Bar's update item: a downward arrow on a
/// baseline.
pub fn download(color: Rgba, side: f32, scale: f32) -> Arc<Image> {
    let (c, a) = paint(color);
    image(svg_document(
        &format!(
            r#"<path d="M7 2v7M4 6.5 7 9.5l3-3M2.5 12h9" fill="none" stroke="{c}" stroke-opacity="{a}" stroke-width="1.4" stroke-linecap="round"/>"#
        ),
        "0 0 14 14",
        side,
        side,
        scale,
    ))
}

/// 12 px chevron of the systray, oriented by `rotation` in degrees (0: pointing right).
pub fn chevron(rotation: f32, color: Rgba, side: f32, scale: f32) -> Arc<Image> {
    let (c, a) = paint(color);
    image(svg_document(
        &format!(
            r#"<path d="M5.25 3.25 9.75 8l-4.5 4.75" fill="none" stroke="{c}" stroke-opacity="{a}" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" transform="rotate({rotation} 8 8)"/>"#
        ),
        "0 0 16 16",
        side,
        side,
        scale,
    ))
}

/// Icon of a system menu action (`systemActionGlyph`): `body` stroke at 1.7, rounded.
pub fn system_action(body: &str, color: Rgba, side: f32, scale: f32) -> Arc<Image> {
    let (c, a) = paint(color);
    square(loof_style::artwork::pictogram_svg(body, &c, a), side, scale)
}

/// A drawing of gloof's own (`gloof:<name>`) in a square of `side` px: a drawing takes the
/// Theme's `palette` (the Windows mark keeps its blue), a pictogram is a stroke of `ink`.
pub fn gloof_icon(
    icon: loof_style::artwork::GloofIcon,
    palette: Palette,
    ink: Rgba,
    side: f32,
    scale: f32,
) -> Arc<Image> {
    let (c, a) = paint(ink);
    let (body, view_box) = icon.drawing(&palette.artwork(), &c, a);
    image(svg_document(&body, view_box, side, side, scale))
}

/// A free icon, of a catalogue or of gloof (`gloof:<name>`), in a square of `side` px: `ink` for the
/// icons that take the colour around them, `palette` for the drawings of gloof. `None` when the
/// catalogue no longer holds the icon.
pub fn icon(
    key: loof_style::IconKey,
    palette: Palette,
    ink: Rgba,
    side: f32,
    scale: f32,
) -> Option<Arc<Image>> {
    match key.gloof_icon() {
        Some(icon) => Some(gloof_icon(icon, palette, ink, side, scale)),
        None => free(key, ink, side, scale),
    }
}

/// Glyph of a Start or system menu button (see [`crate::bar_theme::Face`]), in a square of `side` px.
pub fn face(
    face: crate::bar_theme::Face,
    palette: Palette,
    ink: Rgba,
    side: f32,
    scale: f32,
) -> Arc<Image> {
    use crate::bar_theme::Face;
    use loof_style::artwork::GloofIcon;
    match face {
        Face::Gloof(icon) => gloof_icon(icon, palette, ink, side, scale),
        Face::Icon(key) => icon(key, palette, ink, side, scale)
            .unwrap_or_else(|| gloof_icon(GloofIcon::GloofPower, palette, ink, side, scale)),
        Face::Pack(pack) => {
            let (c, a) = paint(ink);
            match pack_body(pack, IconRole::Power, &c, a) {
                Some(body) => square(body, side, scale),
                None => gloof_icon(GloofIcon::GloofPower, palette, ink, side, scale),
            }
        }
    }
}

/// Icon of the System menu action `id`, in a square of `side` px, in `ink`: the action's own free
/// icon if the Theme sets one, else the `system.<id>` role of the System menu's `pack`, else gloof's
/// pictogram (the pack of gloof, or a role the pack does not draw).
pub fn action_icon(
    id: &str,
    free: Option<loof_style::IconKey>,
    pack: IconPack,
    palette: Palette,
    ink: Rgba,
    side: f32,
    scale: f32,
) -> Arc<Image> {
    if let Some(image) = free.and_then(|key| icon(key, palette, ink, side, scale)) {
        return image;
    }
    let (c, a) = paint(ink);
    let from_pack = IconRole::of_action(id).and_then(|role| pack_body(pack, role, &c, a));
    match from_pack {
        Some(body) => square(body, side, scale),
        None => system_action(
            loof_style::artwork::action_pictogram(id).unwrap_or_default(),
            ink,
            side,
            scale,
        ),
    }
}

/// 2 × 2 grid of the overflow button of the `applications` module.
pub fn overflow(color: Rgba, side: f32, scale: f32) -> Arc<Image> {
    let (c, a) = paint(color);
    image(svg_document(
        &format!(
            r#"<g fill="{c}" opacity="{a}"><rect x="2" y="2" width="4" height="4" rx="1"/><rect x="10" y="2" width="4" height="4" rx="1"/><rect x="2" y="10" width="4" height="4" rx="1"/><rect x="10" y="10" width="4" height="4" rx="1"/></g>"#
        ),
        "0 0 16 16",
        side,
        side,
        scale,
    ))
}

/// Brand colors used by the glyphs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    /// `--primary`: solid eye, glyphs of the gloof designs.
    pub primary: Rgba,
    /// `--text-strong`: ring of the right eye.
    pub strong: Rgba,
    /// `--raised` and `--border-subtle` of the gloofy tile.
    pub raised: Rgba,
    pub border: Rgba,
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            primary: Rgba::new(184. / 255., 83. / 255., 202. / 255., 1.),
            strong: Rgba::new(236. / 255., 238. / 255., 242. / 255., 1.),
            raised: Rgba::new(20. / 255., 22. / 255., 28. / 255., 1.),
            border: Rgba::new(35. / 255., 37. / 255., 46. / 255., 1.),
        }
    }
}

impl Palette {
    /// The resolved colors of the shared drawings.
    pub fn artwork(self) -> loof_style::artwork::ArtworkColors {
        let (primary, primary_opacity) = paint(self.primary);
        loof_style::artwork::ArtworkColors {
            primary,
            primary_opacity,
            strong: paint(self.strong).0,
            raised: paint(self.raised).0,
            border: paint(self.border).0,
        }
    }
}

/// Gloofy monogram of the brand (`gloof-monogram.svg`) in a pose, as a memoized PNG, `gloofy::WIDTH`
/// px wide with the vertical margin `gloofy::BLEED` on each side: for the tests, the Brand modules
/// draw theirs with [`GloofyFrames`].
#[cfg(test)]
pub fn gloofy_pose(pose: &crate::gloofy::Pose, palette: Palette, scale: f32) -> Arc<Image> {
    image(gloofy_document(pose, palette, scale))
}

/// The SVG document of a Gloofy pose, which [`GloofyFrames`] draws without memoizing it.
fn gloofy_document(pose: &crate::gloofy::Pose, palette: Palette, scale: f32) -> String {
    let (primary, _) = paint(palette.primary);
    let (strong, _) = paint(palette.strong);
    let (body, view_box) = crate::gloofy::document(pose, &primary, &strong);
    svg_document(
        &body,
        &view_box,
        crate::gloofy::WIDTH,
        crate::gloofy::HEIGHT + 2. * crate::gloofy::BLEED,
        scale,
    )
}

/// 16 × 16 square glyph of side `side` logical px.
fn square16(body: String, side: f32, scale: f32) -> Arc<Image> {
    image(svg_document(&body, "0 0 16 16", side, side, scale))
}

/// The Bluetooth rune of the Bluetooth module: plain, struck through when the radio is off,
/// between two dots when a device is connected.
pub fn bluetooth(off: bool, connected: bool, color: Rgba, side: f32, scale: f32) -> Arc<Image> {
    let (c, a) = paint(color);
    square16(
        loof_style::artwork::bluetooth_svg(off, connected, &c, a),
        side,
        scale,
    )
}

/// The icon of a paired device of the Bluetooth Flyout, by the key of its kind.
pub fn bluetooth_device(kind: &str, color: Rgba, side: f32, scale: f32) -> Arc<Image> {
    let (c, a) = paint(color);
    square16(
        loof_style::artwork::bluetooth_device_svg(kind, &c, a),
        side,
        scale,
    )
}

/// The battery of a Bluetooth device, `percent` charged, drawn 18 × 10 in a box of `width`.
pub fn bluetooth_battery(percent: u8, color: Rgba, width: f32, scale: f32) -> Arc<Image> {
    let (c, a) = paint(color);
    image(svg_document(
        &loof_style::artwork::battery_svg(percent, &c, a),
        "0 0 18 10",
        width,
        width * 10. / 18.,
        scale,
    ))
}

/// The sun of the Brightness module: rays, or, `dim`, dots.
pub fn sun(dim: bool, color: Rgba, side: f32, scale: f32) -> Arc<Image> {
    let (c, a) = paint(color);
    square16(loof_style::artwork::sun_svg(dim, &c, a), side, scale)
}

/// A weather glyph, by its key (`sun`, `partly`, `rain`...), in a square of `side`.
pub fn weather(icon: &str, pack: IconPack, color: Rgba, side: f32, scale: f32) -> Arc<Image> {
    let (c, a) = paint(color);
    // A pack's condition in the 24-unit box; gloof's own in its 16-unit one, byte for byte.
    match pack_body(pack, IconRole::weather(icon), &c, a) {
        Some(body) => square(body, side, scale),
        None => square16(loof_style::artwork::weather_svg(icon, &c, a), side, scale),
    }
}

/// The arrow of the wind, turned by `degrees` (the direction the wind comes from), in a square of
/// `side`.
pub fn wind(degrees: f32, color: Rgba, side: f32, scale: f32) -> Arc<Image> {
    let (c, a) = paint(color);
    image(svg_document(
        &loof_style::artwork::wind_svg(degrees, &c, a),
        "0 0 12 12",
        side,
        side,
        scale,
    ))
}

/// A glyph of the Date & time timer, by its key (`play`, `pause`, `stop`, `alarm`...), in a
/// square of `side`.
pub fn timer(key: &str, color: Rgba, side: f32, scale: f32) -> Arc<Image> {
    let (c, a) = paint(color);
    square16(loof_style::artwork::timer_svg(key, &c, a), side, scale)
}

/// The ring of the timer: `fraction` (0-1) of the circle left, from the top, clockwise, over its
/// track, in a square of `side`. `stroke` is a share of the side. The fraction is cut to 1/360 of a
/// turn, which no eye tells from the exact one and which bounds the images in the cache.
pub fn timer_ring(
    fraction: f32,
    stroke: f32,
    track: Rgba,
    progress: Rgba,
    side: f32,
    scale: f32,
) -> Arc<Image> {
    let fraction = (fraction.clamp(0., 1.) * 360.).round() / 360.;
    let (track, track_opacity) = paint(track);
    let (progress, progress_opacity) = paint(progress);
    image(svg_document(
        &loof_style::artwork::ring_svg(
            fraction,
            stroke,
            (&track, track_opacity),
            (&progress, progress_opacity),
        ),
        "0 0 24 24",
        side,
        side,
        scale,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Brand module keeps the frame it shows and gives back the one it replaces, with the
    /// pixels of the memoized PNG.
    #[test]
    fn a_brand_module_keeps_only_the_gloofy_frame_it_shows() {
        use crate::gloofy::{Expression, expression_pose};
        let palette = Palette::default();
        let mut frames = GloofyFrames::default();
        let rest = crate::gloofy::rest();
        let first = frames.frame("bar-0-0", &rest, palette, 1.5).unwrap();
        let again = frames.frame("bar-0-0", &rest, palette, 1.5).unwrap();
        assert!(
            Arc::ptr_eq(&first, &again),
            "the same drawing is not drawn again"
        );
        assert!(frames.released.is_empty());

        let (png, width, height) = decoded(&gloofy_pose(&rest, palette, 1.5));
        let size = first.size(0);
        assert_eq!((size.width.0 as u32, size.height.0 as u32), (width, height));
        let bgra = first.as_bytes(0).unwrap();
        let rgba: Vec<u8> = bgra
            .chunks(4)
            .flat_map(|pixel| [pixel[2], pixel[1], pixel[0], pixel[3]])
            .collect();
        assert_eq!(rgba, png, "the pixels GPUI decoded from the PNG");

        // An animation: each frame replaces the one before, which waits to leave the atlas.
        let mut drawn = 1;
        for ms in (0..1200).step_by(16) {
            let pose = expression_pose(Expression::Bounce, std::time::Duration::from_millis(ms));
            let before = frames.released.len();
            frames.frame("bar-0-0", &pose, palette, 1.5).unwrap();
            drawn += frames.released.len() - before;
        }
        assert!(drawn > 30, "{drawn} frames drawn");
        assert_eq!(frames.shown.len(), 1, "one frame held per module");
        assert_eq!(frames.released.len(), drawn - 1);
        frames.frame("dock-brand-0", &rest, palette, 1.5).unwrap();
        assert_eq!(frames.shown.len(), 2, "each module its own");
    }

    /// Past the bound, the glyphs asked for least recently go, those still asked for stay.
    #[test]
    fn the_memo_evicts_the_glyphs_asked_for_least_recently() {
        let mut memo = Memo::default();
        assert!(memo.insert("shown".into(), 0).is_empty());
        let mut evicted = Vec::new();
        for value in 1..=2 * CACHE_LIMIT {
            evicted.extend(memo.insert(format!("fade {value}"), value));
            assert_eq!(memo.get("shown"), Some(0), "value {value}");
            assert!(memo.images.len() <= CACHE_LIMIT, "value {value}");
        }
        assert!(!evicted.contains(&0), "the glyph still shown stays");
        assert!(evicted.contains(&1) && !evicted.contains(&(2 * CACHE_LIMIT)));
        assert_eq!(evicted.len() + memo.images.len(), 2 * CACHE_LIMIT + 1);
    }

    #[test]
    fn documents_are_sized_in_physical_pixels_with_resolved_colours() {
        let document = svg_document("<g/>", "0 0 24 24", 15., 15., 1.5);
        assert!(document.contains(r#"width="23" height="23""#), "{document}");
        let (hex, alpha) = paint(Rgba::new(1., 0.5, 0., 0.25));
        assert_eq!((hex.as_str(), alpha), ("#ff8000", 0.25));
    }

    fn decoded(image: &Image) -> (Vec<u8>, u32, u32) {
        let mut reader = png::Decoder::new(std::io::Cursor::new(image.bytes().to_vec()))
            .read_info()
            .expect("valid PNG");
        let mut buffer = vec![0; reader.output_buffer_size().expect("size")];
        let info = reader.next_frame(&mut buffer).expect("image");
        buffer.truncate(info.buffer_size());
        (buffer, info.width, info.height)
    }

    /// The transparent pixels around a white stroke carry its white, not black: filtered, the
    /// edge stays white instead of fading through grey.
    #[test]
    fn transparent_pixels_next_to_a_stroke_carry_its_colour() {
        let document = svg_document(
            r##"<rect x="8" y="8" width="8" height="8" fill="#ffffff"/>"##,
            "0 0 24 24",
            24.,
            24.,
            1.,
        );
        let image = Image::from_bytes(ImageFormat::Png, rasterize(&document).expect("a PNG"));
        let (pixels, width, _) = decoded(&image);
        let pixel = |x: usize, y: usize| {
            let at = (y * width as usize + x) * 4;
            [pixels[at], pixels[at + 1], pixels[at + 2], pixels[at + 3]]
        };
        assert_eq!(pixel(7, 12), [255, 255, 255, 0], "next to the stroke");
        assert_eq!(pixel(2, 2)[3], 0, "far from it, still transparent");
    }

    #[test]
    fn every_glyph_rasterises_at_its_physical_size() {
        let color = Rgba::new(1., 1., 1., 1.);
        let palette = Palette::default();
        let mut images = vec![
            (volume(Speaker::Full, IconPack::Gloof, color, 15., 2.), 30),
            (volume(Speaker::Muted, IconPack::Gloof, color, 15., 2.), 30),
            (radial_gauge(0, color, 20., 2.), 40),
            (radial_gauge(64, color, 20., 2.), 40),
            (bell(false, IconPack::Gloof, color, 14., 2.), 28),
            (download(color, 14., 2.), 28),
            (chevron(90., color, 12., 2.), 24),
            (overflow(color, 18., 2.), 36),
            (gloofy_pose(&crate::gloofy::rest(), palette, 2.), 52),
        ];
        let warn = Some(Rgba::new(0.91, 0.7, 0.29, 1.));
        images.extend(
            [
                (NetGlyph::Static, None),
                (NetGlyph::Wifi { arcs: 0 }, None),
                (NetGlyph::Wifi { arcs: 2 }, warn),
                (NetGlyph::Ethernet, warn),
                (NetGlyph::Offline { wired: false }, None),
                (NetGlyph::Offline { wired: true }, None),
                (NetGlyph::Airplane, None),
            ]
            .map(|(glyph, warn)| (network(glyph, IconPack::Gloof, color, warn, 15., 2.), 30)),
        );
        images.extend(["cpu", "ram", "disk", "net"].map(|topic| {
            (
                resource(topic, IconPack::Gloof, color, 15., 2.).expect("resource glyph"),
                30,
            )
        }));
        images.extend(loof_style::artwork::GloofIcon::ALL.map(|icon| {
            (
                gloof_icon(icon, palette, Rgba::new(0.8, 0.8, 0.8, 1.), 18., 2.),
                36,
            )
        }));
        for (image, width) in images {
            let (pixels, w, _) = decoded(&image);
            assert_eq!(w, width);
            assert!(pixels.chunks(4).any(|pixel| pixel[3] > 0), "empty glyph");
        }
    }

    #[test]
    fn antialiased_edges_keep_their_colour_unpremultiplied() {
        // A smoothed edge of a white line stays white, only more transparent: without
        // un-premultiplication, it would darken and the line would look aliased.
        let (pixels, _, _) = decoded(&radial_gauge(64, Rgba::new(1., 1., 1., 1.), 20., 1.));
        let edges: Vec<&[u8]> = pixels
            .chunks(4)
            .filter(|pixel| (40..200).contains(&pixel[3]))
            .collect();
        assert!(!edges.is_empty());
        assert!(
            edges
                .iter()
                .all(|pixel| pixel[0] >= 250 && pixel[1] >= 250 && pixel[2] >= 250)
        );
    }

    #[test]
    fn the_network_glyph_lights_its_arcs_and_cuts_around_its_dot() {
        let white = Rgba::new(1., 1., 1., 1.);
        let warn = Rgba::new(1., 0., 0., 1.);
        let alpha_sum = |image: &Image| -> u64 {
            decoded(image)
                .0
                .chunks(4)
                .map(|pixel| u64::from(pixel[3]))
                .sum()
        };
        // Unlit arcs remain a track: fewer arcs, less ink, but never nothing.
        let wifi = |arcs| {
            alpha_sum(&network(
                NetGlyph::Wifi { arcs },
                IconPack::Gloof,
                white,
                None,
                24.,
                1.,
            ))
        };
        let (one, three) = (wifi(1), wifi(3));
        assert!(0 < one && one < three, "{one} {three}");
        // The dot is painted in its colour, and the ring around it is cut out of the link.
        let (pixels, w, _) = decoded(&network(
            NetGlyph::Ethernet,
            IconPack::Gloof,
            white,
            Some(warn),
            24.,
            1.,
        ));
        let at = |x: usize, y: usize| &pixels[(y * w as usize + x) * 4..][..4];
        let centre = at(19, 18);
        assert!(
            centre[0] > 200 && centre[1] < 60 && centre[3] > 200,
            "{centre:?}"
        );
        // (15, 18) lies on the Ethernet body's right side, inside the cut ring.
        let without = decoded(&network(
            NetGlyph::Ethernet,
            IconPack::Gloof,
            white,
            None,
            24.,
            1.,
        ))
        .0;
        let ring = (18 * w as usize + 15) * 4 + 3;
        assert!(
            without[ring] > pixels[ring],
            "{} {}",
            without[ring],
            pixels[ring]
        );
    }

    /// The 24-unit document of a pack glyph, `side` px a side at `scale`.
    fn pack_document(pack: IconPack, role: IconRole, color: &str, side: f32, scale: f32) -> String {
        let glyph = loof_style::icons::glyph(pack, role, color, 1.).expect("a pack glyph");
        svg_document(&glyph.in_24_box(), "0 0 24 24", side, side, scale)
    }

    fn ink(pixels: &[u8], width: u32) -> Option<(usize, usize, usize, usize)> {
        let width = width as usize;
        let mut bounds: Option<(usize, usize, usize, usize)> = None;
        for (index, pixel) in pixels.chunks(4).enumerate() {
            if pixel[3] > 40 {
                let (x, y) = (index % width, index / width);
                bounds = Some(match bounds {
                    None => (x, y, x, y),
                    Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
                });
            }
        }
        bounds
    }

    const PACKS: [IconPack; 3] = [IconPack::Lucide, IconPack::Fluent, IconPack::Phosphor];

    #[test]
    fn every_role_of_every_pack_parses_in_usvg_and_leaves_ink() {
        for pack in PACKS {
            for role in IconRole::ALL {
                if loof_style::icons::source(pack, role).is_none() {
                    continue;
                }
                let document = pack_document(pack, role, "#ffffff", 24., 1.);
                assert!(
                    resvg::usvg::Tree::from_str(&document, &resvg::usvg::Options::default())
                        .is_ok(),
                    "{pack:?} {role:?}: {document}"
                );
                let png = rasterize(&document).unwrap_or_else(|| panic!("{pack:?} {role:?}"));
                let image = Image::from_bytes(ImageFormat::Png, png);
                let (pixels, w, _) = decoded(&image);
                assert!(ink(&pixels, w).is_some(), "{pack:?} {role:?} is blank");
            }
        }
    }

    #[test]
    fn a_pack_glyph_is_painted_in_the_resolved_colour_never_the_default_ink() {
        // `currentColor` left in a document renders black in usvg, which has no `color` to inherit.
        for pack in PACKS {
            for role in IconRole::ALL {
                if loof_style::icons::source(pack, role).is_none() {
                    continue;
                }
                let png = rasterize(&pack_document(pack, role, "#ff0000", 24., 2.)).unwrap();
                let image = Image::from_bytes(ImageFormat::Png, png);
                let (pixels, _, _) = decoded(&image);
                let solid: Vec<&[u8]> = pixels.chunks(4).filter(|p| p[3] > 200).collect();
                assert!(!solid.is_empty(), "{pack:?} {role:?}");
                assert!(
                    solid.iter().all(|p| p[0] >= 250 && p[1] <= 5 && p[2] <= 5),
                    "{pack:?} {role:?} has pixels of another colour"
                );
            }
        }
    }

    #[test]
    fn the_opacity_of_the_ink_reaches_a_pack_glyph() {
        let faded = Rgba::new(1., 1., 1., 0.5);
        for pack in PACKS {
            let image = resource("cpu", pack, faded, 15., 2.).unwrap();
            let (pixels, _, _) = decoded(&image);
            let peak = pixels.chunks(4).map(|p| p[3]).max().unwrap();
            assert!((120..=135).contains(&peak), "{pack:?}: {peak}");
        }
    }

    #[test]
    fn a_pack_draws_its_roles_and_a_variant_it_lacks_falls_back_on_its_base() {
        let color = Rgba::new(1., 1., 1., 1.);
        let bytes = |image: Arc<Image>| image.bytes().to_vec();
        let net = |glyph, pack| bytes(network(glyph, pack, color, None, 15., 2.));
        // Fluent draws its own Ethernet (its plug), not gloof's.
        assert_ne!(
            net(NetGlyph::Ethernet, IconPack::Fluent),
            net(NetGlyph::Ethernet, IconPack::Gloof)
        );
        assert_ne!(
            net(NetGlyph::Airplane, IconPack::Fluent),
            net(NetGlyph::Airplane, IconPack::Gloof)
        );
        let bell = |unread, pack| bytes(bell(unread, pack, color, 14., 2.));
        // Phosphor has no unread bell: its plain bell stands in, not gloof's.
        assert_eq!(
            bell(true, IconPack::Phosphor),
            bell(false, IconPack::Phosphor)
        );
        assert_ne!(bell(true, IconPack::Phosphor), bell(true, IconPack::Gloof));
        // Lucide has the unread bell, and it is not the plain one.
        assert_ne!(bell(true, IconPack::Lucide), bell(false, IconPack::Lucide));
        // The gloof pack stays today's glyphs: its speaker has no low state.
        let speaker = |speaker, pack| bytes(volume(speaker, pack, color, 15., 2.));
        assert_eq!(
            speaker(Speaker::Low, IconPack::Gloof),
            speaker(Speaker::Full, IconPack::Gloof)
        );
        assert_ne!(
            speaker(Speaker::Low, IconPack::Lucide),
            speaker(Speaker::Full, IconPack::Lucide)
        );
        // An unknown topic has no icon in any pack.
        assert!(resource("bogus", IconPack::Lucide, color, 15., 2.).is_none());
    }

    #[test]
    fn the_speaker_follows_the_mute_and_the_level() {
        assert_eq!(Speaker::of(true, Some(80)), Speaker::Muted);
        assert_eq!(Speaker::of(false, Some(0)), Speaker::Low);
        assert_eq!(Speaker::of(false, Some(33)), Speaker::Low);
        assert_eq!(Speaker::of(false, Some(34)), Speaker::Full);
        assert_eq!(Speaker::of(false, None), Speaker::Full);
    }

    #[test]
    fn a_pack_keeps_its_framing_whatever_the_unit_of_its_box() {
        // The 24-unit document of a glyph is the picture of its native box: same ink, same place.
        for (pack, side) in [
            (IconPack::Lucide, 24.),
            (IconPack::Fluent, 20.),
            (IconPack::Phosphor, 256.),
        ] {
            let glyph = loof_style::icons::glyph(pack, IconRole::Cpu, "#ffffff", 1.).expect("cpu");
            let native = svg_document(&glyph.body, &format!("0 0 {side} {side}"), 15., 15., 4.);
            let normalised = pack_document(pack, IconRole::Cpu, "#ffffff", 15., 4.);
            let load = |document: &str| {
                let image = Image::from_bytes(ImageFormat::Png, rasterize(document).unwrap());
                decoded(&image)
            };
            let ((a, w, _), (b, _, _)) = (load(&native), load(&normalised));
            assert_eq!(ink(&a, w), ink(&b, w), "{pack:?}");
            let sum = |pixels: &[u8]| -> i64 { pixels.chunks(4).map(|p| i64::from(p[3])).sum() };
            let (a, b) = (sum(&a), sum(&b));
            assert!((a - b).abs() * 100 <= a, "{pack:?}: {a} vs {b}");
        }
    }

    #[test]
    fn a_pack_glyph_has_the_optical_size_of_the_gloof_one_beside_it() {
        // The module glyphs of a Bar sit side by side: a pack icon must not look smaller or larger
        // than gloof's by more than a quarter, for any role both draw.
        let color = Rgba::new(1., 1., 1., 1.);
        let extent = |image: &Image| {
            let (pixels, w, _) = decoded(image);
            let (x0, y0, x1, y1) = ink(&pixels, w).expect("ink");
            ((x1 - x0 + 1).max(y1 - y0 + 1)) as f32
        };
        let resource = |topic: &str, pack| extent(&resource(topic, pack, color, 15., 4.).unwrap());
        let speaker = |pack| extent(&volume(Speaker::Full, pack, color, 15., 4.));
        let bell = |pack| extent(&bell(false, pack, color, 14., 4.));
        for pack in PACKS {
            let mut ratios = vec![
                ("speaker", speaker(pack) / speaker(IconPack::Gloof)),
                ("bell", bell(pack) / bell(IconPack::Gloof)),
            ];
            for topic in ["cpu", "ram", "disk", "net"] {
                ratios.push((
                    topic,
                    resource(topic, pack) / resource(topic, IconPack::Gloof),
                ));
            }
            for (what, ratio) in ratios {
                assert!((0.75..=1.25).contains(&ratio), "{pack:?} {what}: {ratio}");
            }
        }
    }

    #[test]
    fn the_no_internet_dot_sits_over_a_pack_glyph() {
        let white = Rgba::new(1., 1., 1., 1.);
        let warn = Rgba::new(1., 0., 0., 1.);
        let wifi = NetGlyph::Wifi { arcs: 3 };
        for pack in PACKS {
            let (pixels, w, _) = decoded(&network(wifi, pack, white, Some(warn), 24., 1.));
            let at = |x: usize, y: usize| &pixels[(y * w as usize + x) * 4..][..4];
            let centre = at(19, 18);
            assert!(
                centre[0] > 200 && centre[1] < 60 && centre[3] > 200,
                "{pack:?}: {centre:?}"
            );
            // The link is still there around it.
            let without = decoded(&network(wifi, pack, white, None, 24., 1.)).0;
            let alpha = |pixels: &[u8]| -> i64 { pixels.chunks(4).map(|p| i64::from(p[3])).sum() };
            assert!(alpha(&pixels) > alpha(&without) / 2, "{pack:?}");
        }
    }

    /// Manual diagnostic: `LOOF_GLYPH_DUMP=<folder>` writes a few rasterized glyphs.
    #[test]
    fn dump_rasterised_glyphs_when_asked() {
        let Ok(dir) = std::env::var("LOOF_GLYPH_DUMP") else {
            return;
        };
        let color = Rgba::new(0.8, 0.8, 0.8, 1.);
        for (name, image) in [
            ("gauge", radial_gauge(64, color, 20., 4.)),
            (
                "net",
                resource("net", IconPack::Gloof, color, 15., 4.).unwrap(),
            ),
            (
                "vol",
                volume(Speaker::Full, IconPack::Gloof, color, 15., 4.),
            ),
            (
                "unpin",
                leave_badge(false, Rgba::new(0.12, 0.13, 0.17, 0.95), color, 22., 4.),
            ),
            (
                "ungroup",
                leave_badge(true, Rgba::new(0.12, 0.13, 0.17, 0.95), color, 22., 4.),
            ),
        ] {
            std::fs::write(format!("{dir}/{name}.png"), image.bytes()).unwrap();
        }
        // Every role of every pack, 15 px at 4x, the way the Bar draws them, beside gloof's own.
        for pack in IconPack::ALL {
            for role in IconRole::ALL {
                let Some(glyph) = loof_style::icons::glyph(pack, role, "#cccccc", 1.) else {
                    continue;
                };
                let document = svg_document(&glyph.in_24_box(), "0 0 24 24", 15., 15., 4.);
                let name = format!("pack-{}-{}.png", pack.key(), role.key());
                std::fs::write(format!("{dir}/{name}"), rasterize(&document).unwrap()).unwrap();
            }
        }
        for (name, image) in [
            ("cpu", resource("cpu", IconPack::Gloof, color, 15., 4.)),
            ("ram", resource("ram", IconPack::Gloof, color, 15., 4.)),
            ("disk", resource("disk", IconPack::Gloof, color, 15., 4.)),
        ] {
            std::fs::write(
                format!("{dir}/pack-gloof-{name}.png"),
                image.unwrap().bytes(),
            )
            .unwrap();
        }
        // Gloofy at rest then in the middle of a few expressions.
        use crate::gloofy::{Expression, expression_pose};
        use std::time::Duration;
        let pose = |expression: Expression, ms: u64| {
            expression_pose(expression, Duration::from_millis(ms))
        };
        let poses = [
            ("mark", crate::gloofy::rest()),
            ("wink", pose(Expression::Wink, 310)),
            ("double-blink", pose(Expression::DoubleBlink, 246)),
            ("look-left", pose(Expression::LookLeft, 600)),
            ("look-right", pose(Expression::LookRight, 600)),
            ("surprised-crouch", pose(Expression::Surprised, 240)),
            ("surprised", pose(Expression::Surprised, 400)),
            ("squint", pose(Expression::Squint, 500)),
            ("bounce", pose(Expression::Bounce, 396)),
            ("sleepy", pose(Expression::Sleepy, 1260)),
        ];
        for (name, pose) in poses {
            let image = gloofy_pose(&pose, Palette::default(), 8.);
            std::fs::write(format!("{dir}/gloofy-{name}.png"), image.bytes()).unwrap();
        }
    }
}
