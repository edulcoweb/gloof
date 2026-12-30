//! Window previews on hover of an application of the Dock or of the Bar's Applications Module: a
//! popup of the host on the Flyout surface of the Theme. By default a list, one row
//! per window of the hovered application (icon, title, a cross on hover); with the live thumbnails
//! (`preview_thumbnails`), a small thumbnail heads each row; the Row, Column and Grid layouts are
//! titled tiles around a thumbnail. Click = activate, middle click or cross = close, and, once the
//! popup has the keyboard, the keys of `popup::nav` (arrows, Enter activates, Delete closes). The
//! popup opens without taking the keyboard, and hides after a grace period while the pointer goes
//! from the surface to it. Only the core's opaque identifiers go back out, as commands
//! (`window.focus`, `window.close`).
//!
//! The thumbnails are DWM's, cropped to each window's visible frame, but GPUI paints them:
//! they are registered on a cloaked host window, captured as one texture of the renderer
//! (`thumbnail_source`), and each is painted in its box as an image is. They are then part of
//! the popup's content: its pose, its opacity and its glass apply to them as to the rest.
//!
//! Where that capture cannot be had, the thumbnails are a native layer as before: registered on
//! the popup's window, they follow at every frame the pose the popup's Stage draws its content
//! with, DWM draws them above whatever GPUI paints in their rectangle, and the popup keeps its
//! content out of its glass, which would cover them.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, Context, FocusHandle, FontWeight, KeyDownEvent, MouseButton, MouseMoveEvent,
    Pixels, SharedString, Window, canvas, div, img, point, prelude::*, px, size,
};
use loof_ipc::dock::{DockWindow, WindowId};
use windows::Win32::Foundation::{HWND, POINT, RECT};

use crate::args::Edge;
use crate::core_link::Command;
use crate::dock_theme::Previews;
use crate::popup::nav;
use crate::popup_theme::Kind;

const RESPONSE_LIMIT: u64 = 8 * 1024;
const CLIENT_TIMEOUT: Duration = Duration::from_millis(100);
/// Owner of the previews' popup: the surfaces tell it from their own menus.
pub const OWNER: &str = "preview";
/// Grace before hiding the previews: transit from the surface to the popup.
const GRACE: Duration = Duration::from_millis(220);
/// Appearance delay at the first hover; chaining from one icon to the next is immediate.
pub const DELAY: Duration = Duration::from_millis(400);
/// One step of a passage from one application to another: about a frame at 120 Hz.
const GLIDE_STEP: Duration = Duration::from_millis(8);
/// A step slower than this breaks the passage's promise (no frame over 50 ms): the log says so.
const SLOW_GLIDE_STEP: Duration = Duration::from_millis(50);

/// The list: its width, its rows and the line above them
/// that names the application when it has several windows; with thumbnails, wider and taller rows
/// headed by a small thumbnail.
const LIST_WIDTH: f32 = 300.;
const ROW: f32 = 36.;
const MINI_WIDTH: f32 = 340.;
const MINI_ROW: f32 = 48.;
const MINI: (f32, f32) = (64., 38.);
const ROW_GAP: f32 = 2.;
const HEADER: f32 = 24.;
const ICON: f32 = 16.;
const CROSS: f32 = 20.;
/// A tile (mockup, A): its title line above the thumbnail.
const TILE_HEAD: f32 = 24.;
const TILE_ICON: f32 = 14.;
/// A minimized window shows its last frame, dimmed.
const MINIMIZED_OPACITY: f32 = 0.55;
/// How often the previews look for a new picture of their thumbnails: under a frame.
const FRESH: Duration = Duration::from_millis(8);

/// Resolution endpoint for the opaque identifiers, supplied by the core at launch.
#[derive(Clone, Debug, Default)]
pub struct Resolver {
    pub port: u16,
    pub token: String,
    pub surface: String,
}

#[derive(serde::Serialize)]
struct ResolveRequest<'a> {
    token: &'a str,
    surface: &'a str,
    ids: &'a [i64],
}

#[derive(serde::Deserialize)]
struct ResolveResponse {
    ids: Option<Vec<i64>>,
}

/// Opaque identifiers → HWND, time-bounded: the call happens on the UI thread at each hover that
/// shows thumbnails.
fn resolve(resolver: &Resolver, ids: &[i64]) -> Option<Vec<i64>> {
    if resolver.port == 0 || resolver.token.is_empty() || ids.is_empty() {
        return None;
    }
    let address = SocketAddr::from(([127, 0, 0, 1], resolver.port));
    let mut stream = TcpStream::connect_timeout(&address, CLIENT_TIMEOUT).ok()?;
    stream.set_read_timeout(Some(CLIENT_TIMEOUT)).ok()?;
    stream.set_write_timeout(Some(CLIENT_TIMEOUT)).ok()?;
    let request = serde_json::to_vec(&ResolveRequest {
        token: &resolver.token,
        surface: &resolver.surface,
        ids,
    })
    .ok()?;
    stream.write_all(&request).ok()?;
    stream.shutdown(Shutdown::Write).ok()?;
    let mut bytes = Vec::new();
    stream
        .take(RESPONSE_LIMIT + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > RESPONSE_LIMIT {
        return None;
    }
    let resolved = serde_json::from_slice::<ResolveResponse>(&bytes)
        .ok()?
        .ids?;
    (resolved.len() == ids.len()).then_some(resolved)
}

/// Layout of the previews (`preview_layout` of the `applications` module).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Layout {
    /// One row per window, a list (the product default).
    #[default]
    List,
    /// One row of thumbnails.
    Row,
    /// One column of thumbnails.
    Column,
    /// A roughly square grid of thumbnails, filled row by row.
    Grid,
}

impl Layout {
    pub fn parse(value: &str) -> Self {
        match value {
            "row" => Self::Row,
            "column" => Self::Column,
            "grid" => Self::Grid,
            _ => Self::List,
        }
    }

    /// Columns and rows for `count` tiles.
    fn shape(self, count: usize) -> (usize, usize) {
        let count = count.max(1);
        match self {
            Self::Row => (count, 1),
            Self::Column | Self::List => (1, count),
            Self::Grid => {
                let columns = (count as f32).sqrt().ceil() as usize;
                (columns, count.div_ceil(columns))
            }
        }
    }
}

/// How the previews show: a list, a list headed by small thumbnails, or tiles in a layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Presentation {
    List,
    Mini,
    Tiles(Layout),
}

impl Presentation {
    /// The list unless thumbnails were asked (`thumbnails`, or a layout of tiles) and the windows
    /// resolved (`live`): without them, the list.
    fn of(layout: Layout, thumbnails: bool, live: bool) -> Self {
        match layout {
            _ if !live => Self::List,
            Layout::List if thumbnails => Self::Mini,
            Layout::List => Self::List,
            tiles => Self::Tiles(tiles),
        }
    }

    fn live(layout: Layout, thumbnails: bool) -> bool {
        thumbnails || layout != Layout::List
    }
}

/// Tiles laid out: each one's box (`x`, `y`, `width`, `height`, logical pixels, band and title
/// included), the size of them all, and the height of their thumbnails.
#[derive(Clone, Debug, PartialEq)]
struct Tiles {
    cells: Vec<(f32, f32, f32, f32)>,
    size: (f32, f32),
    thumb: f32,
}

/// Lays out tiles of thumbnail ratios `aspects` in `layout`: one thumbnail height (`height`, the
/// Theme's), each tile its thumbnail with the `band` around it and its title line above, each column
/// as wide as its widest tile (the others centred in it), `gap` between tiles. The thumbnails shrink
/// by one factor when the tiles exceed `max`; titles and bands keep their size.
fn tile_layout(
    layout: Layout,
    aspects: &[f32],
    height: f32,
    band: f32,
    gap: f32,
    max: (f32, f32),
) -> Tiles {
    let (columns, rows) = layout.shape(aspects.len());
    let mut column_aspects = vec![0f32; columns];
    for (index, aspect) in aspects.iter().enumerate() {
        let column = index % columns;
        column_aspects[column] = column_aspects[column].max(*aspect);
    }
    let fixed = (
        columns as f32 * 2. * band + (columns - 1) as f32 * gap,
        rows as f32 * (TILE_HEAD + 2. * band) + (rows - 1) as f32 * gap,
    );
    let ideal = (
        height * column_aspects.iter().sum::<f32>(),
        height * rows as f32,
    );
    let factor = if ideal.0 > 0. && ideal.1 > 0. {
        ((max.0 - fixed.0) / ideal.0)
            .min((max.1 - fixed.1) / ideal.1)
            .clamp(0.1, 1.)
    } else {
        1.
    };
    let thumb = height * factor;
    let column_widths: Vec<f32> = column_aspects
        .iter()
        .map(|aspect| thumb * aspect + 2. * band)
        .collect();
    let mut column_left = Vec::with_capacity(columns);
    let mut x = 0.;
    for width in &column_widths {
        column_left.push(x);
        x += width + gap;
    }
    let tile_height = TILE_HEAD + thumb + 2. * band;
    let cells = aspects
        .iter()
        .enumerate()
        .map(|(index, aspect)| {
            let (column, row) = (index % columns, index / columns);
            let width = thumb * aspect + 2. * band;
            (
                column_left[column] + (column_widths[column] - width) / 2.,
                row as f32 * (tile_height + gap),
                width,
                tile_height,
            )
        })
        .collect();
    Tiles {
        cells,
        size: (
            column_widths.iter().sum::<f32>() + (columns - 1) as f32 * gap,
            rows as f32 * tile_height + (rows - 1) as f32 * gap,
        ),
        thumb,
    }
}

/// The part of a `bounds` box a thumbnail of ratio `aspect` fills, centred in it.
fn fit(bounds: (f32, f32, f32, f32), aspect: f32) -> (f32, f32, f32, f32) {
    let (x, y, width, height) = bounds;
    if aspect <= 0. || width <= 0. || height <= 0. {
        return bounds;
    }
    let (fitted_width, fitted_height) = if width / height > aspect {
        (height * aspect, height)
    } else {
        (width, width / aspect)
    };
    (
        x + (width - fitted_width) / 2.,
        y + (height - fitted_height) / 2.,
        fitted_width,
        fitted_height,
    )
}

/// What DWM shows of a window: its handle, the part of it that is its visible frame (without the
/// invisible resize borders Windows keeps around it; the whole window when minimized), and its
/// ratio.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Source {
    hwnd: isize,
    frame: Option<RECT>,
    aspect: f32,
}

fn aspect_of(rect: RECT) -> Option<f32> {
    let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
    (width > 0 && height > 0).then(|| (width as f32 / height as f32).clamp(0.4, 2.4))
}

/// Measures the window `hwnd`: a minimized one by its restored size.
fn measure(hwnd: isize, minimized: bool) -> Source {
    use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowPlacement, GetWindowRect, WINDOWPLACEMENT,
    };
    let handle = HWND(hwnd as *mut _);
    let fallback = 16. / 9.;
    if minimized {
        let mut placement = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        // SAFETY: state read of a window resolved by the core, on a local structure; a window
        // gone in the meantime fails.
        let aspect = unsafe { GetWindowPlacement(handle, &mut placement) }
            .ok()
            .and_then(|_| aspect_of(placement.rcNormalPosition));
        return Source {
            hwnd,
            frame: None,
            aspect: aspect.unwrap_or(fallback),
        };
    }
    let mut rect = RECT::default();
    // SAFETY: as above.
    if unsafe { GetWindowRect(handle, &mut rect) }.is_err() {
        return Source {
            hwnd,
            frame: None,
            aspect: fallback,
        };
    }
    let mut frame = rect;
    // SAFETY: as above; on failure the window rectangle stands.
    let _ = unsafe {
        DwmGetWindowAttribute(
            handle,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut frame).cast(),
            std::mem::size_of::<RECT>() as u32,
        )
    };
    Source {
        hwnd,
        // The thumbnail's source is in the window's coordinates, from its top-left corner.
        frame: Some(RECT {
            left: frame.left - rect.left,
            top: frame.top - rect.top,
            right: frame.right - rect.left,
            bottom: frame.bottom - rect.top,
        }),
        aspect: aspect_of(frame).unwrap_or(fallback),
    }
}

/// A window as the previews show it.
#[derive(Clone, Debug, PartialEq)]
struct Listed {
    id: WindowId,
    title: String,
    minimized: bool,
    focused: bool,
    /// Its thumbnail's source, when the previews show thumbnails.
    source: Option<Source>,
}

impl From<&DockWindow> for Listed {
    fn from(window: &DockWindow) -> Self {
        Self {
            id: window.id,
            title: window.title.clone(),
            minimized: window.minimized,
            focused: window.focused,
            source: None,
        }
    }
}

/// Where the previews open: the hovered icon, in physical screen pixels. `along` is its centre
/// along the surface's edge, `icon_edge` its inner edge, toward the inside of the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Anchor {
    pub along: i32,
    pub icon_edge: i32,
    pub edge: Edge,
}

impl Anchor {
    fn point(self) -> POINT {
        if self.edge.lateral() {
            POINT {
                x: self.icon_edge,
                y: self.along,
            }
        } else {
            POINT {
                x: self.along,
                y: self.icon_edge,
            }
        }
    }
}

/// The previews of one application: its windows `windows` on the surface `surface`, under its
/// `title` and `icon`, in `layout`, with or without live `thumbnails`.
pub struct Request {
    pub surface: String,
    pub title: String,
    pub icon: Option<Arc<gpui::Image>>,
    pub windows: Vec<WindowId>,
    pub anchor: Anchor,
    pub layout: Layout,
    pub thumbnails: bool,
    pub look: Previews,
}

/// The previews shown: their popup and view, and the grace period that runs out.
struct Shown {
    id: u64,
    view: gpui::WeakEntity<List>,
    /// The pointer was over the popup at the last tick: leaving it starts the grace period.
    inside: bool,
    hide_at: Option<Instant>,
    /// Where the surface stands now: a passage to another application starts from there.
    bounds: Bounds<Pixels>,
    /// The passage under way, counted: a newer one stops the older one where it is.
    glide: u64,
}

thread_local! {
    /// Resolution endpoint and connection of each surface, by name: the core only resolves a
    /// window for the surface whose snapshot contains it, and takes its commands from it.
    static SURFACES: RefCell<HashMap<String, (Resolver, Sender<Command>)>> =
        RefCell::new(HashMap::new());
    /// The windows each surface knows, for their titles and states.
    static WINDOWS: RefCell<HashMap<String, Vec<Listed>>> = RefCell::new(HashMap::new());
    static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

pub fn configure(resolver: Resolver, commands: Sender<Command>) {
    SURFACES.with_borrow_mut(|surfaces| {
        surfaces.insert(resolver.surface.clone(), (resolver, commands))
    });
}

/// The windows of `surface` changed (snapshot or delta applied).
pub fn observe(surface: &str, windows: &[DockWindow]) {
    WINDOWS.with_borrow_mut(|known| {
        known.insert(
            surface.to_owned(),
            windows.iter().map(Listed::from).collect(),
        )
    });
}

/// The windows `ids` of `surface`, in that order; a window the surface no longer knows is left out.
fn listed(surface: &str, ids: &[WindowId]) -> Vec<Listed> {
    WINDOWS.with_borrow(|known| {
        let windows = known.get(surface).map(Vec::as_slice).unwrap_or_default();
        ids.iter()
            .filter_map(|id| windows.iter().find(|window| window.id == *id).cloned())
            .collect()
    })
}

/// Gives `rows` their thumbnails' sources, resolved by the core for `surface`. All or nothing:
/// false when the core does not answer.
fn resolve_sources(surface: &str, rows: &mut [Listed]) -> bool {
    let ids: Vec<WindowId> = rows.iter().map(|row| row.id).collect();
    let Some(native) = SURFACES.with_borrow(|surfaces| {
        surfaces
            .get(surface)
            .and_then(|(resolver, _)| resolve(resolver, &ids))
    }) else {
        return false;
    };
    for (row, hwnd) in rows.iter_mut().zip(native) {
        row.source = Some(measure(hwnd as isize, row.minimized));
    }
    true
}

fn send(surface: &str, method: &'static str, id: WindowId) {
    SURFACES.with_borrow(|surfaces| {
        if let Some((_, commands)) = surfaces.get(surface) {
            let _ = commands.send(Command::notify(method, serde_json::json!({ "id": id })));
        }
    });
}

fn shown_id() -> Option<u64> {
    SHOWN.with_borrow(|shown| shown.as_ref().map(|shown| shown.id))
}

/// Are the previews displayed (to chain without delay from one icon to the next)?
pub fn is_shown() -> bool {
    shown_id().is_some_and(crate::popup::is_open_id)
}

/// May previews open now? Not over another popup (a menu, a Flyout): only over the previews.
pub fn may_show() -> bool {
    !crate::popup::is_open() || crate::popup::is_open_from(OWNER)
}

/// Hiding after the grace period; cancelled if the pointer reaches the popup or another icon.
pub fn schedule_hide() {
    SHOWN.with_borrow_mut(|shown| {
        if let Some(shown) = shown.as_mut() {
            shown.hide_at.get_or_insert(Instant::now() + GRACE);
        }
    });
}

/// Hides the previews, with the exit of their surface.
pub fn hide() {
    if let Some(shown) = SHOWN.with_borrow_mut(Option::take) {
        crate::popup::close_later(shown.id);
    }
}

/// One tick of the host: the pointer over the popup holds it, leaving it starts the grace period,
/// whose end hides it. Previews replaced by a menu, or closed by a click elsewhere, are forgotten.
pub fn poll() {
    let Some(id) = shown_id() else {
        return;
    };
    if !crate::popup::is_open_id(id) {
        SHOWN.with_borrow_mut(|shown| *shown = None);
        return;
    }
    let inside = crate::popup::window_of(id).is_some_and(|hwnd| {
        crate::native::is_visible(hwnd)
            && cursor().is_some_and(|(x, y)| crate::native::contains_point(hwnd, x, y))
    });
    let now = Instant::now();
    let expired = SHOWN.with_borrow_mut(|shown| {
        let Some(shown) = shown.as_mut() else {
            return false;
        };
        if inside {
            shown.inside = true;
            shown.hide_at = None;
        } else if std::mem::take(&mut shown.inside) {
            shown.hide_at.get_or_insert(now + GRACE);
        }
        shown.hide_at.is_some_and(|at| now >= at)
    });
    if expired {
        hide();
    }
}

/// The pointer, in physical screen pixels.
fn cursor() -> Option<(i32, i32)> {
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut cursor = POINT::default();
    // SAFETY: Win32 state read on a local structure.
    unsafe { GetCursorPos(&mut cursor) }.ok()?;
    Some((cursor.x, cursor.y))
}

/// The screen that holds `point` and its scale, in physical pixels.
fn screen_at(point: POINT) -> Option<(RECT, f32)> {
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    };
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    let mut monitor = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: Win32 state reads on local structures.
    unsafe {
        let handle = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        if !GetMonitorInfoW(handle, &mut monitor).as_bool() {
            return None;
        }
        let (mut dpi, mut unused) = (96, 96);
        let _ = GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dpi, &mut unused);
        Some((monitor.rcMonitor, dpi.max(96) as f32 / 96.))
    }
}

/// Top-left corner of a popup of `size` opened away from the surface `edge`: centred on `along`
/// (the icon centre along that edge), `inset` past `icon_edge` (the inner edge of the icon), kept
/// on `screen`. Physical pixels.
fn origin(
    edge: Edge,
    along: i32,
    icon_edge: i32,
    size: (i32, i32),
    inset: i32,
    screen: RECT,
) -> (i32, i32) {
    let centred = |length: i32, start: i32, end: i32| {
        (along - length / 2).clamp(start, (end - length).max(start))
    };
    let (width, height) = size;
    match edge {
        Edge::Bottom => (
            centred(width, screen.left, screen.right),
            (icon_edge - height - inset).max(screen.top),
        ),
        Edge::Top => (
            centred(width, screen.left, screen.right),
            (icon_edge + inset).min(screen.bottom - height),
        ),
        Edge::Left => (
            (icon_edge + inset).min(screen.right - width),
            centred(height, screen.top, screen.bottom),
        ),
        Edge::Right => (
            (icon_edge - width - inset).max(screen.left),
            centred(height, screen.top, screen.bottom),
        ),
    }
}

/// The room a popup has at `anchor` on `screen` of `scale`, in physical pixels: between the icon,
/// `margin` past it, and the screen's far edge, across the whole screen along the surface.
fn room(anchor: Anchor, margin: f32, screen: RECT, scale: f32) -> (i32, i32) {
    let inset = (margin * scale).round() as i32;
    let across = match anchor.edge {
        Edge::Bottom => anchor.icon_edge - inset - screen.top,
        Edge::Top => screen.bottom - anchor.icon_edge - inset,
        Edge::Left => screen.right - anchor.icon_edge - inset,
        Edge::Right => anchor.icon_edge - inset - screen.left,
    }
    .max(1);
    if anchor.edge.lateral() {
        (across, screen.bottom - screen.top)
    } else {
        (screen.right - screen.left, across)
    }
}

/// Logical size of a list of `rows` windows in rows of `row` and of `width`: the application's line
/// above several, the rows, and the popup's padding and border around them. `border` is what the
/// border takes of the width and of the height of the popup (left plus right, top plus bottom).
fn list_size(rows: usize, width: f32, row: f32, look: &Previews, border: (f32, f32)) -> (f32, f32) {
    let rows = rows.max(1);
    let header = if rows > 1 { HEADER } else { 0. };
    let frame = (
        2. * look.inset + border.0.max(0.),
        2. * look.inset + border.1.max(0.),
    );
    (
        width + frame.0,
        header + rows as f32 * row + (rows - 1) as f32 * ROW_GAP + frame.1,
    )
}

/// Bounds of a popup of logical `extent` at `anchor` on `screen` of `scale`, in GPUI logical
/// coordinates (physical pixels divided by the scale of their screen), within the room between the
/// icon and the screen's edges (a list then scrolls); and the point its entry starts from, the
/// icon.
fn place(
    anchor: Anchor,
    extent: (f32, f32),
    margin: f32,
    screen: RECT,
    scale: f32,
) -> (Bounds<Pixels>, gpui::Point<Pixels>) {
    let inset = (margin * scale).round() as i32;
    let room = room(anchor, margin, screen, scale);
    let width = ((extent.0 * scale).round() as i32).min(room.0);
    let height = ((extent.1 * scale).round() as i32).min(room.1);
    let (left, top) = origin(
        anchor.edge,
        anchor.along,
        anchor.icon_edge,
        (width, height),
        inset,
        screen,
    );
    let logical = |value: i32| px(value as f32 / scale);
    let trigger = anchor.point();
    (
        Bounds::new(
            point(logical(left), logical(top)),
            size(logical(width), logical(height)),
        ),
        point(logical(trigger.x), logical(trigger.y)),
    )
}

/// What the popup shows, laid out: its bounds, the point its entry starts from, and its tiles when
/// it shows tiles.
struct Placed {
    bounds: Bounds<Pixels>,
    trigger: gpui::Point<Pixels>,
    tiles: Option<Tiles>,
    /// The scale of the screen the popup opens on.
    scale: f32,
}

/// The thumbnails `content` shows, each at the size of its box on a screen of `scale`: what the
/// capture of the thumbnails is asked for. None for a list without thumbnails.
fn thumbnails(
    content: &Content,
    tiles: Option<&Tiles>,
    scale: f32,
) -> Vec<crate::thumbnail_source::Wanted> {
    let look = &content.look;
    content
        .rows
        .iter()
        .enumerate()
        .filter_map(|(index, row)| {
            let source = row.source?;
            let room = match content.presentation {
                Presentation::List => return None,
                Presentation::Mini => MINI,
                Presentation::Tiles(_) => {
                    let tiles = tiles?;
                    let cell = tiles.cells.get(index)?;
                    (cell.2 - 2. * look.band, tiles.thumb)
                }
            };
            let (_, _, width, height) = fit((0., 0., room.0, room.1), source.aspect);
            Some(crate::thumbnail_source::Wanted {
                source: source.hwnd,
                crop: source.frame,
                size: (
                    ((width * scale).round() as i32).max(1),
                    ((height * scale).round() as i32).max(1),
                ),
            })
        })
        .collect()
}

/// Starts the capture of the thumbnails of `content`, when it shows some: the showing they belong
/// to, `None` for a list without thumbnails or when the capture cannot be had.
fn capture(content: &Content, tiles: Option<&Tiles>, scale: f32) -> Option<u64> {
    crate::thumbnail_source::show(&thumbnails(content, tiles, scale))
}

/// Lays out `content` at its anchor, on the screen of its icon.
fn lay_out(content: &Content) -> Option<Placed> {
    let anchor = content.anchor;
    let look = &content.look;
    let (screen, scale) = screen_at(anchor.point())?;
    let flyout = crate::popup_theme::current().flyout;
    let border = (flyout.border_horizontal(), flyout.border_vertical());
    let count = content.rows.len();
    let (extent, tiles) = match content.presentation {
        Presentation::List => (list_size(count, LIST_WIDTH, ROW, look, border), None),
        Presentation::Mini => (list_size(count, MINI_WIDTH, MINI_ROW, look, border), None),
        Presentation::Tiles(layout) => {
            let room = room(anchor, look.margin, screen, scale);
            let frame = (2. * look.inset + border.0, 2. * look.inset + border.1);
            let max = (
                room.0 as f32 / scale - frame.0,
                room.1 as f32 / scale - frame.1,
            );
            let aspects: Vec<f32> = content
                .rows
                .iter()
                .map(|row| row.source.map_or(16. / 9., |source| source.aspect))
                .collect();
            let tiles = tile_layout(layout, &aspects, look.height, look.band, look.gap, max);
            (
                (tiles.size.0 + frame.0, tiles.size.1 + frame.1),
                Some(tiles),
            )
        }
    };
    let (bounds, trigger) = place(anchor, extent, look.margin, screen, scale);
    Some(Placed {
        bounds,
        trigger,
        tiles,
        scale,
    })
}

/// Shows the previews of `request`: its popup opens, or, already open, takes the new application in
/// place. Windows the surface no longer knows are left out; none left, the previews hide.
pub fn show(cx: &mut App, request: Request) {
    let mut rows = listed(&request.surface, &request.windows);
    if rows.is_empty() {
        hide();
        return;
    }
    let live = Presentation::live(request.layout, request.thumbnails)
        && resolve_sources(&request.surface, &mut rows);
    let content = Content {
        surface: request.surface,
        title: request.title,
        icon: request.icon,
        rows,
        anchor: request.anchor,
        presentation: Presentation::of(request.layout, request.thumbnails, live),
        look: request.look,
    };
    let Some(placed) = lay_out(&content) else {
        return;
    };
    let open = SHOWN.with_borrow_mut(|shown| {
        let shown = shown
            .as_mut()
            .filter(|shown| crate::popup::is_open_id(shown.id))?;
        let view = shown.view.upgrade()?;
        shown.hide_at = None;
        shown.glide += 1;
        Some((shown.id, view, shown.bounds, shown.glide))
    });
    if let Some((id, view, from, generation)) = open {
        let glide = crate::popup::Glide::new(
            from,
            placed.bounds,
            Instant::now(),
            crate::materials::reduced_motion(),
        );
        view.update(cx, |list, cx| {
            // The thumbnails of the previous application go at once, not at the next frame.
            list.thumbs.borrow_mut().clear();
            let captured = capture(&content, placed.tiles.as_ref(), placed.scale);
            list.content = content;
            list.tiles = placed.tiles;
            list.scale = placed.scale;
            list.set_captured(captured);
            list.nav = nav::Nav::default();
            list.glide = Some(glide);
            cx.notify();
        });
        // Outside the update, as an opening: Windows answers a resize with synchronous messages.
        cx.spawn(async move |cx| {
            let mut first = true;
            while gliding(generation) {
                let now = Instant::now();
                let (bounds, arrived) = glide.at(now);
                if !crate::popup::resize(id, Kind::Flyout, bounds) {
                    if first {
                        // Not shown yet: it opens again, at its new place.
                        let _ = cx.update(|cx| {
                            let content = view.read(cx).content.clone();
                            if let Some(placed) = lay_out(&content) {
                                open_list(cx, content, placed);
                            }
                        });
                    }
                    break;
                }
                first = false;
                SHOWN.with_borrow_mut(|shown| {
                    if let Some(shown) = shown.as_mut().filter(|shown| shown.id == id) {
                        shown.bounds = bounds;
                    }
                });
                let took = now.elapsed();
                if took > SLOW_GLIDE_STEP {
                    eprintln!(
                        "[loof-gpui-host] preview passage step took {} ms",
                        took.as_millis()
                    );
                }
                if arrived {
                    break;
                }
                cx.background_executor().timer(GLIDE_STEP).await;
            }
        })
        .detach();
        return;
    }
    open_list(cx, content, placed);
}

fn open_list(cx: &mut App, content: Content, placed: Placed) {
    // Opened by the pointer: the popup does not take the keyboard from the window in front.
    crate::popup::open_popup_with(
        cx,
        OWNER.to_owned(),
        Kind::Flyout,
        placed.bounds,
        Some(placed.trigger),
        false,
        move |id, cx| {
            SHOWN.with_borrow_mut(|shown| {
                *shown = Some(Shown {
                    id,
                    view: cx.entity().downgrade(),
                    inside: false,
                    hide_at: None,
                    bounds: placed.bounds,
                    glide: 0,
                })
            });
            let captured = capture(&content, placed.tiles.as_ref(), placed.scale);
            if captured.is_none() && content.presentation != Presentation::List {
                // DWM draws the thumbnails over the window: the glass stays under it.
                crate::popup::keep_out_of_glass(id);
            }
            // A new picture of the thumbnails draws the previews again.
            cx.spawn(async move |list, cx| {
                loop {
                    cx.background_executor().timer(FRESH).await;
                    let alive = list.update(cx, |list: &mut List, cx| {
                        if list.captured.is_none() {
                            return;
                        }
                        if crate::thumbnail_source::take_fresh() {
                            cx.notify();
                        } else if crate::thumbnail_source::stalled() {
                            // No picture came: DWM draws these thumbnails, over the window.
                            crate::thumbnail_source::give_up();
                            list.set_captured(None);
                            cx.notify();
                        }
                    });
                    if alive.is_err() {
                        break;
                    }
                }
            })
            .detach();
            List {
                id,
                content,
                tiles: placed.tiles,
                scale: placed.scale,
                captured,
                thumbs: Rc::new(RefCell::new(Thumbs::default())),
                nav: nav::Nav::default(),
                focus: cx.focus_handle(),
                claimed: false,
                glide: None,
            }
        },
    );
}

/// Is the passage `generation` still the latest one of the previews shown?
fn gliding(generation: u64) -> bool {
    SHOWN.with_borrow(|shown| {
        shown
            .as_ref()
            .is_some_and(|shown| shown.glide == generation)
    })
}

/// What the previews show: the application and its windows, how, and where they opened.
#[derive(Clone)]
struct Content {
    surface: String,
    title: String,
    icon: Option<Arc<gpui::Image>>,
    rows: Vec<Listed>,
    anchor: Anchor,
    presentation: Presentation,
    look: Previews,
}

/// The DWM thumbnails registered on the popup's window, by window; unregistered when they go.
#[derive(Default)]
struct Thumbs {
    registered: HashMap<WindowId, isize>,
}

impl Thumbs {
    /// The thumbnail of `source` on the popup window `popup`, registered at its first paint.
    fn of(&mut self, id: WindowId, popup: isize, source: &Source) -> Option<isize> {
        use windows::Win32::Graphics::Dwm::DwmRegisterThumbnail;
        if let Some(thumb) = self.registered.get(&id) {
            return Some(*thumb);
        }
        // SAFETY: the popup's own window and a window resolved by the core, only registered.
        let thumb =
            unsafe { DwmRegisterThumbnail(HWND(popup as *mut _), HWND(source.hwnd as *mut _)) }
                .ok()?;
        self.registered.insert(id, thumb);
        Some(thumb)
    }

    fn remove(&mut self, id: WindowId) {
        if let Some(thumb) = self.registered.remove(&id) {
            unregister(thumb);
        }
    }

    fn clear(&mut self) {
        for (_, thumb) in self.registered.drain() {
            unregister(thumb);
        }
    }
}

impl Drop for Thumbs {
    fn drop(&mut self) {
        self.clear();
    }
}

fn unregister(thumb: isize) {
    use windows::Win32::Graphics::Dwm::DwmUnregisterThumbnail;
    // SAFETY: a thumbnail this view registered.
    let _ = unsafe { DwmUnregisterThumbnail(thumb) };
}

/// Places the thumbnail of `window` in `bounds` (its box as laid out, logical pixels of the popup,
/// before the Stage's pose) at this frame: where the pose puts the box, as transparent as the pose
/// and dimmed when minimized. A box the content's mask cuts (a scrolled list) hides it: DWM would
/// draw it over the frame.
fn paint_thumb(
    thumbs: &RefCell<Thumbs>,
    popup: u64,
    window: &Listed,
    bounds: Bounds<Pixels>,
    gpui_window: &mut Window,
) {
    use windows::Win32::Graphics::Dwm::{
        DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_RECTSOURCE,
        DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE, DwmUpdateThumbnailProperties,
    };
    let (Some(source), Some(staged), Some(host)) = (
        window.source,
        crate::popup::staged(popup),
        crate::native::hwnd_of(gpui_window),
    ) else {
        return;
    };
    let Some(thumb) = thumbs.borrow_mut().of(window.id, host, &source) else {
        return;
    };
    let viewport = gpui_window.viewport_size();
    let extent = (f32::from(viewport.width), f32::from(viewport.height));
    let scale = gpui_window.scale_factor();
    let box_ = fit(
        (
            f32::from(bounds.left()),
            f32::from(bounds.top()),
            f32::from(bounds.size.width),
            f32::from(bounds.size.height),
        ),
        source.aspect,
    );
    let (left, top) = staged.place(extent, (box_.0, box_.1));
    let (right, bottom) = staged.place(extent, (box_.0 + box_.2, box_.1 + box_.3));
    let mask = gpui_window.content_mask().bounds;
    let visible = mask.intersect(&bounds) == bounds;
    let dim = if window.minimized {
        MINIMIZED_OPACITY
    } else {
        1.
    };
    let physical = |value: f32| (value * scale).round() as i32;
    let mut flags =
        DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY;
    if source.frame.is_some() {
        flags |= DWM_TNP_RECTSOURCE;
    }
    let properties = DWM_THUMBNAIL_PROPERTIES {
        dwFlags: flags,
        rcDestination: RECT {
            left: physical(left),
            top: physical(top),
            right: physical(right),
            bottom: physical(bottom),
        },
        rcSource: source.frame.unwrap_or_default(),
        opacity: (staged.pose.opacity.clamp(0., 1.) * dim * 255.).round() as u8,
        fVisible: visible.into(),
        fSourceClientAreaOnly: false.into(),
    };
    // SAFETY: a thumbnail this view registered on its own window.
    let _ = unsafe { DwmUpdateThumbnailProperties(thumb, &properties) };
}

struct List {
    id: u64,
    content: Content,
    /// The tiles laid out, when the previews show tiles.
    tiles: Option<Tiles>,
    /// The scale of the screen the popup is on.
    scale: f32,
    /// The showing of the captured thumbnails (`thumbnail_source`), which GPUI paints; `None`
    /// for a list without thumbnails, and where DWM draws them itself over the window.
    captured: Option<u64>,
    /// The DWM thumbnails registered on the popup's window, where they are not captured.
    thumbs: Rc<RefCell<Thumbs>>,
    nav: nav::Nav,
    focus: FocusHandle,
    /// The view took the window's focus (once, at its first frame).
    claimed: bool,
    /// The passage from the previous application: the new content fades in along it.
    glide: Option<crate::popup::Glide>,
}

impl Drop for List {
    fn drop(&mut self) {
        if let Some(captured) = self.captured.take() {
            crate::thumbnail_source::release(captured);
        }
    }
}

impl List {
    /// The thumbnails now belong to the showing `captured`; those of the earlier one are let go,
    /// unless the new ones took their cells.
    fn set_captured(&mut self, captured: Option<u64>) {
        if let Some(earlier) = std::mem::replace(&mut self.captured, captured) {
            crate::thumbnail_source::release(earlier);
        }
        if captured.is_none() && self.content.presentation != Presentation::List {
            crate::popup::keep_out_of_glass(self.id);
        }
    }

    /// The window of `row` comes to the front; the previews hide.
    fn activate(&mut self, row: usize) {
        if let Some(window) = self.content.rows.get(row) {
            send(
                &self.content.surface,
                loof_ipc::dock::method::FOCUS,
                window.id,
            );
        }
        hide();
    }

    /// The window of `row` closes and leaves the previews, which shrink around the others; the last
    /// one gone, the previews hide.
    fn close(&mut self, row: usize, cx: &mut Context<Self>) {
        if row >= self.content.rows.len() {
            return;
        }
        let window = self.content.rows.remove(row);
        self.thumbs.borrow_mut().remove(window.id);
        send(
            &self.content.surface,
            loof_ipc::dock::method::CLOSE,
            window.id,
        );
        if self.content.rows.is_empty() {
            hide();
            return;
        }
        self.nav.rows_changed(&vec![true; self.content.rows.len()]);
        if let Some(placed) = lay_out(&self.content) {
            self.tiles = placed.tiles;
            self.scale = placed.scale;
            if self.captured.is_some() {
                let captured = capture(&self.content, self.tiles.as_ref(), self.scale);
                self.set_captured(captured);
            }
            let (id, bounds) = (self.id, placed.bounds);
            cx.spawn(async move |_, _| {
                crate::popup::resize(id, Kind::Flyout, bounds);
            })
            .detach();
        }
        cx.notify();
    }

    fn key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let rows = vec![true; self.content.rows.len()];
        if event.keystroke.key == "delete" {
            if let Some(row) = self.nav.current() {
                self.close(row, cx);
                cx.stop_propagation();
            }
            return;
        }
        let Some(key) = nav::Key::from_stroke(&event.keystroke) else {
            return;
        };
        let held = event.is_held;
        let press = match self.content.presentation {
            Presentation::Tiles(Layout::Row) => self.nav.press(key.flowing(), &rows, held),
            Presentation::Tiles(Layout::Grid) => {
                let (columns, _) = Layout::Grid.shape(rows.len());
                self.nav.press_grid(key, &rows, columns, held)
            }
            _ => self.nav.press(key, &rows, held),
        };
        match press {
            nav::Press::Ignored => return,
            nav::Press::Moved => cx.notify(),
            nav::Press::Activate(row) => self.activate(row),
        }
        cx.stop_propagation();
    }

    /// The thumbnail of `window` in its box. Captured, it is painted as an image: fitted in the
    /// box, with the previews' corners, dimmed when minimized, and nothing until its first picture
    /// came. Otherwise the canvas paints nothing (what it painted would show through DWM's
    /// thumbnail as it fades), and places that thumbnail where the box lands.
    fn thumb(&self, window: &Listed) -> gpui::AnyElement {
        let thumbs = self.thumbs.clone();
        let popup = self.id;
        let window = window.clone();
        if self.captured.is_none() {
            return canvas(
                move |bounds, _, _| bounds,
                move |_, bounds, gpui_window, _| {
                    paint_thumb(&thumbs, popup, &window, bounds, gpui_window);
                },
            )
            .size_full()
            .into_any_element();
        }
        let radius = self.content.look.radius;
        let dim = if window.minimized {
            MINIMIZED_OPACITY
        } else {
            1.
        };
        div()
            .size_full()
            .opacity(dim)
            .child(
                canvas(
                    move |bounds, _, _| bounds,
                    move |_, bounds, gpui_window, _| {
                        let Some(source) = window.source else {
                            return;
                        };
                        let Some(cell) = crate::thumbnail_source::cell(source.hwnd) else {
                            return;
                        };
                        let (x, y, width, height) = fit(
                            (
                                f32::from(bounds.left()),
                                f32::from(bounds.top()),
                                f32::from(bounds.size.width),
                                f32::from(bounds.size.height),
                            ),
                            source.aspect,
                        );
                        crate::host_texture::paint(
                            gpui_window,
                            Bounds::new(point(px(x), px(y)), size(px(width), px(height))),
                            gpui::Corners::all(px(radius.min(width / 2.).min(height / 2.))),
                            crate::host_texture::THUMBNAILS,
                            cell,
                        );
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }

    /// The title of `window`: muted when minimized, underlined in the previews' active colour when it
    /// has the focus (a state).
    fn title(&self, window: &Listed) -> gpui::Div {
        let theme = crate::popup_theme::current();
        let color = crate::dock_theme::color;
        div()
            .flex_1()
            .min_w_0()
            // Room under the title, which clips its overflow, for the underline.
            .py(px(4.))
            .truncate()
            .when(window.minimized, |title| {
                title.text_color(color(theme.muted))
            })
            .when(window.focused, |title| {
                title
                    .text_color(color(theme.strong))
                    .underline()
                    .text_decoration_2()
                    .text_decoration_color(color(self.content.look.active))
            })
            .child(SharedString::from(window.title.clone()))
    }

    /// The cross that closes the window of `index`: its place is always kept, shown on the hover
    /// of its row or tile (`group`) or under the keyboard focus.
    fn cross(&self, index: usize, group: SharedString, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = crate::popup_theme::current();
        let color = crate::dock_theme::color;
        let focused = self.nav.look(index) == nav::Look::Focused;
        div()
            .id(("preview-close", index))
            .flex_none()
            .size(px(CROSS))
            .rounded(px(6.))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(12.))
            .text_color(color(theme.muted))
            .opacity(if focused { 1. } else { 0. })
            .group_hover(group, |style| style.opacity(1.))
            .hover(move |style| {
                style
                    .bg(color(theme.danger))
                    .text_color(color(theme.strong))
            })
            .on_click(cx.listener(move |list, _, _, cx| {
                cx.stop_propagation();
                list.close(index, cx);
            }))
            .child("✕")
    }

    /// A row or a tile: hovered or focused with the previews' colours, clicked to activate, middle
    /// clicked to close.
    fn item(
        &self,
        index: usize,
        group: SharedString,
        radius: f32,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let color = crate::dock_theme::color;
        let look = &self.content.look;
        let hover = color(look.hover);
        let focus = color(look.focus);
        div()
            .id(("preview", index))
            .group(group)
            .relative()
            .rounded(px(radius))
            .cursor_pointer()
            .map(|item| match self.nav.look(index) {
                nav::Look::Hoverable => item.hover(move |style| style.bg(hover)),
                nav::Look::Plain => item,
                nav::Look::Focused => item.bg(hover).child(
                    div()
                        .absolute()
                        .top_0()
                        .right_0()
                        .bottom_0()
                        .left_0()
                        .rounded(px(radius))
                        .border_2()
                        .border_color(focus),
                ),
            })
            // Like a click on the surface: the core must be able to take the foreground.
            .on_mouse_down(MouseButton::Left, |_, _, _| {
                crate::native::allow_core_foreground();
            })
            .on_click(cx.listener(move |list, _, _, _| list.activate(index)))
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(move |list, _, _, cx| list.close(index, cx)),
            )
    }

    fn icon(&self, side: f32, radius: f32) -> gpui::AnyElement {
        match self.content.icon.clone() {
            Some(icon) => img(icon)
                .flex_none()
                .size(px(side))
                .rounded(px(radius))
                .into_any_element(),
            None => div().flex_none().size(px(side)).into_any_element(),
        }
    }

    /// A row of the list: the application's icon, or a small thumbnail with the thumbnails on.
    fn row(&self, index: usize, window: &Listed, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = crate::popup_theme::current();
        let color = crate::dock_theme::color;
        let mini = self.content.presentation == Presentation::Mini;
        let group = SharedString::from(format!("preview-row-{index}"));
        self.item(index, group.clone(), self.content.look.radius, cx)
            .flex_none()
            .h(px(if mini { MINI_ROW } else { ROW }))
            .pl(px(if mini { 6. } else { 10. }))
            .pr(px(6.))
            .flex()
            .items_center()
            .gap(px(10.))
            .child(if mini {
                div()
                    .flex_none()
                    .w(px(MINI.0))
                    .h(px(MINI.1))
                    .child(self.thumb(window))
                    .into_any_element()
            } else {
                self.icon(ICON, 4.)
            })
            .child(self.title(window))
            .when(window.minimized, |row| {
                row.child(
                    div()
                        .flex_none()
                        .text_size(px(11.))
                        .text_color(color(theme.muted))
                        .child("Minimized"),
                )
            })
            .child(self.cross(index, group, cx))
            .into_any_element()
    }

    /// A tile: its title line (icon, title, cross) above the thumbnail, the band around them.
    fn tile(
        &self,
        index: usize,
        window: &Listed,
        cell: (f32, f32, f32, f32),
        thumb: f32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let theme = crate::popup_theme::current();
        let color = crate::dock_theme::color;
        let look = &self.content.look;
        let group = SharedString::from(format!("preview-tile-{index}"));
        let (x, y, width, height) = cell;
        let head = div()
            .flex_none()
            .h(px(TILE_HEAD))
            .px(px(2.))
            .pb(px(4.))
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .child(self.icon(TILE_ICON, 3.))
            .child(self.title(window))
            .when(window.minimized, |head| {
                head.child(
                    div()
                        .flex_none()
                        .font_weight(FontWeight::NORMAL)
                        .text_color(color(theme.muted))
                        .child("· Minimized"),
                )
            })
            .child(self.cross(index, group.clone(), cx));
        self.item(index, group, look.radius + look.band, cx)
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(width))
            .h(px(height))
            .p(px(look.band))
            .flex()
            .flex_col()
            .child(head)
            .child(
                div()
                    .flex_none()
                    .w(px(width - 2. * look.band))
                    .h(px(thumb))
                    .child(self.thumb(window)),
            )
            .into_any_element()
    }
}

impl Render for List {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        tests::RENDERS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        crate::popup::claim_focus(window, &self.focus, &mut self.claimed);
        // DWM's own thumbnails follow the popup's entry and exit at every frame.
        if self.captured.is_none()
            && crate::popup::staged(self.id).is_some_and(|staged| staged.animating)
        {
            window.request_animation_frame();
        }
        // The content of the next application fades in along the passage, the frame stays.
        let fade = self
            .glide
            .map_or(1., |glide| glide.progress(Instant::now()));
        if fade < 1. {
            window.request_animation_frame();
        } else {
            self.glide = None;
        }
        let theme = crate::popup_theme::current();
        let color = crate::dock_theme::color;
        let rows = self.content.rows.clone();
        let frame = crate::popup::frame(Kind::Flyout)
            .id("previews")
            .track_focus(&self.focus)
            .p(px(self.content.look.inset))
            .on_key_down(cx.listener(|list, event: &KeyDownEvent, _, cx| {
                list.key_down(event, cx);
            }))
            // The pointer takes the highlight back from the keyboard.
            .on_mouse_move(cx.listener(|list, _: &MouseMoveEvent, _, cx| {
                if list.nav.current().is_some() {
                    list.nav.clear();
                    cx.notify();
                }
            }));
        if let Some(tiles) = self.tiles.clone() {
            let cells: Vec<gpui::AnyElement> = rows
                .iter()
                .zip(&tiles.cells)
                .enumerate()
                .map(|(index, (row, cell))| self.tile(index, row, *cell, tiles.thumb, cx))
                .collect();
            return frame.child(
                div()
                    .relative()
                    .flex_none()
                    .opacity(fade)
                    .w(px(tiles.size.0))
                    .h(px(tiles.size.1))
                    .children(cells),
            );
        }
        let count = rows.len();
        let header = (count > 1).then(|| {
            div()
                .flex_none()
                .opacity(fade)
                .h(px(HEADER))
                .px(px(10.))
                .pb(px(6.))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .text_size(px(11.))
                .text_color(color(theme.muted))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(SharedString::from(self.content.title.clone())),
                )
                .child(
                    div()
                        .flex_none()
                        .child(SharedString::from(format!("{count} windows"))),
                )
        });
        let rows: Vec<gpui::AnyElement> = rows
            .iter()
            .enumerate()
            .map(|(index, window)| self.row(index, window, cx))
            .collect();
        frame.children(header).child(
            div()
                .id("preview-rows")
                .opacity(fade)
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(px(ROW_GAP))
                .children(rows),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    fn window(id: WindowId, title: &str) -> DockWindow {
        DockWindow {
            id,
            app_key: "code".into(),
            title: title.into(),
            icon: None,
            minimized: id == 3,
            maximized: false,
            focused: id == 1,
            on_monitor: None,
        }
    }

    #[test]
    fn tiles_share_one_thumbnail_height_and_keep_their_titles_and_bands() {
        // Two windows in a row: thumbnails 100 high, bands of 6, titles of 24, a gap of 10.
        let tiles = tile_layout(Layout::Row, &[2., 1.], 100., 6., 10., (1_000., 1_000.));
        assert_eq!(tiles.thumb, 100.);
        assert_eq!(tiles.cells, [(0., 0., 212., 136.), (222., 0., 112., 136.)]);
        assert_eq!(tiles.size, (334., 136.));
    }

    #[test]
    fn tiles_shrink_their_thumbnails_only_to_fit_the_room() {
        // 300 of thumbnails and 34 of bands and gap in 184: the thumbnails take 150, halved.
        let tiles = tile_layout(Layout::Row, &[2., 1.], 100., 6., 10., (184., 1_000.));
        assert_eq!(tiles.thumb, 50.);
        assert_eq!(tiles.size, (184., 86.));
        // A column above a bottom Dock: two tiles of 136 and a gap in 182 of room.
        let tiles = tile_layout(Layout::Column, &[1., 1.], 100., 6., 10., (1_000., 182.));
        assert_eq!(tiles.thumb, 50.);
        assert_eq!(tiles.size.1, 182.);
    }

    #[test]
    fn a_column_centres_its_narrower_tiles() {
        let tiles = tile_layout(Layout::Column, &[2., 1.], 100., 0., 10., (1_000., 1_000.));
        assert_eq!(tiles.cells, [(0., 0., 200., 124.), (50., 134., 100., 124.)]);
        assert_eq!(tiles.size, (200., 258.));
    }

    #[test]
    fn a_grid_fills_rows_of_a_square_shape() {
        assert_eq!(Layout::Grid.shape(5), (3, 2));
        assert_eq!(Layout::Grid.shape(4), (2, 2));
        assert_eq!(Layout::Row.shape(3), (3, 1));
        assert_eq!(Layout::Column.shape(3), (1, 3));
        let tiles = tile_layout(Layout::Grid, &[1., 2., 1.], 100., 0., 0., (1_000., 1_000.));
        assert_eq!(tiles.cells[2], (0., 124., 100., 124.));
        assert_eq!(tiles.size, (300., 248.));
        assert_eq!(Layout::parse("grid"), Layout::Grid);
        assert_eq!(Layout::parse("bogus"), Layout::List);
        assert_eq!(Layout::parse("list"), Layout::List);
    }

    #[test]
    fn the_list_shows_thumbnails_when_asked_and_tiles_always_do_once_resolved() {
        use Presentation::*;
        assert_eq!(Presentation::of(Layout::List, false, false), List);
        assert_eq!(Presentation::of(Layout::List, true, true), Mini);
        assert_eq!(
            Presentation::of(Layout::Grid, false, true),
            Tiles(Layout::Grid)
        );
        assert_eq!(
            Presentation::of(Layout::Row, true, true),
            Tiles(Layout::Row)
        );
        // The core did not resolve the windows: the list, without thumbnails.
        assert_eq!(Presentation::of(Layout::Column, false, false), List);
        assert_eq!(Presentation::of(Layout::List, true, false), List);
        // Only a layout of tiles or the option asks the core for the windows.
        assert!(!Presentation::live(Layout::List, false));
        assert!(Presentation::live(Layout::List, true));
        assert!(Presentation::live(Layout::Grid, false));
    }

    #[test]
    fn a_thumbnail_fits_its_box_centred() {
        // The small box of a row: a wide window across, a tall one up and down.
        assert_eq!(fit((0., 0., 64., 38.), 2.), (0., 3., 64., 32.));
        assert_eq!(fit((10., 0., 64., 38.), 1.), (23., 0., 38., 38.));
        assert_eq!(fit((0., 0., 0., 38.), 1.), (0., 0., 0., 38.));
        assert_eq!(aspect_of(rect(0, 0, 1_600, 900)), Some(16. / 9.));
        assert_eq!(aspect_of(rect(0, 0, 100, 1_000)), Some(0.4));
        assert_eq!(aspect_of(rect(0, 0, 0, 900)), None);
    }

    #[test]
    fn the_previews_open_away_from_the_surface_edge_and_stay_on_screen() {
        let screen = rect(0, 0, 1_920, 1_080);
        let size = (300, 200);
        // Bottom Dock: above the icon, centred on it.
        assert_eq!(
            origin(Edge::Bottom, 960, 1_000, size, 8, screen),
            (810, 792)
        );
        assert_eq!(origin(Edge::Top, 960, 44, size, 8, screen), (810, 52));
        // Lateral Dock: beside the icon, centred on it down the screen.
        assert_eq!(origin(Edge::Left, 540, 70, size, 8, screen), (78, 440));
        assert_eq!(
            origin(Edge::Right, 540, 1_850, size, 8, screen),
            (1_542, 440)
        );
        // An icon near a corner keeps the popup on screen.
        assert_eq!(origin(Edge::Left, 20, 70, size, 8, screen), (78, 0));
        assert_eq!(
            origin(Edge::Bottom, 1_900, 1_000, size, 8, screen),
            (1_620, 792)
        );
    }

    #[test]
    fn the_list_names_the_application_above_several_windows_only() {
        let look = Previews::default();
        // One window: one row in the padding (12) and the border (1).
        assert_eq!(list_size(1, LIST_WIDTH, ROW, &look, (2., 2.)), (326., 62.));
        // Three: the application's line, three rows and two gaps.
        assert_eq!(
            list_size(3, LIST_WIDTH, ROW, &look, (2., 2.)),
            (326., 26. + 24. + 108. + 4.)
        );
        // With thumbnails, wider and taller rows.
        assert_eq!(
            list_size(1, MINI_WIDTH, MINI_ROW, &look, (2., 2.)),
            (366., 74.)
        );
        // Sides that differ: the width takes left plus right, the height top plus bottom.
        assert_eq!(
            list_size(1, LIST_WIDTH, ROW, &look, (3., 5.)),
            (
                LIST_WIDTH + 2. * look.inset + 3.,
                ROW + 2. * look.inset + 5.
            )
        );
        assert_eq!(
            list_size(0, LIST_WIDTH, ROW, &look, (0., 0.)),
            list_size(1, LIST_WIDTH, ROW, &look, (0., 0.))
        );
    }

    #[test]
    fn the_popup_opens_over_its_icon_in_logical_pixels_within_the_room() {
        let screen = rect(0, 0, 3_840, 2_160);
        let anchor = Anchor {
            along: 1_920,
            icon_edge: 2_000,
            edge: Edge::Bottom,
        };
        // At 200 %: 326 × 62 logical is 652 × 124 physical, 16 physical above the icon.
        let (bounds, trigger) = place(anchor, (326., 62.), 8., screen, 2.);
        assert_eq!(
            bounds,
            Bounds::new(point(px(797.), px(930.)), size(px(326.), px(62.)))
        );
        assert_eq!(trigger, point(px(960.), px(1_000.)));
        assert_eq!(room(anchor, 8., screen, 2.), (3_840, 1_984));
        // An icon near the top of the screen: the list stops at its edge, and scrolls.
        let low = Anchor {
            icon_edge: 116,
            ..anchor
        };
        let (bounds, _) = place(low, (326., 400.), 8., screen, 2.);
        assert_eq!(bounds.size.height, px(50.));
        assert_eq!(bounds.origin.y, px(0.));
        // A lateral Dock: beside the icon, the entry starting from it, the room across the screen.
        let side = Anchor {
            along: 1_000,
            icon_edge: 140,
            edge: Edge::Left,
        };
        let (bounds, trigger) = place(side, (326., 62.), 8., screen, 2.);
        assert_eq!(bounds.origin, point(px(78.), px(469.)));
        assert_eq!(trigger, point(px(70.), px(500.)));
        assert_eq!(room(side, 8., screen, 2.), (3_684, 2_160));
    }

    /// The capture is asked for each thumbnail at the size of its box on the screen, fitted
    /// to the window's ratio and cropped to its visible frame; a list without thumbnails, or a
    /// window the core did not resolve, asks for none.
    #[test]
    fn the_capture_is_asked_for_each_thumbnail_at_the_size_of_its_box() {
        let look = Previews::default();
        let frame = rect(7, 0, 807, 600);
        let row = |id: WindowId, source: Option<Source>| Listed {
            id,
            title: String::new(),
            minimized: false,
            focused: false,
            source,
        };
        let wide = Source {
            hwnd: 0x10,
            frame: Some(frame),
            aspect: 2.,
        };
        let tall = Source {
            hwnd: 0x20,
            frame: None,
            aspect: 0.5,
        };
        let content = |presentation| Content {
            surface: "dock-test".into(),
            title: String::new(),
            icon: None,
            rows: vec![row(1, Some(wide)), row(2, None), row(3, Some(tall))],
            anchor: Anchor {
                along: 0,
                icon_edge: 0,
                edge: Edge::Bottom,
            },
            presentation,
            look,
        };
        assert!(thumbnails(&content(Presentation::List), None, 2.).is_empty());
        // A small thumbnail fits the box of its row, at the screen's scale.
        let mini = thumbnails(&content(Presentation::Mini), None, 2.);
        assert_eq!(
            mini.iter().map(|wanted| wanted.source).collect::<Vec<_>>(),
            [0x10, 0x20]
        );
        assert_eq!(mini[0].size, (128, 64));
        assert_eq!(mini[0].crop, Some(frame));
        assert_eq!(mini[1].size, (38, 76));
        assert_eq!(mini[1].crop, None);
        // A tile's thumbnail is as wide as its tile less the band, and as high as the tiles'.
        let tiles = tile_layout(
            Layout::Row,
            &[2., 16. / 9., 0.5],
            look.height,
            look.band,
            look.gap,
            (4_000., 4_000.),
        );
        let wanted = thumbnails(&content(Presentation::Tiles(Layout::Row)), Some(&tiles), 1.);
        assert_eq!(wanted[0].size, (400, 200));
        assert_eq!(wanted[1].size, (100, 200));
    }

    #[test]
    fn the_previews_take_the_windows_asked_in_their_order_with_their_states() {
        observe(
            "dock-test",
            &[
                window(1, "main.rs"),
                window(2, "Notes"),
                window(3, "settings.json"),
            ],
        );
        let rows = listed("dock-test", &[3, 9, 1]);
        assert_eq!(
            rows,
            [
                Listed {
                    id: 3,
                    title: "settings.json".into(),
                    minimized: true,
                    focused: false,
                    source: None,
                },
                Listed {
                    id: 1,
                    title: "main.rs".into(),
                    minimized: false,
                    focused: true,
                    source: None,
                },
            ]
        );
        assert!(listed("bar-test", &[1]).is_empty());
        // Without a resolver the core cannot answer: no thumbnails, the list stands.
        let mut rows = rows;
        assert!(!resolve_sources("dock-test", &mut rows));
        assert!(rows.iter().all(|row| row.source.is_none()));
    }

    #[test]
    fn resolver_refuses_incomplete_endpoints_without_connecting() {
        assert_eq!(resolve(&Resolver::default(), &[1]), None);
        let resolver = Resolver {
            port: 1,
            token: "t".into(),
            surface: "dock".into(),
        };
        assert_eq!(resolve(&resolver, &[]), None);
    }
    /// The frames the previews' view drew, for the measure below.
    pub(super) static RENDERS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    /// The window whose thumbnail the previews show: one flat colour.
    struct Subject;

    impl Render for Subject {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().bg(gpui::rgb(0xff8000))
        }
    }

    /// A window that moves when asked: a bar that crosses it, one step per frame drawn.
    struct Mover {
        step: u32,
    }

    impl Render for Mover {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().bg(gpui::rgb(0x203040)).child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px((self.step * 7 % 600) as f32))
                    .w(px(40.))
                    .bg(gpui::rgb(0xffffff)),
            )
        }
    }

    /// The processor time this process used so far, milliseconds.
    fn processor_ms() -> f64 {
        use windows::Win32::Foundation::FILETIME;
        use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
        let (mut made, mut left, mut kernel, mut user) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        // SAFETY: a read of this process's own times into locals.
        let _ = unsafe {
            GetProcessTimes(
                GetCurrentProcess(),
                &mut made,
                &mut left,
                &mut kernel,
                &mut user,
            )
        };
        let ticks =
            |time: FILETIME| ((time.dwHighDateTime as u64) << 32) | time.dwLowDateTime as u64;
        (ticks(kernel) + ticks(user)) as f64 / 10_000.
    }

    /// Shows `window` at `origin` on the first screen, at `extent`, without the focus.
    fn show_at(window: &Window, origin: (i32, i32), extent: (f32, f32)) {
        use windows::Win32::UI::WindowsAndMessaging::{
            GWL_EXSTYLE, GetWindowLongPtrW, HWND_TOPMOST, SWP_NOACTIVATE, SWP_SHOWWINDOW,
            SetWindowLongPtrW, SetWindowPos, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        };
        let Some(hwnd) = crate::native::hwnd_of(window) else {
            return;
        };
        let scale = window.scale_factor();
        // SAFETY: a window of this process, on its own thread: styles and position only.
        unsafe {
            let hwnd = HWND(hwnd as *mut _);
            let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let style = (style & !(WS_EX_APPWINDOW.0 as isize))
                | WS_EX_TOOLWINDOW.0 as isize
                | WS_EX_NOACTIVATE.0 as isize;
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style);
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                origin.0,
                origin.1,
                (extent.0 * scale).round() as i32,
                (extent.1 * scale).round() as i32,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }

    /// The cost of the two ways: the previews of one window, as tiles, with DWM's own
    /// thumbnail over the window then with the thumbnail GPUI paints, the window still then
    /// moving. Per phase: when it ran, the processor time of this process, the frames the
    /// previews drew and the pictures the capture delivered. A sampler outside reads the GPU of
    /// DWM and of this process over the same seconds, and the ratio is what counts.
    ///
    /// The two windows are really shown, at the top left of the first screen, for about eighty
    /// seconds, without the focus: `LOOF_PREVIEW_BENCH_OUT=<folder>`.
    #[test]
    #[ignore = "shows two windows on the first screen for eighty seconds; ask the owner first"]
    fn the_cost_of_the_thumbnails_dwm_draws_against_those_gpui_paints() {
        use gpui::{
            AppContext, Application, WindowBackgroundAppearance, WindowBounds, WindowKind,
            WindowOptions,
        };
        use std::sync::atomic::Ordering;
        const SUBJECT: (f32, f32) = (640., 400.);
        const VIEWER: (f32, f32) = (420., 320.);
        const SETTLE: Duration = Duration::from_millis(1_500);
        const MEASURE: Duration = Duration::from_secs(8);
        let out = std::path::PathBuf::from(
            std::env::var_os("LOOF_PREVIEW_BENCH_OUT")
                .expect("LOOF_PREVIEW_BENCH_OUT names a folder"),
        );
        std::fs::create_dir_all(&out).expect("output folder");
        let lines: Rc<RefCell<Vec<String>>> = Rc::default();
        let written = lines.clone();
        Application::new().run(move |cx| {
            std::mem::forget(crate::presentation::register().expect("presentation"));
            let options = |extent: (f32, f32)| WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.), px(0.)),
                    size(px(extent.0), px(extent.1)),
                ))),
                titlebar: None,
                focus: false,
                show: false,
                kind: WindowKind::PopUp,
                is_movable: false,
                is_resizable: false,
                window_background: WindowBackgroundAppearance::Opaque,
                ..Default::default()
            };
            let subject = cx
                .open_window(options(SUBJECT), |_, cx| cx.new(|_| Mover { step: 0 }))
                .expect("subject");
            let (subject_hwnd, scale) = subject
                .update(cx, |_, window, _| {
                    (
                        crate::native::hwnd_of(window).expect("hwnd") as isize,
                        window.scale_factor(),
                    )
                })
                .expect("subject");
            let look = Previews::default();
            let aspect = SUBJECT.0 / SUBJECT.1;
            let tiles = tile_layout(
                Layout::Row,
                &[aspect],
                look.height,
                look.band,
                look.gap,
                (
                    VIEWER.0 - 2. * look.inset - 4.,
                    VIEWER.1 - 2. * look.inset - 4.,
                ),
            );
            let content = Content {
                surface: "dock-test".into(),
                title: "Subject".into(),
                icon: None,
                rows: vec![Listed {
                    id: 1,
                    title: "A window".into(),
                    minimized: false,
                    focused: false,
                    source: Some(Source {
                        hwnd: subject_hwnd,
                        frame: None,
                        aspect,
                    }),
                }],
                anchor: Anchor {
                    along: 0,
                    icon_edge: 0,
                    edge: Edge::Bottom,
                },
                presentation: Presentation::Tiles(Layout::Row),
                look,
            };
            const POPUP: u64 = 762;
            crate::popup::stage_at_rest(POPUP);
            let viewer = cx
                .open_window(options(VIEWER), |_, cx| {
                    cx.new(|cx| List {
                        id: POPUP,
                        captured: None,
                        content,
                        tiles: Some(tiles),
                        scale,
                        thumbs: Rc::new(RefCell::new(Thumbs::default())),
                        nav: nav::Nav::default(),
                        focus: cx.focus_handle(),
                        claimed: true,
                        glide: None,
                    })
                })
                .expect("viewer");
            cx.spawn(async move |cx| {
                let wait = async |cx: &mut gpui::AsyncApp, time: Duration| {
                    cx.background_executor().timer(time).await;
                };
                let _ = subject.update(cx, |_, window, _| show_at(window, (40, 40), SUBJECT));
                let _ = viewer.update(cx, |_, window, _| {
                    show_at(window, (40 + (SUBJECT.0 * scale) as i32 + 20, 40), VIEWER)
                });
                wait(cx, Duration::from_millis(600)).await;
                let now = || {
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |time| time.as_millis())
                };
                written
                    .borrow_mut()
                    .push("way,subject,start_ms,end_ms,processor_ms,frames,pictures".into());
                // Each way before and after the other, so that a drift of the computer is shared.
                let phases = [
                    (false, false),
                    (true, false),
                    (true, true),
                    (false, true),
                    (false, true),
                    (true, true),
                    (true, false),
                    (false, false),
                ];
                for (painted, moving) in phases {
                    let _ = viewer.update(cx, |list, _, cx| {
                        list.thumbs.borrow_mut().clear();
                        let captured = painted
                            .then(|| capture(&list.content, list.tiles.as_ref(), list.scale))
                            .flatten();
                        assert_eq!(captured.is_some(), painted, "the capture is had here");
                        list.set_captured(captured);
                        cx.notify();
                    });
                    let run = async |cx: &mut gpui::AsyncApp, time: Duration| {
                        let until = Instant::now() + time;
                        while Instant::now() < until {
                            if moving {
                                let _ = subject.update(cx, |mover, _, cx| {
                                    mover.step += 1;
                                    cx.notify();
                                });
                            }
                            // What the previews' own task does at a real opening.
                            if painted && crate::thumbnail_source::take_fresh() {
                                let _ = viewer.update(cx, |_, _, cx| cx.notify());
                            }
                            cx.background_executor()
                                .timer(Duration::from_millis(8))
                                .await;
                        }
                    };
                    run(cx, SETTLE).await;
                    let (start, processor, frames, pictures) = (
                        now(),
                        processor_ms(),
                        RENDERS.load(Ordering::Relaxed),
                        crate::thumbnail_source::stats().delivered,
                    );
                    run(cx, MEASURE).await;
                    written.borrow_mut().push(format!(
                        "{},{},{start},{},{:.1},{},{}",
                        if painted { "gpui" } else { "dwm" },
                        if moving { "moving" } else { "still" },
                        now(),
                        processor_ms() - processor,
                        RENDERS.load(Ordering::Relaxed) - frames,
                        crate::thumbnail_source::stats()
                            .delivered
                            .saturating_sub(pictures),
                    ));
                }
                let _ = viewer.update(cx, |list, _, _| list.set_captured(None));
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });
        let text = lines.borrow().join("\n") + "\n";
        eprintln!("{text}");
        std::fs::write(out.join("phases.csv"), &text).expect("phases.csv");
        assert_eq!(lines.borrow().len(), 9, "the eight phases ran");
    }

    /// In the previews as they are built, a tile's thumbnail is in the frame GPUI draws, the
    /// one the content bridge hands to the glass, at the size of its box; DWM draws nothing over
    /// the window.
    #[test]
    #[ignore = "opens two GPUI windows outside every screen and a cloaked host; one per process"]
    fn the_thumbnail_of_a_tile_is_in_the_frame_handed_to_the_glass() {
        use gpui::{
            AppContext, Application, WindowBackgroundAppearance, WindowBounds, WindowKind,
            WindowOptions,
        };
        const WINDOW: (f32, f32) = (420., 320.);
        type Report = Option<(u32, f32, u64, bool)>;
        let report: Rc<RefCell<Report>> = Rc::default();
        let seen = report.clone();
        Application::new().run(move |cx| {
            std::mem::forget(crate::presentation::register().expect("presentation"));
            let options = || WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.), px(0.)),
                    size(px(WINDOW.0), px(WINDOW.1)),
                ))),
                titlebar: None,
                focus: false,
                show: false,
                kind: WindowKind::PopUp,
                is_movable: false,
                is_resizable: false,
                window_background: WindowBackgroundAppearance::Transparent,
                ..Default::default()
            };
            let subject = cx
                .open_window(options(), |_, cx| cx.new(|_| Subject))
                .expect("subject");
            let (subject_hwnd, scale) = subject
                .update(cx, |_, window, _| {
                    (
                        crate::native::hwnd_of(window).expect("hwnd") as isize,
                        window.scale_factor(),
                    )
                })
                .expect("subject");
            let look = Previews::default();
            let aspect = WINDOW.0 / WINDOW.1;
            let tiles = tile_layout(
                Layout::Row,
                &[aspect],
                look.height,
                look.band,
                look.gap,
                (
                    WINDOW.0 - 2. * look.inset - 4.,
                    WINDOW.1 - 2. * look.inset - 4.,
                ),
            );
            let expected = tiles.thumb * aspect * tiles.thumb * scale * scale;
            let content = Content {
                surface: "dock-test".into(),
                title: "Subject".into(),
                icon: None,
                rows: vec![Listed {
                    id: 1,
                    title: "A window".into(),
                    minimized: false,
                    focused: false,
                    source: Some(Source {
                        hwnd: subject_hwnd,
                        frame: None,
                        aspect,
                    }),
                }],
                anchor: Anchor {
                    along: 0,
                    icon_edge: 0,
                    edge: Edge::Bottom,
                },
                presentation: Presentation::Tiles(Layout::Row),
                look,
            };
            let viewer = cx
                .open_window(options(), |_, cx| {
                    cx.new(|cx| List {
                        id: 0,
                        captured: None,
                        content,
                        tiles: Some(tiles),
                        scale,
                        thumbs: Rc::new(RefCell::new(Thumbs::default())),
                        nav: nav::Nav::default(),
                        focus: cx.focus_handle(),
                        claimed: true,
                        glide: None,
                    })
                })
                .expect("viewer");
            cx.spawn(async move |cx| {
                let wait = async |cx: &mut gpui::AsyncApp, ms: u64| {
                    cx.background_executor()
                        .timer(Duration::from_millis(ms))
                        .await;
                };
                for _ in 0..2 {
                    for handle in [subject.into(), gpui::AnyWindowHandle::from(viewer)] {
                        let _ = cx.update_window(handle, |_, window, _| {
                            crate::module_flyout::capture::park(window, WINDOW)
                        });
                    }
                    wait(cx, 300).await;
                }
                let hwnd = viewer
                    .update(cx, |_, window, _| {
                        crate::native::hwnd_of(window).expect("hwnd") as isize
                    })
                    .expect("viewer");
                // The capture starts once the renderer has a device, as at a real opening.
                let captured = viewer
                    .update(cx, |list, _, cx| {
                        let captured = capture(&list.content, list.tiles.as_ref(), list.scale);
                        list.set_captured(captured);
                        cx.notify();
                        captured.is_some()
                    })
                    .expect("viewer");
                crate::content_bridge::register(
                    hwnd,
                    loof_shell_native::material_surface::ContentSink::new(|_| {}),
                );
                for _ in 0..8 {
                    let _ = subject.update(cx, |_, window, _| window.refresh());
                    let _ = viewer.update(cx, |_, window, _| window.refresh());
                    wait(cx, 120).await;
                }
                let (_, _, pixels) = crate::host_texture::frame(hwnd);
                let orange = pixels
                    .chunks_exact(4)
                    .filter(|pixel| pixel[2] > 240 && pixel[1].abs_diff(128) < 12 && pixel[0] < 12)
                    .count() as u32;
                let copied = crate::content_bridge::stats(hwnd).copied;
                let native = viewer
                    .update(cx, |list, _, _| !list.thumbs.borrow().registered.is_empty())
                    .expect("viewer");
                crate::content_bridge::unregister(hwnd);
                *seen.borrow_mut() = Some((orange, expected, copied, captured && !native));
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });
        let (orange, expected, copied, captured) =
            report.borrow().expect("the scenario did not finish");
        eprintln!(
            "[previews] thumbnail pixels in the frame: {orange}, box: {expected:.0}; frames handed to the glass: {copied}"
        );
        assert!(captured, "the thumbnails are captured, none is DWM's own");
        assert!(copied >= 1, "the frame goes to the glass");
        // The box less its rounded corners, and no more than the box.
        assert!(
            orange as f32 > 0.9 * expected && orange as f32 <= 1.02 * expected,
            "{orange} thumbnail pixels for a box of {expected:.0}"
        );
    }
}
