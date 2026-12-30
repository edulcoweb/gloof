//! Groups on the Dock: the tile of a group, its Flyout and its menus.
//!
//! A group is one item of the Dock like any other (layout, wave, drag, persisted order). Its tile
//! wraps the icons of the first applications it holds in a rounded container; a click opens a
//! Flyout above the tile with all of them. An application of a group that runs is highlighted
//! there, and is listed nowhere else in the Dock (the merge is in `surface.rs`).

use std::rc::Rc;
use std::sync::{Arc, mpsc::Sender};

use gpui::{
    AnyView, App, Bounds, Context, DispatchPhase, FocusHandle, FontWeight, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString, Window,
    canvas, div, img, prelude::*, px,
};
use loof_style::Rgba;

use crate::args::Edge;
use crate::core_link::Command;
use crate::dock::{DRAG_THRESHOLD, Dock, Entry, EntryKind, GroupPinned, click_commands, lerp};
use crate::dock_theme::{self, Theme};
use crate::dock_unpin::{DockAction, Spot};
use crate::popup::nav::{Key, Nav, Press};
use crate::popup::{Anchor, MenuEntry};
use crate::popup_theme::Theme as PopupTheme;

/// Prefix of the `app_key` of a group.
pub const GROUP_PREFIX: &str = "group:";

/// Icons a group tile shows at most; the others are in the Flyout.
pub const TILE_MAX: usize = 4;

/// Tile columns: the icons wrap in a 2 x 2 grid.
const TILE_COLUMNS: usize = 2;

/// Is `key` the key of a group?
pub fn is_group_key(key: &str) -> bool {
    key.starts_with(GROUP_PREFIX)
}

/// One icon of a group tile.
#[derive(Clone, Debug, PartialEq)]
pub struct TileSlot {
    pub key: String,
    /// Icon URL of the core's cache, if the icon is already extracted.
    pub icon: Option<String>,
    /// The contrast chosen for the application's icon.
    pub contrast: loof_ipc::dock::IconContrast,
    /// Initial shown in place of a missing icon (an application).
    pub letter: char,
    /// A file or a folder shows its glyph in place of a missing icon.
    pub kind: EntryKind,
    /// The application has a window: highlighted.
    pub running: bool,
    /// A pinned application with no window: its cell fades when the Theme says so.
    pub idle: bool,
    /// One of its windows has the focus: highlighted more.
    pub focused: bool,
}

/// The icons a group tile shows: the first [`TILE_MAX`] applications of the group, in its order.
/// A running application beyond them is only highlighted in the Flyout.
pub fn tile_slots(group: &Entry) -> Vec<TileSlot> {
    group.items.iter().take(TILE_MAX).map(slot_of).collect()
}

/// The icon an application shows in a tile cell.
pub fn slot_of(item: &Entry) -> TileSlot {
    TileSlot {
        key: item.key.clone(),
        icon: item.icon.clone(),
        contrast: item.contrast,
        letter: item
            .label
            .trim()
            .chars()
            .next()
            .unwrap_or('?')
            .to_uppercase()
            .next()
            .unwrap_or('?'),
        kind: item.kind,
        running: !item.windows.is_empty(),
        idle: item.is_application() && item.pinned && item.windows.is_empty(),
        focused: item.focused.is_some(),
    }
}

/// What a tile cell shows when its icon is missing, `side` px wide: the glyph of a file or a
/// folder, otherwise the initial of the application.
pub fn slot_face(theme: &Theme, slot: &TileSlot, side: f32) -> gpui::AnyElement {
    match crate::dock_folder::glyph(slot.kind, side, theme.letter) {
        Some(glyph) => glyph.into_any_element(),
        None => div()
            .text_size(px(side * 0.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(dock_theme::color(theme.letter))
            .child(slot.letter.to_string())
            .into_any_element(),
    }
}

/// Geometry of the container of a tile, from the icon size of the Dock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileGrid {
    /// Space between the container edge and the cells.
    pub pad: f32,
    pub gap: f32,
    /// Side of a cell (its highlight).
    pub cell: f32,
    /// Space between a cell and the icon in it.
    pub inset: f32,
}

impl TileGrid {
    pub fn new(icon: f32) -> Self {
        let pad = icon * 0.1;
        let gap = icon * 0.06;
        let cell = (icon - 2. * pad - gap) / TILE_COLUMNS as f32;
        Self {
            pad,
            gap,
            cell,
            inset: cell * 0.08,
        }
    }

    /// Side of an icon in a cell.
    pub fn image(&self) -> f32 {
        self.cell - 2. * self.inset
    }

    /// Centre of the cell `index` of a tile holding `count` icons, from the centre of the tile
    /// (y down). Rows are centred, so a lone icon of the last row sits in the middle.
    pub fn center(&self, index: usize, count: usize) -> (f32, f32) {
        let count = count.clamp(1, TILE_MAX);
        let index = index.min(count - 1);
        let rows = count.div_ceil(TILE_COLUMNS);
        let row = index / TILE_COLUMNS;
        let in_row = (count - row * TILE_COLUMNS).min(TILE_COLUMNS);
        let step = self.cell + self.gap;
        (
            ((index % TILE_COLUMNS) as f32 - (in_row as f32 - 1.) / 2.) * step,
            (row as f32 - (rows as f32 - 1.) / 2.) * step,
        )
    }
}

/// Icons a tile of `target` holds before the grouping gesture adds one: the application itself,
/// or what the group shows.
pub fn held_count(target: &Entry) -> usize {
    if target.is_group() {
        target.items.len().clamp(1, TILE_MAX)
    } else {
        1
    }
}

/// Where the icon dragged onto `target` lands: the centre of the free cell from the centre of the
/// tile (y down) and the side of the icon there. A full tile has no free cell, the icon is taken
/// in at its centre.
pub fn free_cell(target: &Entry, grid: &TileGrid) -> ((f32, f32), f32) {
    let held = held_count(target);
    if held >= TILE_MAX {
        ((0., 0.), grid.image() * 0.6)
    } else {
        (grid.center(held, held + 1), grid.image())
    }
}

/// A point `(x, y)` of a tile (from its centre, y down, as drawn on a bottom Dock) in the axes of
/// a pose on a Dock at `edge`: along the edge, and toward it.
pub fn cell_axes(edge: Edge, (x, y): (f32, f32)) -> (f32, f32) {
    match edge {
        Edge::Bottom => (x, y),
        Edge::Top => (x, -y),
        Edge::Left => (y, -x),
        Edge::Right => (y, x),
    }
}

/// An icon of the tile drawn by [`joining`].
pub struct JoinCell {
    pub slot: TileSlot,
    pub image: Option<Arc<gpui::Image>>,
}

/// The target of the grouping gesture while the dragged icon joins it, `icon` px wide. With
/// `from_icon` the target is a plain application: its icon (the first cell) shrinks to a cell while
/// a container grows around it. Otherwise it is a group and its container already stands: it grows
/// to receive the dragged icon. In both cases a free cell opens beside the icons. `progress` goes
/// from 0 (at rest) to 1 (ready to receive the icon); `grow` scales the container with its cells.
pub fn joining(
    theme: &Theme,
    cells: &[JoinCell],
    from_icon: bool,
    progress: f32,
    grow: f32,
) -> gpui::Div {
    let grid = TileGrid::new(theme.icon);
    let (icon, p) = (theme.icon, progress.clamp(0., 1.));
    let held = cells.len().clamp(1, TILE_MAX);
    let extra = held < TILE_MAX;
    let half = icon / 2.;
    let side = icon * grow * if from_icon { lerp(0.7, 1., p) } else { 1. };
    let fill = container_fill(theme);
    let fill = Rgba {
        a: fill.a * if from_icon { p } else { 1. },
        ..fill
    };
    let mut root = div().relative().flex_none().size(px(icon)).child(
        div()
            .absolute()
            .left(px(half - side / 2.))
            .top(px(half - side / 2.))
            .size(px(side))
            .rounded(px(theme.radius * side / icon))
            .bg(dock_theme::color(fill)),
    );
    for (index, cell) in cells.iter().take(TILE_MAX).enumerate() {
        let at = grid.center(index, held);
        let to = if extra {
            grid.center(index, held + 1)
        } else {
            at
        };
        let (x, y) = (lerp(at.0, to.0, p) * grow, lerp(at.1, to.1, p) * grow);
        let first = from_icon && index == 0;
        let (cell_side, image_side) = if first {
            (
                lerp(icon, grid.cell * grow, p),
                lerp(icon, grid.image() * grow, p),
            )
        } else {
            (grid.cell * grow, grid.image() * grow)
        };
        let highlight = running_fill(theme, cell.slot.focused);
        let highlight = Rgba {
            a: highlight.a * if first { p } else { 1. },
            ..highlight
        };
        root = root.child(
            div()
                .absolute()
                .left(px(half + x - cell_side / 2.))
                .top(px(half + y - cell_side / 2.))
                .size(px(cell_side))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(cell_side * 0.25))
                .when(cell.slot.running, |cell| {
                    cell.bg(dock_theme::color(highlight))
                })
                .when(cell.slot.idle && theme.icon_idle_opacity < 1., |cell| {
                    cell.opacity(theme.icon_idle_opacity)
                })
                .child(match &cell.image {
                    Some(image) => img(image.clone()).size(px(image_side)).into_any_element(),
                    None => slot_face(theme, &cell.slot, image_side),
                }),
        );
    }
    if extra {
        let (x, y) = grid.center(held, held + 1);
        let free = grid.cell * grow;
        root = root.child(
            div()
                .absolute()
                .left(px(half + x * grow - free / 2.))
                .top(px(half + y * grow - free / 2.))
                .size(px(free))
                .rounded(px(free * 0.25))
                .bg(dock_theme::color(Rgba {
                    a: container_fill(theme).a * p,
                    ..theme.text
                })),
        );
    }
    root
}

/// An icon of a tile at its exact size, at rest and enlarged for the wave.
pub struct Mini {
    pub rest: Arc<gpui::Image>,
    pub lifted: Arc<gpui::Image>,
}

/// Fill of the container of a tile (and of the Flyout caption): the text of the Dock, faded.
fn container_fill(theme: &Theme) -> Rgba {
    Rgba {
        a: 0.14,
        ..theme.text
    }
}

/// Highlight behind the icon of a running application of a group, on a tile.
fn running_fill(theme: &Theme, focused: bool) -> Rgba {
    if focused {
        Rgba {
            a: 0.5,
            ..theme.focus.color
        }
    } else {
        Rgba {
            a: 0.24,
            ..theme.text
        }
    }
}

/// The tile of a group: its icons wrapped in a rounded container, `icon` px wide. `images` follow
/// `slots`; a slot without image shows its initial.
pub fn tile(
    theme: &Theme,
    slots: &[TileSlot],
    images: &[Option<Rc<Mini>>],
    lifted: bool,
) -> gpui::Div {
    let grid = TileGrid::new(theme.icon);
    let rows = slots.chunks(TILE_COLUMNS).enumerate().map(|(row, chunk)| {
        div()
            .flex()
            .flex_row()
            .justify_center()
            .gap(px(grid.gap))
            .children(chunk.iter().enumerate().map(|(column, slot)| {
                let image = images.get(row * TILE_COLUMNS + column).cloned().flatten();
                div()
                    .size(px(grid.cell))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(grid.cell * 0.25))
                    .when(slot.running, |cell| {
                        cell.bg(dock_theme::color(running_fill(theme, slot.focused)))
                    })
                    .when(slot.idle && theme.icon_idle_opacity < 1., |cell| {
                        cell.opacity(theme.icon_idle_opacity)
                    })
                    .child(match image {
                        Some(mini) => img(if lifted {
                            mini.lifted.clone()
                        } else {
                            mini.rest.clone()
                        })
                        .size(px(grid.image()))
                        .into_any_element(),
                        None => slot_face(theme, slot, grid.image()),
                    })
            }))
    });
    div()
        .size(px(theme.icon))
        .flex_none()
        .flex()
        .flex_col()
        .justify_center()
        .gap(px(grid.gap))
        .p(px(grid.pad))
        .rounded(px(theme.radius))
        .bg(dock_theme::color(container_fill(theme)))
        .children(rows)
}

/// Tooltip view of an item: a small bubble with its name.
struct Label(SharedString);

impl Render for Label {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let popup = crate::popup_theme::current();
        let surface = popup.flyout;
        div()
            .px(px(10.))
            .py(px(6.))
            .rounded(px(surface.radius.min(10.)))
            .border_t(px(surface.border_width[0]))
            .border_r(px(surface.border_width[1]))
            .border_b(px(surface.border_width[2]))
            .border_l(px(surface.border_width[3]))
            .border_color(dock_theme::color(surface.border))
            .bg(dock_theme::color(surface.background))
            .text_color(dock_theme::color(popup.text))
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .child(self.0.clone())
    }
}

/// Builder to pass to `.tooltip(…)` of the tile: the name of the group on hover.
pub fn label_tooltip(label: String) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let label = SharedString::from(label);
    move |_, cx| cx.new(|_| Label(label.clone())).into()
}

/// A group offered in the "Add to" entries of the menu of a plain application.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupChoice {
    pub key: String,
    pub label: String,
}

/// Name of a group on screen: its label, or a default when it has none.
pub fn group_name(entry: &Entry) -> &str {
    if entry.label.trim().is_empty() {
        DEFAULT_NAME
    } else {
        &entry.label
    }
}

/// Name of a tile on screen (its tooltip): a group's, or the label of a file or folder.
pub fn tile_name(entry: &Entry) -> &str {
    if entry.is_group() {
        return group_name(entry);
    }
    if entry.label.trim().is_empty() {
        match entry.kind {
            EntryKind::Folder => "Folder",
            EntryKind::File => "File",
            EntryKind::Application => "Application",
        }
    } else {
        &entry.label
    }
}

/// Owner of the popups opened for a group tile: a second click on the tile closes them.
pub fn owner(surface: &str, key: &str) -> String {
    format!("dock-group:{surface}:{key}")
}

/// Menu of a group tile; `manage` is the Settings route behind "Manage applications".
pub fn group_menu(group: &Entry, manage: Option<&str>) -> Vec<MenuEntry> {
    use loof_ipc::dock::method;
    let mut entries = vec![MenuEntry::action(
        "Remove group",
        vec![(
            method::PIN,
            serde_json::json!({ "app_key": group.key, "pinned": false }),
        )],
    )];
    entries.extend(crate::dock::manage_entries(manage));
    entries
}

/// "Add to <group>" entries of the menu of a plain application: `dock.group` onto each group.
pub fn add_to_group_entries(app_key: &str, groups: &[GroupChoice]) -> Vec<MenuEntry> {
    use loof_ipc::dock::method;
    groups
        .iter()
        .map(|group| {
            MenuEntry::action(
                format!("Add to {}", group.label),
                vec![(
                    method::GROUP,
                    serde_json::json!({ "app_key": app_key, "onto": group.key }),
                )],
            )
        })
        .collect()
}

/// "Move out of group" entry of the menu of an application inside a group.
pub fn move_out_entry(app_key: &str) -> MenuEntry {
    MenuEntry::action(
        "Move out of group",
        vec![(
            loof_ipc::dock::method::UNGROUP,
            serde_json::json!({ "app_key": app_key }),
        )],
    )
}

const FLYOUT_PAD: f32 = 14.;
const FLYOUT_GAP: f32 = 6.;
const FLYOUT_CELL_PAD: f32 = 8.;
const FLYOUT_CAPTION: f32 = 24.;
const FLYOUT_MIN_WIDTH: f32 = 140.;
const FLYOUT_MAX_COLUMNS: usize = 6;
/// Border of the popup frame on each side.
const FLYOUT_BORDER: f32 = 1.;

/// Grid of the Flyout of a group and the size of its popup.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlyoutLayout {
    pub columns: usize,
    pub rows: usize,
    pub cell: f32,
    pub width: f32,
    pub height: f32,
}

impl FlyoutLayout {
    /// `count` applications of `icon` px: near-square grid, one row up to four, and a caption line
    /// under it (the name of the group, or of the application under the pointer).
    pub fn new(count: usize, icon: f32) -> Self {
        let count = count.max(1);
        let columns = if count <= 4 {
            count
        } else {
            ((count as f32).sqrt().ceil() as usize).clamp(1, FLYOUT_MAX_COLUMNS)
        };
        let rows = count.div_ceil(columns);
        let cell = icon + 2. * FLYOUT_CELL_PAD;
        let span = |n: usize| n as f32 * cell + n.saturating_sub(1) as f32 * FLYOUT_GAP;
        Self {
            columns,
            rows,
            cell,
            width: (span(columns) + 2. * FLYOUT_PAD + 2. * FLYOUT_BORDER).max(FLYOUT_MIN_WIDTH),
            height: span(rows) + 2. * FLYOUT_PAD + FLYOUT_CAPTION + 2. * FLYOUT_BORDER,
        }
    }

    /// Horizontal centre of the cell `index` in the window of the Flyout. The grid is centred, and
    /// the cells of a row start at its left edge.
    pub fn cell_center_x(&self, index: usize) -> f32 {
        let column = index % self.columns;
        let grid = self.columns as f32 * self.cell + (self.columns - 1) as f32 * FLYOUT_GAP;
        (self.width - grid) / 2. + column as f32 * (self.cell + FLYOUT_GAP) + self.cell / 2.
    }

    /// Vertical centre of the cell `index` in the window of the Flyout: the rows start under its
    /// border and padding.
    pub fn cell_center_y(&self, index: usize) -> f32 {
        let row = index / self.columns;
        FLYOUT_BORDER + FLYOUT_PAD + row as f32 * (self.cell + FLYOUT_GAP) + self.cell / 2.
    }
}

/// An application in the Flyout, with its icon at the size of the Dock icons.
pub struct FlyoutItem {
    pub entry: Entry,
    pub image: Option<Arc<gpui::Image>>,
    /// Opacity of the icon while its application is idle, 1 otherwise: as on the tiles.
    pub fade: f32,
}

/// What the Flyout needs to open the menu of one of its applications, or the Flyout of a folder.
#[derive(Clone)]
pub struct FlyoutMenus {
    /// Owner of the popups of the group: a click on the group tile closes them all.
    pub owner: String,
    /// Where the Flyout sits on screen, to place a menu under the pointer.
    pub bounds: Bounds<Pixels>,
    /// The anchor of the group tile the Flyout opened against.
    pub anchor: Anchor,
    pub screen: Bounds<Pixels>,
    pub allow_pin: bool,
    /// Settings route behind "Manage applications" in these menus.
    pub manage: Option<String>,
    /// What the `Icon` line of these menus needs, for the ground of the Flyout.
    pub(crate) icon_menu: Option<crate::dock::IconMenu>,
}

impl FlyoutMenus {
    /// Anchor of the Flyout of a folder opened from the icon centred at `x`, in window
    /// coordinates: against the edge of the group Flyout that faces away from the Dock tile, so the
    /// group stays in view under the folder.
    pub fn folder_anchor(&self, x: f32, y: f32) -> Anchor {
        let Bounds { origin, size } = self.bounds;
        // Along the Dock, the folder is centred on the icon; across it, it sits on the far edge.
        let (start, extent, along) = if self.anchor.side.lateral() {
            (origin.x, size.width, origin.y + px(y))
        } else {
            (origin.y, size.height, origin.x + px(x))
        };
        let edge = if start < self.anchor.edge {
            start
        } else {
            start + extent
        };
        Anchor {
            span: (along, along),
            edge,
            ..self.anchor
        }
    }
}

/// What identifies the Flyout of a group.
pub struct FlyoutSpec {
    /// Key of the group (`group:<id>`), what renaming it names.
    pub key: String,
    /// Name of the group, shown when no application is under the pointer.
    pub label: String,
    /// Side of the icons, as on the Dock.
    pub icon: f32,
    pub owner: String,
    /// Pinning is on offer in the menus of the applications.
    pub allow_pin: bool,
    /// Settings route behind "Manage applications" in the menus of the applications.
    pub manage: Option<String>,
    /// What the `Icon` line of the menus of the applications needs, for the ground of the Flyout.
    pub(crate) icon_menu: Option<crate::dock::IconMenu>,
    /// The Dock the tile is on, which an icon dragged out of the Flyout can be dropped onto.
    pub dock: Option<DockLink>,
    /// How far beyond an edge other than the one facing the Dock an icon must be released to be
    /// unpinned; `None` when the gesture is off.
    pub unpin: Option<f32>,
}

/// Opens the Flyout of a group against `anchor`, which sits on top of its tile.
pub fn open_flyout(
    cx: &mut App,
    anchor: Anchor,
    spec: FlyoutSpec,
    items: Vec<FlyoutItem>,
    commands: Sender<Command>,
) {
    let FlyoutSpec {
        key,
        label,
        icon,
        owner,
        allow_pin,
        manage,
        icon_menu,
        dock,
        unpin,
    } = spec;
    let layout = FlyoutLayout::new(items.len(), icon);
    let theme = crate::popup_theme::current();
    let bounds = anchor.place(
        crate::popup::Align::Center,
        gpui::size(px(layout.width), px(layout.height)),
        theme.flyout_anchor_gap,
        theme.flyout_screen_margin,
    );
    let exit = exit_edge(&anchor, bounds);
    let menus = FlyoutMenus {
        owner: owner.clone(),
        bounds,
        anchor,
        screen: anchor.screen,
        allow_pin,
        manage,
        icon_menu,
    };
    crate::popup::open_popup(
        cx,
        owner,
        crate::popup_theme::Kind::Flyout,
        bounds,
        Some(anchor.trigger()),
        move |id, cx| {
            // The Flyout closing in the middle of a drag leaves no mark on the Dock.
            if let Some(link) = dock.clone() {
                cx.on_release(move |_, cx| link.leave(cx)).detach();
            }
            Flyout {
                id,
                key,
                label: SharedString::from(label),
                items,
                layout,
                icon,
                exit,
                dock,
                unpin,
                over_dock: false,
                hovered: None,
                drag: None,
                edit: None,
                focus: cx.focus_handle(),
                claimed: false,
                nav: Nav::default(),
                menus,
                commands,
            }
        },
    );
}

/// Blend of two colours, `t` of the way from `a` to `b`, keeping the alpha of `a`.
fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let lerp = |from: f32, to: f32| from + (to - from) * t;
    Rgba::new(lerp(a.r, b.r), lerp(a.g, b.g), lerp(a.b, b.b), a.a)
}

/// Name the caption of the Flyout shows: the application under the pointer, else the group.
pub fn caption<'a>(group: &'a str, items: &'a [FlyoutItem], hovered: Option<usize>) -> &'a str {
    hovered
        .and_then(|index| items.get(index))
        .map(|item| item.entry.label.as_str())
        .filter(|label| !label.trim().is_empty())
        .unwrap_or(group)
}

/// What the caption reads while an icon is dragged out of the group.
pub const MOVE_OUT_CAPTION: &str = "Release to move out of group";

/// What the caption reads while an icon is dragged far enough away from the Dock to be unpinned.
pub const UNPIN_CAPTION: &str = "Release to unpin";

/// The caption of the Flyout: while an icon is lifted, what releasing it does (beyond the edge
/// that faces the Dock, `exit`) or its name (elsewhere); otherwise [`caption`].
pub fn caption_line<'a>(
    group: &'a str,
    items: &'a [FlyoutItem],
    hovered: Option<usize>,
    drag: Option<&IconDrag>,
    size: (f32, f32),
    exit: Edge,
    unpin: Option<f32>,
) -> &'a str {
    match drag.filter(|drag| drag.lifted) {
        Some(drag) if is_beyond(drag.at, size, exit) => MOVE_OUT_CAPTION,
        Some(drag) if drag.end(size, exit, unpin) == DragEnd::Unpin => UNPIN_CAPTION,
        Some(drag) => caption(group, items, Some(drag.index)),
        None => caption(group, items, hovered),
    }
}

/// The edge of the Flyout that faces the Dock, where an icon dragged out of the group leaves: the
/// Flyout of a Dock on a side of the screen opens beside the tile, and its edge on the Dock's side
/// is that edge; above or below a Dock at the top or the bottom, it is the edge on the side the
/// tile is (a Flyout that did not fit above its tile and opened below it faces the other way).
pub fn exit_edge(anchor: &Anchor, flyout: Bounds<Pixels>) -> Edge {
    if anchor.side.lateral() {
        anchor.side
    } else if flyout.bottom() <= anchor.edge {
        Edge::Bottom
    } else {
        Edge::Top
    }
}

/// Is `at`, in window coordinates, beyond the edge `edge` of a window `size` wide and high? The
/// edge itself is still the window.
pub fn is_beyond(at: (f32, f32), size: (f32, f32), edge: Edge) -> bool {
    match edge {
        Edge::Left => at.0 < 0.,
        Edge::Right => at.0 > size.0,
        Edge::Top => at.1 < 0.,
        Edge::Bottom => at.1 > size.1,
    }
}

/// How far `at` is outside a window `size` wide and high beyond any of its edges but `exit`, in
/// px; 0 inside it or beyond `exit` only.
pub fn beyond_others(at: (f32, f32), size: (f32, f32), exit: Edge) -> f32 {
    [
        (Edge::Left, -at.0),
        (Edge::Right, at.0 - size.0),
        (Edge::Top, -at.1),
        (Edge::Bottom, at.1 - size.1),
    ]
    .into_iter()
    .filter(|(edge, _)| *edge != exit)
    .map(|(_, beyond)| beyond)
    .fold(0., f32::max)
}

/// Distance from `at` to the edge `edge` of a window `size` wide and high, in px.
fn distance_to(at: (f32, f32), size: (f32, f32), edge: Edge) -> f32 {
    match edge {
        Edge::Left => at.0,
        Edge::Right => size.0 - at.0,
        Edge::Top => at.1,
        Edge::Bottom => size.1 - at.1,
    }
}

/// Distance to the exit edge over which the glow of the move out builds up, in px.
const GLOW_RAMP: f32 = 40.;

/// Strength of the glow along the exit edge of the Flyout while an icon is dragged, from 0 (no
/// drag) to 1 (released now, the application leaves the group): faint once the icon is lifted,
/// stronger as the pointer nears the exit edge, full beyond it. The other edges do not count:
/// releasing beyond them cancels.
pub fn move_out_glow(drag: Option<&IconDrag>, size: (f32, f32), exit: Edge) -> f32 {
    let Some(drag) = drag.filter(|drag| drag.lifted) else {
        return 0.;
    };
    if is_beyond(drag.at, size, exit) {
        return 1.;
    }
    let near = 1. - (distance_to(drag.at, size, exit) / GLOW_RAMP).clamp(0., 1.);
    0.25 + 0.45 * near
}

/// Angle of a gradient that runs toward the edge `edge`, in the degrees of `linear_gradient` (0
/// is toward the top, clockwise).
fn toward(edge: Edge) -> f32 {
    match edge {
        Edge::Top => 0.,
        Edge::Right => 90.,
        Edge::Bottom => 180.,
        Edge::Left => 270.,
    }
}

/// The glow of the move out along the exit edge of the Flyout, at `strength` (see
/// [`move_out_glow`]): a gradient of the information colour rising from a line on that edge.
fn glow(theme: &crate::popup_theme::Theme, strength: f32, exit: Edge) -> gpui::Div {
    let info = theme.info;
    let at = |alpha: f32| dock_theme::color(Rgba { a: alpha, ..info });
    let radius = px((theme.flyout.radius - theme.flyout.widest_border_width()).max(0.));
    let depth = px(lerp(24., 48., strength));
    let line = px(2.);
    let band = div().absolute();
    let band = match exit {
        Edge::Bottom => band
            .left_0()
            .right_0()
            .bottom_0()
            .h(depth)
            .rounded_b(radius)
            .border_b(line),
        Edge::Top => band
            .left_0()
            .right_0()
            .top_0()
            .h(depth)
            .rounded_t(radius)
            .border_t(line),
        Edge::Left => band
            .top_0()
            .bottom_0()
            .left_0()
            .w(depth)
            .rounded_l(radius)
            .border_l(line),
        Edge::Right => band
            .top_0()
            .bottom_0()
            .right_0()
            .w(depth)
            .rounded_r(radius)
            .border_r(line),
    };
    band.border_color(at(strength)).bg(gpui::linear_gradient(
        toward(exit),
        gpui::linear_color_stop(at(0.), 0.),
        gpui::linear_color_stop(at(0.55 * strength), 1.),
    ))
}

/// Where the lifted icon is drawn: a square of `cell` px centred on the pointer, kept inside the
/// window so that it stays in view when the pointer leaves it.
pub fn ghost_position(at: (f32, f32), size: (f32, f32), cell: f32) -> (f32, f32) {
    let place = |center: f32, extent: f32| (center - cell / 2.).clamp(0., (extent - cell).max(0.));
    (place(at.0, size.0), place(at.1, size.1))
}

/// How a press on an icon of the Flyout ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragEnd {
    /// The pointer never moved far: a click on the icon.
    Click,
    /// Released beyond the edge of the Flyout that faces the Dock: the application leaves the
    /// group.
    MoveOut,
    /// Released far enough beyond one of its other edges, away from the Dock: the item is unpinned.
    Unpin,
    /// Released inside the Flyout after a drag, or just beyond one of its other edges: nothing
    /// happens.
    Cancel,
}

/// A press on an icon of the Flyout, followed as the pointer moves. Past the drag threshold the
/// icon is lifted for good, as on the Dock, even if the pointer comes back near where it started.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IconDrag {
    pub index: usize,
    start: (f32, f32),
    at: (f32, f32),
    lifted: bool,
}

impl IconDrag {
    pub fn press(index: usize, at: (f32, f32)) -> Self {
        Self {
            index,
            start: at,
            at,
            lifted: false,
        }
    }

    /// The pointer is at `at`; `threshold` px from the press lift the icon.
    pub fn moved(&mut self, at: (f32, f32), threshold: f32) {
        self.at = at;
        if (at.0 - self.start.0).hypot(at.1 - self.start.1) >= threshold {
            self.lifted = true;
        }
    }

    pub fn lifted(&self) -> bool {
        self.lifted
    }

    /// What releasing the button now does, in a Flyout `size` wide and high whose edge `exit`
    /// faces the Dock; `unpin` px beyond another edge unpins the item, `None` never.
    pub fn end(&self, size: (f32, f32), exit: Edge, unpin: Option<f32>) -> DragEnd {
        match (self.lifted, is_beyond(self.at, size, exit)) {
            (false, _) => DragEnd::Click,
            (true, true) => DragEnd::MoveOut,
            (true, false)
                if unpin.is_some_and(|distance| {
                    beyond_others(self.at, size, exit) >= distance.max(1.)
                }) =>
            {
                DragEnd::Unpin
            }
            (true, false) => DragEnd::Cancel,
        }
    }
}

/// What a click on an icon of the Flyout does.
#[derive(Clone, Debug, PartialEq)]
pub enum ItemClick {
    /// The commands of a click on a Dock item; the Flyout closes.
    Commands(Vec<(&'static str, serde_json::Value)>),
    /// A folder lists its content in a Flyout of its own, over the group.
    Folder { key: String },
}

/// The click on `entry`, an icon of the Flyout.
pub fn item_click(entry: &Entry) -> ItemClick {
    if entry.kind == EntryKind::Folder {
        ItemClick::Folder {
            key: entry.key.clone(),
        }
    } else {
        ItemClick::Commands(click_commands(entry))
    }
}

/// Longest name of a group, in characters: what the core accepts.
pub const MAX_NAME: usize = 64;

/// The name of a group that has none.
const DEFAULT_NAME: &str = "Group";

/// The name of a group being edited in the caption: one line of text with a caret.
#[derive(Clone, Debug, PartialEq)]
pub struct NameEdit {
    text: String,
    /// Byte offset of the caret, on a character boundary.
    cursor: usize,
    /// The whole text is selected: the next character typed replaces it.
    all: bool,
    /// The name the caption showed when the edit began.
    original: String,
}

impl NameEdit {
    /// An edit of `name`, all selected.
    pub fn new(name: &str) -> Self {
        Self {
            text: name.to_owned(),
            cursor: name.len(),
            all: true,
            original: name.to_owned(),
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn all_selected(&self) -> bool {
        self.all
    }

    /// Removes the selected text, if all of it is selected. Returns whether it did.
    fn remove_selection(&mut self) -> bool {
        if !self.all {
            return false;
        }
        self.all = false;
        self.text.clear();
        self.cursor = 0;
        true
    }

    /// Types `typed` at the caret, over the selection if there is one. Control characters are
    /// dropped and the name stops growing at [`MAX_NAME`] characters.
    pub fn insert(&mut self, typed: &str) {
        let typed: String = typed.chars().filter(|c| !c.is_control()).collect();
        if typed.is_empty() {
            return;
        }
        self.remove_selection();
        let room = MAX_NAME.saturating_sub(self.text.chars().count());
        let typed: String = typed.chars().take(room).collect();
        self.text.insert_str(self.cursor, &typed);
        self.cursor += typed.len();
    }

    pub fn backspace(&mut self) {
        if self.remove_selection() {
            return;
        }
        let before = self.text[..self.cursor]
            .char_indices()
            .next_back()
            .map(|(index, _)| index);
        if let Some(start) = before {
            self.text.replace_range(start..self.cursor, "");
            self.cursor = start;
        }
    }

    pub fn delete(&mut self) {
        if self.remove_selection() {
            return;
        }
        if let Some(next) = self.text[self.cursor..].chars().next() {
            self.text
                .replace_range(self.cursor..self.cursor + next.len_utf8(), "");
        }
    }

    pub fn left(&mut self) {
        if std::mem::take(&mut self.all) {
            self.cursor = 0;
            return;
        }
        self.cursor = self.text[..self.cursor]
            .char_indices()
            .next_back()
            .map_or(0, |(index, _)| index);
    }

    pub fn right(&mut self) {
        if std::mem::take(&mut self.all) {
            self.cursor = self.text.len();
            return;
        }
        if let Some(next) = self.text[self.cursor..].chars().next() {
            self.cursor += next.len_utf8();
        }
    }

    pub fn home(&mut self) {
        self.all = false;
        self.cursor = 0;
    }

    pub fn end(&mut self) {
        self.all = false;
        self.cursor = self.text.len();
    }

    pub fn select_all(&mut self) {
        self.all = true;
        self.cursor = self.text.len();
    }

    /// The label to send once the edit is over, if it changed the name the caption showed. The core
    /// trims it and gives the group its default name back when nothing is left.
    pub fn commit(&self) -> Option<String> {
        let label = self.text.trim();
        let shown = if label.is_empty() {
            DEFAULT_NAME
        } else {
            label
        };
        (shown != self.original.trim()).then(|| label.to_owned())
    }
}

/// What a key does to the edit of a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKey {
    /// The edit goes on.
    Editing,
    /// Enter: the name is kept.
    Commit,
    /// Escape: the name goes back to what it was.
    Cancel,
}

/// Applies the key `key` (GPUI's name for it) to `edit`. `typed` is the text the key produces, if
/// any; `command` tells that Control, Alt or the platform key is held, which types nothing.
pub fn apply_key(edit: &mut NameEdit, key: &str, typed: Option<&str>, command: bool) -> EditKey {
    match key {
        "enter" => return EditKey::Commit,
        "escape" => return EditKey::Cancel,
        "backspace" => edit.backspace(),
        "delete" => edit.delete(),
        "left" => edit.left(),
        "right" => edit.right(),
        "home" => edit.home(),
        "end" => edit.end(),
        "a" if command => edit.select_all(),
        "space" if !command => edit.insert(" "),
        _ => {
            if let Some(typed) = typed.filter(|_| !command) {
                edit.insert(typed);
            }
        }
    }
    EditKey::Editing
}

/// Where an application dropped from the Flyout onto the Dock lands, by the key of a neighbour:
/// right before it, or right after it. What `dock.ungroup` takes as `before` and `after`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropPlace {
    Before(String),
    After(String),
}

/// Slot, from 0 (before the first item) to the number of items (after the last), that an icon
/// dropped at `x` along the Dock takes among its items: the number of items whose centre is before
/// it. `centers` are the centres of the items along the Dock, `pinned` tells which items are
/// pinned. An application that leaves a group stays pinned: with the pinned items grouped in a
/// block, the slot stays in that block, as a pinned application dragged on the Dock does.
pub fn drop_slot(centers: &[f32], pinned: &[bool], mode: GroupPinned, x: f32) -> usize {
    let slot = centers.iter().filter(|center| **center < x).count();
    if mode == GroupPinned::Ungrouped {
        return slot;
    }
    match (
        pinned.iter().position(|pinned| *pinned),
        pinned.iter().rposition(|pinned| *pinned),
    ) {
        (Some(first), Some(last)) => slot.clamp(first, last + 1),
        _ => slot,
    }
}

/// The neighbour that names `slot` (see [`drop_slot`]) among the items `keys`. A pinned neighbour
/// is preferred, the only kind the core can place an application by; `None` for an empty Dock.
pub fn drop_place(keys: &[&str], pinned: &[bool], slot: usize) -> Option<DropPlace> {
    let slot = slot.min(keys.len());
    let next =
        (slot < keys.len()).then(|| (keys[slot], pinned.get(slot).copied().unwrap_or(false)));
    let previous = slot
        .checked_sub(1)
        .map(|index| (keys[index], pinned.get(index).copied().unwrap_or(false)));
    let before = |(key, _): (&str, bool)| DropPlace::Before(key.to_owned());
    let after = |(key, _): (&str, bool)| DropPlace::After(key.to_owned());
    match (previous, next) {
        (_, Some(next)) if next.1 => Some(before(next)),
        (Some(previous), _) if previous.1 => Some(after(previous)),
        (_, Some(next)) => Some(before(next)),
        (Some(previous), None) => Some(after(previous)),
        (None, None) => None,
    }
}

/// The `dock.ungroup` of an application dropped from the Flyout: next to the neighbour `place`
/// names, or right after its group without one.
pub fn ungroup_command(
    app_key: &str,
    place: Option<&DropPlace>,
) -> (&'static str, serde_json::Value) {
    let params = match place {
        Some(DropPlace::Before(key)) => serde_json::json!({ "app_key": app_key, "before": key }),
        Some(DropPlace::After(key)) => serde_json::json!({ "app_key": app_key, "after": key }),
        None => serde_json::json!({ "app_key": app_key }),
    };
    (loof_ipc::dock::method::UNGROUP, params)
}

/// The Dock a Flyout belongs to, as the Flyout needs it while an icon is dragged out of the
/// group: both live in the same process, and the Flyout owns the pointer (the window holds the
/// mouse capture while the button is down), so it tells the Dock where the pointer is in screen
/// coordinates, and the Dock shows where the icon would land.
#[derive(Clone)]
pub struct DockLink {
    dock: gpui::WeakEntity<Dock>,
}

impl DockLink {
    pub fn new(dock: gpui::WeakEntity<Dock>) -> Self {
        Self { dock }
    }

    /// The dragged icon is at `at`, beyond the exit edge of the Flyout: the Dock marks where it
    /// would land if the pointer is over it.
    pub fn hover(&self, at: Point<Pixels>, cx: &mut App) {
        let _ = self.dock.update(cx, |dock, cx| dock.flyout_hover(at, cx));
    }

    /// The icon is no longer over the Dock, or the drag is over: the mark goes.
    pub fn leave(&self, cx: &mut App) {
        let _ = self.dock.update(cx, |dock, cx| dock.flyout_leave(cx));
    }

    /// The icon is released at `at`: where it lands among the Dock's items, `None` if the pointer
    /// is not over them. The mark goes.
    pub fn release(&self, at: Point<Pixels>, cx: &mut App) -> Option<DropPlace> {
        self.dock
            .update(cx, |dock, cx| dock.flyout_release(at, cx))
            .ok()
            .flatten()
    }

    /// The Dock performs `action`, its animation starting at `spot`; `false` when the Dock
    /// is gone.
    pub fn perform(&self, action: &DockAction, spot: Spot, cx: &mut App) -> bool {
        self.dock
            .update(cx, |dock, cx| {
                dock.perform(action.clone(), spot, std::time::Instant::now());
                cx.notify();
            })
            .is_ok()
    }

    /// The link a menu of the Flyout sends its commands on: see `Dock::action_link`.
    pub fn action_link(&self, spot: Spot, cx: &mut App) -> Option<Sender<Command>> {
        self.dock
            .update(cx, |dock, cx| dock.action_link(spot, cx))
            .ok()
    }
}

struct Flyout {
    id: u64,
    /// Key of the group, what a rename names.
    key: String,
    label: SharedString,
    items: Vec<FlyoutItem>,
    layout: FlyoutLayout,
    icon: f32,
    /// The edge of the Flyout that faces the Dock: an icon released beyond it leaves the group.
    exit: Edge,
    /// The Dock the group is on.
    dock: Option<DockLink>,
    /// How far beyond another edge a released icon is unpinned; `None` when the gesture is off.
    unpin: Option<f32>,
    /// The Dock was told that the dragged icon is over it, and shows a mark.
    over_dock: bool,
    hovered: Option<usize>,
    /// The icon pressed, and where the pointer is since.
    drag: Option<IconDrag>,
    /// The name of the group while it is edited in place of the caption.
    edit: Option<NameEdit>,
    focus: FocusHandle,
    /// The view took the window's focus (once, at its first frame).
    claimed: bool,
    /// Keyboard focus: an index into `items`.
    nav: Nav,
    menus: FlyoutMenus,
    commands: Sender<Command>,
}

impl Flyout {
    fn size(&self) -> (f32, f32) {
        (self.layout.width, self.layout.height)
    }

    /// Click on an icon: the same as on a Dock item, then the Flyout closes; a folder lists its
    /// content in a Flyout of its own over this one, which stays open under it.
    fn activate(&mut self, index: usize, cx: &mut Context<Self>) {
        self.finish_edit(true);
        let Some(item) = self.items.get(index) else {
            return;
        };
        match item_click(&item.entry) {
            ItemClick::Commands(commands) => {
                // A launch is an action of the Dock: the tile of the group answers it.
                for (method, params) in commands {
                    match DockAction::of_command(method, &params) {
                        Some(action) => self.perform(action, Spot::Rest, cx),
                        None => {
                            let _ = self.commands.send(Command::notify(method, params));
                        }
                    }
                }
                crate::popup::close_later(self.id);
            }
            ItemClick::Folder { key } => {
                let anchor = self.menus.folder_anchor(
                    self.layout.cell_center_x(index),
                    self.layout.cell_center_y(index),
                );
                let spec = crate::dock_folder::FolderSpec {
                    key,
                    owner: self.menus.owner.clone(),
                    over: true,
                };
                let commands = self.commands.clone();
                cx.defer(move |cx| crate::dock_folder::open(cx, anchor, spec, commands));
            }
        }
    }

    /// The Dock performs `action` on the icon drawn at the screen point `at`.
    fn act(&self, action: DockAction, at: Point<Pixels>, cx: &mut App) {
        let spot = Spot::Screen {
            center: at,
            size: self.icon,
        };
        self.perform(action, spot, cx);
    }

    /// The Dock performs `action`, its animation starting at `spot`. Without the Dock, gone with
    /// its window, the commands leave as they are, unanimated.
    fn perform(&self, action: DockAction, spot: Spot, cx: &mut App) {
        if self
            .dock
            .as_ref()
            .is_some_and(|link| link.perform(&action, spot, cx))
        {
            return;
        }
        for (method, params) in action.commands() {
            let _ = self.commands.send(Command::notify(method, params));
        }
    }

    /// The application dragged out of the Flyout, released at the screen point `at`, leaves the
    /// group, next to the neighbour `place` names on the Dock or right after the group; the Flyout
    /// closes.
    fn move_out(&self, index: usize, place: Option<DropPlace>, at: Point<Pixels>, cx: &mut App) {
        if let Some(item) = self.items.get(index) {
            let key = item.entry.key.clone();
            self.act(DockAction::MoveOut { key, place }, at, cx);
        }
        crate::popup::close_later(self.id);
    }

    /// A point of the window of the Flyout, in screen coordinates.
    fn screen(&self, at: (f32, f32)) -> Point<Pixels> {
        self.menus.bounds.origin + gpui::point(px(at.0), px(at.1))
    }

    /// Tells the Dock where the lifted icon is while it is beyond the exit edge, and that it left
    /// when it is not.
    fn follow_dock(&mut self, cx: &mut Context<Self>) {
        let Some(link) = self.dock.clone() else {
            return;
        };
        let beyond = self
            .drag
            .filter(|drag| drag.lifted && is_beyond(drag.at, self.size(), self.exit));
        match beyond {
            Some(drag) => {
                link.hover(self.screen(drag.at), cx);
                self.over_dock = true;
            }
            None if self.over_dock => {
                link.leave(cx);
                self.over_dock = false;
            }
            None => {}
        }
    }

    /// Menu of the application under the pointer, over the Flyout, which stays open under it.
    fn menu(&mut self, index: usize, event: &MouseDownEvent, cx: &mut Context<Self>) {
        self.finish_edit(true);
        let Some(item) = self.items.get(index) else {
            return;
        };
        let menus = self.menus.clone();
        let context = crate::dock::MenuContext {
            allow_pin: menus.allow_pin,
            in_group: true,
            groups: Vec::new(),
            manage: menus.manage,
            icon: menus.icon_menu,
            // Inside the Flyout of a group, the item keeps its own menu.
        };
        let entry = item.entry.clone();
        let anchor = menus.bounds.origin + event.position;
        // Its actions that make the application leave are animated from its icon in the Flyout.
        let icon = self.screen((
            self.layout.cell_center_x(index),
            self.layout.cell_center_y(index),
        ));
        let spot = Spot::Screen {
            center: icon,
            size: self.icon,
        };
        let commands = self
            .dock
            .as_ref()
            .and_then(|link| link.action_link(spot, cx))
            .unwrap_or_else(|| self.commands.clone());
        // After this event: the menu opens in another window, and opening it from within an event of
        // the Flyout's own would be a nested update.
        cx.defer(move |cx| {
            crate::dock::open_item_menu(
                cx,
                menus.owner,
                anchor,
                menus.anchor.side,
                menus.screen,
                entry,
                context,
                commands,
                true,
            )
        });
    }

    fn press(&mut self, index: usize, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.finish_edit(true);
        self.drag = Some(IconDrag::press(index, (f32::from(at.x), f32::from(at.y))));
        cx.notify();
    }

    fn pointer_move(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = &mut self.drag else {
            return;
        };
        let before = *drag;
        drag.moved((f32::from(at.x), f32::from(at.y)), DRAG_THRESHOLD);
        if *drag != before {
            cx.notify();
        }
        self.follow_dock(cx);
    }

    /// The button is released: a click, an application leaving the group, or nothing.
    fn pointer_up(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(mut drag) = self.drag.take() else {
            return;
        };
        drag.moved((f32::from(at.x), f32::from(at.y)), DRAG_THRESHOLD);
        let over_dock = std::mem::take(&mut self.over_dock);
        match drag.end(self.size(), self.exit, self.unpin) {
            DragEnd::Click => self.activate(drag.index, cx),
            DragEnd::MoveOut => {
                // Over the Dock, the application lands where it was dropped; elsewhere, after its
                // group.
                let at = self.screen(drag.at);
                let place = self.dock.as_ref().and_then(|link| link.release(at, cx));
                self.move_out(drag.index, place, at, cx);
            }
            DragEnd::Unpin => {
                if over_dock && let Some(link) = &self.dock {
                    link.leave(cx);
                }
                if let Some(item) = self.items.get(drag.index) {
                    let key = item.entry.key.clone();
                    self.act(DockAction::Unpin { key }, self.screen(drag.at), cx);
                }
                crate::popup::close_later(self.id);
            }
            DragEnd::Cancel => {
                if over_dock && let Some(link) = &self.dock {
                    link.leave(cx);
                }
                cx.notify();
            }
        }
    }

    /// The caption becomes a field holding the name of the group, all selected.
    fn begin_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.edit.is_some() {
            return;
        }
        self.edit = Some(NameEdit::new(&self.label));
        crate::popup::set_editing(self.id, true);
        window.focus(&self.focus);
        cx.notify();
    }

    /// Ends the edit of the name: kept (and sent to the core if it changed) or dropped.
    fn finish_edit(&mut self, keep: bool) {
        let Some(edit) = self.edit.take() else {
            return;
        };
        crate::popup::set_editing(self.id, false);
        if !keep {
            return;
        }
        if let Some(label) = edit.commit() {
            self.label = SharedString::from(if label.is_empty() {
                DEFAULT_NAME.to_owned()
            } else {
                label.clone()
            });
            let _ = self.commands.send(Command::notify(
                loof_ipc::dock::method::RENAME,
                serde_json::json!({ "app_key": self.key, "label": label }),
            ));
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if self.edit.is_some() {
            self.edit_key(event, cx);
            return;
        }
        // The pointer owns a drag.
        if self.drag.is_some() {
            return;
        }
        let Some(key) = Key::from_stroke(&event.keystroke) else {
            return;
        };
        let focusable = vec![true; self.items.len()];
        match self
            .nav
            .press_grid(key, &focusable, self.layout.columns, event.is_held)
        {
            Press::Ignored => return,
            Press::Moved => {}
            // As a click on the icon: its commands (or its folder), then the Flyout closes. The
            // core may bring the application forward, as after a click.
            Press::Activate(index) => {
                crate::native::allow_core_foreground();
                self.activate(index, cx);
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// A key while the name of the group is edited.
    fn edit_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Some(edit) = self.edit.as_mut() else {
            return;
        };
        let stroke = &event.keystroke;
        let command = stroke.modifiers.control || stroke.modifiers.alt || stroke.modifiers.platform;
        let outcome = apply_key(edit, &stroke.key, stroke.key_char.as_deref(), command);
        match outcome {
            EditKey::Editing => {}
            EditKey::Commit => self.finish_edit(true),
            EditKey::Cancel => self.finish_edit(false),
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// What an icon shows: its image, or the glyph or initial that stands for it.
    fn face(&self, theme: &PopupTheme, flyout_item: &FlyoutItem) -> gpui::AnyElement {
        let entry = &flyout_item.entry;
        match &flyout_item.image {
            Some(image) => img(image.clone()).size(px(self.icon)).into_any_element(),
            None => match crate::dock_folder::glyph(entry.kind, self.icon * 0.7, theme.text) {
                Some(glyph) => glyph.into_any_element(),
                None => div()
                    .text_size(px(self.icon * 0.43))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(
                        entry
                            .label
                            .trim()
                            .chars()
                            .next()
                            .unwrap_or('?')
                            .to_uppercase()
                            .to_string(),
                    )
                    .into_any_element(),
            },
        }
    }

    /// The field that holds the name of the group while it is edited.
    fn field(&self, theme: &PopupTheme, edit: &NameEdit) -> gpui::Div {
        let color = dock_theme::color;
        let caret = || div().flex_none().w(px(1.)).h(px(14.)).bg(color(theme.text));
        let text = |text: &str| div().flex_none().child(SharedString::from(text.to_owned()));
        let (before, after) = edit.text().split_at(edit.cursor());
        div()
            .h(px(FLYOUT_CAPTION - 2.))
            .w_full()
            .px(px(8.))
            .flex()
            .flex_row()
            .items_center()
            .overflow_hidden()
            .rounded(px(6.))
            .border_1()
            .border_color(color(theme.primary))
            .bg(color(Rgba {
                a: 0.14,
                ..theme.text
            }))
            .text_size(px(12.))
            .text_color(color(theme.text))
            .when(edit.all_selected(), |field| {
                field
                    .child(text(edit.text()).bg(color(Rgba {
                        a: 0.4,
                        ..theme.primary
                    })))
                    .child(caret())
            })
            .when(!edit.all_selected(), |field| {
                field.child(text(before)).child(caret()).child(text(after))
            })
    }
}

impl Drop for Flyout {
    fn drop(&mut self) {
        // The popup closing (a click elsewhere, a lost focus) keeps the edit in progress.
        self.finish_edit(true);
    }
}

impl Render for Flyout {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::popup::claim_focus(window, &self.focus, &mut self.claimed);
        let theme = crate::popup_theme::current();
        let color = dock_theme::color;
        let item = theme.flyout.item;
        let cell = self.layout.cell;
        let lifted = self.drag.filter(IconDrag::lifted).map(|drag| drag.index);
        let rows = self
            .items
            .chunks(self.layout.columns)
            .enumerate()
            .map(|(row, chunk)| {
                div()
                    .flex()
                    .flex_row()
                    .gap(px(FLYOUT_GAP))
                    .children(chunk.iter().enumerate().map(|(column, flyout_item)| {
                        let index = row * self.layout.columns + column;
                        let entry = &flyout_item.entry;
                        let rest = if entry.focused.is_some() {
                            mix(item, theme.primary, 0.3)
                        } else if !entry.windows.is_empty() {
                            mix(item, theme.primary, 0.16)
                        } else {
                            item
                        };
                        let hot = mix(item, theme.primary, 0.22);
                        let radius = theme.radius.min(14.);
                        // Hover and keyboard focus share one highlight and one ring.
                        crate::popup::highlight(
                            div()
                                .id(("group-application", index))
                                .flex_none()
                                .size(px(cell))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(radius))
                                .bg(color(rest)),
                            self.nav.look(index),
                            color(hot),
                            radius,
                        )
                        // The icon being dragged out is drawn under the pointer instead.
                        .when(lifted == Some(index), |cell| cell.opacity(0.35))
                        // Only the icon fades, not the chip behind it.
                        .child(
                            div()
                                .when(flyout_item.fade < 1., |face| face.opacity(flyout_item.fade))
                                .child(self.face(&theme, flyout_item)),
                        )
                        .on_hover(cx.listener(move |flyout, hovered: &bool, _, cx| {
                            if *hovered {
                                flyout.hovered = Some(index);
                            } else if flyout.hovered == Some(index) {
                                flyout.hovered = None;
                            }
                            cx.notify();
                        }))
                        // A click is a press that does not travel: it is read on release, with
                        // the drag out of the Flyout.
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |flyout, event: &MouseDownEvent, _, cx| {
                                flyout.press(index, event.position, cx)
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |flyout, event: &MouseDownEvent, _, cx| {
                                flyout.menu(index, event, cx)
                            }),
                        )
                    }))
            });
        let size = self.size();
        let glow_strength = move_out_glow(self.drag.as_ref(), size, self.exit);
        let caption = match &self.edit {
            Some(edit) => self
                .field(&theme, edit)
                .on_mouse_down(MouseButton::Left, |_: &MouseDownEvent, _, cx| {
                    cx.stop_propagation()
                })
                .into_any_element(),
            None => {
                // The keyboard names the application it stands on, the pointer the one it is over.
                let text = caption_line(
                    &self.label,
                    &self.items,
                    self.nav.current().or(self.hovered),
                    self.drag.as_ref(),
                    size,
                    self.exit,
                    self.unpin,
                )
                .to_owned();
                let leaving = text == MOVE_OUT_CAPTION || text == UNPIN_CAPTION;
                div()
                    .id("group-caption")
                    .size_full()
                    .flex()
                    .items_end()
                    .justify_center()
                    .cursor_text()
                    .when(leaving, |caption| {
                        caption
                            .text_color(color(theme.info))
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .child(div().min_w_0().truncate().child(text))
                    .on_click(cx.listener(|flyout, _, window, cx| flyout.begin_edit(window, cx)))
                    .into_any_element()
            }
        };
        // The icon lifted by a drag follows the pointer, kept inside the Flyout.
        let ghost = self.drag.filter(IconDrag::lifted).and_then(|drag| {
            let flyout_item = self.items.get(drag.index)?;
            let (x, y) = ghost_position(drag.at, size, cell);
            Some(
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .size(px(cell))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(theme.radius.min(14.)))
                    .bg(color(mix(item, theme.primary, 0.22)))
                    .child(self.face(&theme, flyout_item)),
            )
        });
        // The pointer is followed all the way, outside the window too: the window holds the mouse
        // capture while a button is down.
        let this = cx.entity();
        let tracker = canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                let moved = this.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        moved.update(cx, |flyout, cx| flyout.pointer_move(event.position, cx));
                    }
                });
                let released = this.clone();
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                        released.update(cx, |flyout, cx| flyout.pointer_up(event.position, cx));
                    }
                });
            },
        )
        .absolute()
        .size_0();
        crate::popup::frame(crate::popup_theme::Kind::Flyout)
            .id("group-flyout")
            .track_focus(&self.focus)
            .on_key_down(
                cx.listener(|flyout, event: &KeyDownEvent, _, cx| flyout.key_down(event, cx)),
            )
            // The pointer takes the highlight back from the keyboard.
            .on_mouse_move(cx.listener(|flyout, _: &MouseMoveEvent, _, cx| {
                if flyout.nav.current().is_some() {
                    flyout.nav.clear();
                    cx.notify();
                }
            }))
            // A press anywhere else in the Flyout ends the edit of the name.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|flyout, _: &MouseDownEvent, _, cx| {
                    flyout.finish_edit(true);
                    cx.notify();
                }),
            )
            .p(px(FLYOUT_PAD))
            .items_center()
            // Under the icons and the caption, which stay readable over it.
            .when(glow_strength > 0., |frame| {
                frame.child(glow(&theme, glow_strength, self.exit))
            })
            .child(div().flex().flex_col().gap(px(FLYOUT_GAP)).children(rows))
            .child(
                div()
                    .h(px(FLYOUT_CAPTION))
                    .w_full()
                    .flex_none()
                    .flex()
                    .items_end()
                    .justify_center()
                    .text_size(px(12.))
                    .text_color(color(theme.muted))
                    .child(caption),
            )
            .children(ghost)
            .child(tracker)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(key: &str, windows: &[i64], focused: Option<i64>) -> Entry {
        Entry {
            contrast: Default::default(),
            key: key.to_owned(),
            label: key.to_owned(),
            icon: Some(format!("https://loof.icons/{key}.png")),
            windows: windows.to_vec(),
            focused,
            minimized: Vec::new(),
            pinned: true,
            items: Vec::new(),
            kind: EntryKind::Application,
        }
    }

    fn group(items: Vec<Entry>) -> Entry {
        Entry {
            contrast: Default::default(),
            key: "group:1".into(),
            label: "Work".into(),
            icon: None,
            windows: items.iter().flat_map(|item| item.windows.clone()).collect(),
            focused: items.iter().find_map(|item| item.focused),
            minimized: Vec::new(),
            pinned: true,
            items,
            kind: EntryKind::Application,
        }
    }

    fn labels(entries: &[MenuEntry]) -> Vec<&str> {
        entries
            .iter()
            .map(|entry| match entry {
                MenuEntry::Action { label, .. } => label.as_str(),
                MenuEntry::Separator => "-",
                MenuEntry::Note(text) => text.as_str(),
                MenuEntry::Submenu { label, .. } => label.as_str(),
                MenuEntry::Tiles(tiles) => tiles.title.as_str(),
            })
            .collect()
    }

    #[test]
    fn a_tile_shows_the_first_four_applications_and_highlights_the_running_ones() {
        let tile = group(vec![
            app("a", &[], None),
            app("b", &[7], None),
            app("c", &[8, 9], Some(9)),
            app("d", &[], None),
            app("e", &[10], None),
        ]);
        let slots = tile_slots(&tile);
        let keys: Vec<&str> = slots.iter().map(|slot| slot.key.as_str()).collect();
        assert_eq!(
            keys,
            ["a", "b", "c", "d"],
            "the fifth is only in the Flyout"
        );
        let running: Vec<bool> = slots.iter().map(|slot| slot.running).collect();
        assert_eq!(running, [false, true, true, false]);
        let focused: Vec<bool> = slots.iter().map(|slot| slot.focused).collect();
        assert_eq!(focused, [false, false, true, false]);
        assert_eq!(slots[0].letter, 'A');
        assert_eq!(
            slots[1].icon.as_deref(),
            Some("https://loof.icons/b.png"),
            "the icon of the application, not of the group"
        );
        // The group itself still counts the window hidden beyond the tile.
        assert_eq!(tile.windows, [7, 8, 9, 10]);
    }

    #[test]
    fn a_tile_with_fewer_applications_shows_only_those() {
        assert_eq!(tile_slots(&group(vec![app("a", &[], None)])).len(), 1);
        assert!(tile_slots(&app("plain", &[1], None)).is_empty());
    }

    #[test]
    fn the_cells_of_a_tile_fit_in_its_container() {
        for icon in [32., 48., 64.] {
            let grid = TileGrid::new(icon);
            let width = 2. * grid.pad + TILE_COLUMNS as f32 * grid.cell + grid.gap;
            assert!((width - icon).abs() < 1e-3, "{width} for {icon}");
            assert!(grid.image() > 0. && grid.image() < grid.cell);
        }
    }

    #[test]
    fn cells_are_centred_by_row_around_the_centre_of_the_tile() {
        let grid = TileGrid::new(32.);
        let step = grid.cell + grid.gap;
        let near =
            |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4;
        // One lone icon is in the middle; two share one centred row.
        assert!(near(grid.center(0, 1), (0., 0.)));
        assert!(near(grid.center(0, 2), (-step / 2., 0.)));
        assert!(near(grid.center(1, 2), (step / 2., 0.)));
        // Three: the last of the second row stands alone, in the middle.
        assert!(near(grid.center(0, 3), (-step / 2., -step / 2.)));
        assert!(near(grid.center(2, 3), (0., step / 2.)));
        // Four: a full 2 x 2 grid, as `tile` lays it out.
        assert!(near(grid.center(3, 4), (step / 2., step / 2.)));
        assert!(near(grid.center(9, 9), grid.center(3, 4)));
    }

    #[test]
    fn the_dragged_icon_lands_in_the_free_cell_beside_the_icons() {
        let grid = TileGrid::new(32.);
        // A plain application: its icon is the first cell, the free one is next to it.
        let (at, side) = free_cell(&app("a", &[], None), &grid);
        assert_eq!(at, grid.center(1, 2));
        assert_eq!(side, grid.image());
        assert_eq!(held_count(&app("a", &[], None)), 1);
        // A group with two applications: the free cell is the third.
        let two = group(vec![app("a", &[], None), app("b", &[], None)]);
        assert_eq!(held_count(&two), 2);
        assert_eq!(free_cell(&two, &grid).0, grid.center(2, 3));
        // A full tile has none: the icon is taken in at its centre, smaller.
        let full = group((0..6).map(|i| app(&format!("k{i}"), &[], None)).collect());
        let (at, side) = free_cell(&full, &grid);
        assert_eq!(at, (0., 0.));
        assert!(side < grid.image());
    }

    #[test]
    fn group_keys_are_recognised() {
        assert!(is_group_key("group:12"));
        assert!(!is_group_key("C:\\app.exe"));
    }

    #[test]
    fn the_group_menu_removes_the_group_through_its_key() {
        let entries = group_menu(&group(vec![app("a", &[], None)]), None);
        assert_eq!(labels(&entries), ["Remove group"]);
        let MenuEntry::Action { commands, .. } = &entries[0] else {
            panic!("an action");
        };
        assert_eq!(
            commands,
            &[(
                "dock.pin",
                serde_json::json!({ "app_key": "group:1", "pinned": false })
            )]
        );
    }

    #[test]
    fn a_plain_application_can_join_each_group() {
        let groups = [
            GroupChoice {
                key: "group:1".into(),
                label: "Work".into(),
            },
            GroupChoice {
                key: "group:2".into(),
                label: "Games".into(),
            },
        ];
        let entries = add_to_group_entries("a", &groups);
        assert_eq!(labels(&entries), ["Add to Work", "Add to Games"]);
        let MenuEntry::Action { commands, .. } = &entries[1] else {
            panic!("an action");
        };
        assert_eq!(
            commands,
            &[(
                "dock.group",
                serde_json::json!({ "app_key": "a", "onto": "group:2" })
            )]
        );
        assert!(add_to_group_entries("a", &[]).is_empty());
    }

    #[test]
    fn moving_out_of_a_group_names_the_application() {
        let MenuEntry::Action {
            label, commands, ..
        } = move_out_entry("a")
        else {
            panic!("an action");
        };
        assert_eq!(label, "Move out of group");
        assert_eq!(
            commands,
            [("dock.ungroup", serde_json::json!({ "app_key": "a" }))]
        );
    }

    #[test]
    fn the_flyout_is_a_near_square_grid_with_a_caption_line() {
        let one = FlyoutLayout::new(1, 48.);
        assert_eq!((one.columns, one.rows), (1, 1));
        assert_eq!(one.width, FLYOUT_MIN_WIDTH, "room for the caption");
        let four = FlyoutLayout::new(4, 48.);
        assert_eq!((four.columns, four.rows), (4, 1));
        let five = FlyoutLayout::new(5, 48.);
        assert_eq!((five.columns, five.rows), (3, 2));
        let many = FlyoutLayout::new(40, 48.);
        assert_eq!(many.columns, FLYOUT_MAX_COLUMNS);
        assert_eq!(many.rows, 7);
        assert!(five.height > FlyoutLayout::new(3, 48.).height);
        let empty = FlyoutLayout::new(0, 48.);
        assert_eq!((empty.columns, empty.rows), (1, 1));
    }

    #[test]
    fn the_caption_names_the_application_under_the_pointer_else_the_group() {
        let items = vec![
            FlyoutItem {
                entry: app("Alpha", &[], None),
                image: None,
                fade: 1.,
            },
            FlyoutItem {
                entry: Entry {
                    label: " ".into(),
                    ..app("blank", &[], None)
                },
                image: None,
                fade: 1.,
            },
        ];
        assert_eq!(caption("Work", &items, None), "Work");
        assert_eq!(caption("Work", &items, Some(0)), "Alpha");
        assert_eq!(caption("Work", &items, Some(1)), "Work");
        assert_eq!(caption("Work", &items, Some(9)), "Work");
    }

    #[test]
    fn a_group_without_label_gets_a_default_name() {
        let mut named = group(Vec::new());
        assert_eq!(group_name(&named), "Work");
        named.label = "  ".into();
        assert_eq!(group_name(&named), "Group");
    }

    #[test]
    fn popups_of_a_group_share_one_owner_per_dock_and_group() {
        assert_eq!(owner("dock", "group:1"), "dock-group:dock:group:1");
        assert_ne!(owner("dock", "group:1"), owner("dock", "group:2"));
    }

    fn path_item(key: &str, label: &str, kind: EntryKind) -> Entry {
        Entry {
            label: label.into(),
            icon: None,
            kind,
            ..app(key, &[], None)
        }
    }

    #[test]
    fn a_file_or_folder_in_a_tile_shows_its_glyph_not_an_initial() {
        let tile = group(vec![
            app("a", &[], None),
            path_item("C:\\Docs", "Docs", EntryKind::Folder),
            path_item("C:\\notes.txt", "notes.txt", EntryKind::File),
        ]);
        let slots = tile_slots(&tile);
        let kinds: Vec<EntryKind> = slots.iter().map(|slot| slot.kind).collect();
        assert_eq!(
            kinds,
            [EntryKind::Application, EntryKind::Folder, EntryKind::File]
        );
        assert_eq!(slots[1].icon, None, "no icon: the face is the glyph");
        assert!(!slots[1].running && !slots[2].running);
        assert_eq!(
            slot_of(&path_item("C:\\Docs", "Docs", EntryKind::Folder)).kind,
            EntryKind::Folder
        );
    }

    #[test]
    fn a_tile_is_named_by_its_label_with_a_default_when_it_has_none() {
        assert_eq!(tile_name(&group(Vec::new())), "Work");
        assert_eq!(
            tile_name(&path_item("C:\\Docs", "Docs", EntryKind::Folder)),
            "Docs"
        );
        assert_eq!(
            tile_name(&path_item("C:\\Docs", " ", EntryKind::Folder)),
            "Folder"
        );
        assert_eq!(
            tile_name(&path_item("C:\\a.txt", "", EntryKind::File)),
            "File"
        );
    }

    #[test]
    fn clicking_a_file_or_folder_in_the_flyout_opens_it() {
        for kind in [EntryKind::File, EntryKind::Folder] {
            let item = path_item("C:\\Docs", "Docs", kind);
            assert_eq!(
                click_commands(&item),
                [("app.launch", serde_json::json!({ "app_key": "C:\\Docs" }))],
                "a file in its default application, a folder in the Explorer"
            );
        }
    }

    const SIZE: (f32, f32) = (300., 120.);

    /// A lifted icon at `at` in a Flyout of `SIZE`.
    fn lifted(at: (f32, f32)) -> IconDrag {
        let mut drag = IconDrag::press(0, (150., 60.));
        drag.moved((150. + DRAG_THRESHOLD, 60.), DRAG_THRESHOLD);
        drag.moved(at, DRAG_THRESHOLD);
        drag
    }

    const EDGES: [Edge; 4] = [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right];

    #[test]
    fn the_glow_builds_up_as_the_lifted_icon_nears_the_exit_edge_and_is_full_beyond() {
        let exit = Edge::Bottom;
        assert_eq!(move_out_glow(None, SIZE, exit), 0.);
        let mut drag = IconDrag::press(0, (150., 60.));
        assert_eq!(
            move_out_glow(Some(&drag), SIZE, exit),
            0.,
            "pressed, not lifted"
        );
        drag.moved((150. + DRAG_THRESHOLD, 60.), DRAG_THRESHOLD);
        let middle = move_out_glow(Some(&drag), SIZE, exit);
        assert!(
            (middle - 0.25).abs() < 1e-4,
            "faint in the middle: {middle}"
        );
        drag.moved((150., 110.), DRAG_THRESHOLD);
        let near = move_out_glow(Some(&drag), SIZE, exit);
        assert!(near > middle && near < 1., "stronger near the edge: {near}");
        drag.moved((150., 140.), DRAG_THRESHOLD);
        assert_eq!(move_out_glow(Some(&drag), SIZE, exit), 1., "full beyond it");
    }

    #[test]
    fn the_glow_follows_the_exit_edge_and_ignores_the_others() {
        // Next to each edge in turn: the glow builds up only toward the exit edge.
        let next_to = |edge: Edge| match edge {
            Edge::Top => (150., 5.),
            Edge::Bottom => (150., 115.),
            Edge::Left => (5., 60.),
            Edge::Right => (295., 60.),
        };
        let beyond = |edge: Edge| match edge {
            Edge::Top => (150., -10.),
            Edge::Bottom => (150., 130.),
            Edge::Left => (-10., 60.),
            Edge::Right => (310., 60.),
        };
        for exit in EDGES {
            for edge in EDGES {
                let near = move_out_glow(Some(&lifted(next_to(edge))), SIZE, exit);
                let past = move_out_glow(Some(&lifted(beyond(edge))), SIZE, exit);
                if edge == exit {
                    assert!(near > 0.6 && near < 1., "{exit:?}: {near}");
                    assert_eq!(past, 1., "{exit:?}");
                } else {
                    assert!(near < 0.5, "{exit:?} next to {edge:?}: {near}");
                    assert!(past < 0.5, "{exit:?} beyond {edge:?}: {past}");
                }
            }
        }
    }

    #[test]
    fn the_gradient_of_the_glow_rises_from_the_exit_edge() {
        assert_eq!(toward(Edge::Top), 0.);
        assert_eq!(toward(Edge::Right), 90.);
        assert_eq!(toward(Edge::Bottom), 180.);
        assert_eq!(toward(Edge::Left), 270.);
    }

    #[test]
    fn a_press_that_does_not_travel_is_a_click() {
        let mut drag = IconDrag::press(2, (50., 50.));
        assert!(!drag.lifted());
        drag.moved((52., 51.), DRAG_THRESHOLD);
        assert!(!drag.lifted());
        assert_eq!(drag.end(SIZE, Edge::Bottom, None), DragEnd::Click);
        assert_eq!(drag.index, 2);
        // Just short of the threshold, in any direction.
        drag.moved((50., 50. + DRAG_THRESHOLD - 0.5), DRAG_THRESHOLD);
        assert_eq!(drag.end(SIZE, Edge::Bottom, None), DragEnd::Click);
    }

    #[test]
    fn dragging_past_the_threshold_lifts_the_icon_for_good() {
        let mut drag = IconDrag::press(0, (100., 60.));
        drag.moved((100. + DRAG_THRESHOLD, 60.), DRAG_THRESHOLD);
        assert!(drag.lifted());
        // Back where it started: still lifted, so releasing there cancels instead of clicking.
        drag.moved((100., 60.), DRAG_THRESHOLD);
        assert!(drag.lifted());
        assert_eq!(drag.end(SIZE, Edge::Bottom, None), DragEnd::Cancel);
        // The edge itself is still the Flyout.
        for inside in [(0., 0.), (300., 120.)] {
            drag.moved(inside, DRAG_THRESHOLD);
            for exit in EDGES {
                assert_eq!(
                    drag.end(SIZE, exit, None),
                    DragEnd::Cancel,
                    "{inside:?} {exit:?}"
                );
            }
        }
    }

    #[test]
    fn the_application_leaves_the_group_beyond_the_edge_that_faces_the_dock_only() {
        let beyond = [
            (Edge::Left, (-1., 60.)),
            (Edge::Right, (301., 60.)),
            (Edge::Top, (100., -1.)),
            (Edge::Bottom, (100., 121.)),
        ];
        for exit in EDGES {
            for (edge, at) in beyond {
                let expected = if edge == exit {
                    DragEnd::MoveOut
                } else {
                    DragEnd::Cancel
                };
                assert_eq!(
                    lifted(at).end(SIZE, exit, None),
                    expected,
                    "a Flyout facing its {exit:?} edge, released beyond {edge:?}"
                );
            }
        }
        // Diagonally, toward the Dock: beyond its edge, whatever the other axis.
        assert_eq!(
            lifted((-40., 130.)).end(SIZE, Edge::Bottom, None),
            DragEnd::MoveOut
        );
        assert_eq!(
            lifted((-40., 130.)).end(SIZE, Edge::Left, None),
            DragEnd::MoveOut
        );
        assert_eq!(
            lifted((-40., 130.)).end(SIZE, Edge::Top, None),
            DragEnd::Cancel
        );
    }

    #[test]
    fn an_icon_released_far_away_from_the_dock_is_unpinned() {
        // A Flyout above a bottom Dock (exit: Bottom), 300 × 120, the gesture at 64 px.
        let unpin = Some(64.);
        // Just beyond the top: cancelled, as before; far enough beyond it, unpinned.
        assert_eq!(
            lifted((150., -30.)).end(SIZE, Edge::Bottom, unpin),
            DragEnd::Cancel
        );
        assert_eq!(
            lifted((150., -64.)).end(SIZE, Edge::Bottom, unpin),
            DragEnd::Unpin
        );
        assert_eq!(
            lifted((380., 60.)).end(SIZE, Edge::Bottom, unpin),
            DragEnd::Unpin,
            "beyond a side edge too"
        );
        // Toward the Dock it always moves out, however far; inside, nothing; gesture off, nothing.
        assert_eq!(
            lifted((150., 400.)).end(SIZE, Edge::Bottom, unpin),
            DragEnd::MoveOut
        );
        assert_eq!(
            lifted((150., 60.)).end(SIZE, Edge::Bottom, unpin),
            DragEnd::Cancel
        );
        assert_eq!(
            lifted((150., -200.)).end(SIZE, Edge::Bottom, None),
            DragEnd::Cancel
        );
        let items = vec![FlyoutItem {
            entry: app("Alpha", &[], None),
            image: None,
            fade: 1.,
        }];
        let far = lifted((150., -100.));
        assert_eq!(
            caption_line("Work", &items, None, Some(&far), SIZE, Edge::Bottom, unpin),
            UNPIN_CAPTION
        );
    }

    #[test]
    fn the_exit_edge_is_the_edge_of_the_flyout_that_faces_the_dock() {
        let screen = Bounds::new(
            gpui::point(px(0.), px(0.)),
            gpui::size(px(1920.), px(1080.)),
        );
        let anchor = |side: Edge, edge: f32| Anchor {
            span: (px(200.), px(260.)),
            edge: px(edge),
            side,
            screen,
            work: screen,
        };
        let flyout =
            |x: f32, y: f32| Bounds::new(gpui::point(px(x), px(y)), gpui::size(px(300.), px(150.)));
        // A Dock at the bottom: the Flyout is above the tile, and faces the Dock with its bottom.
        assert_eq!(
            exit_edge(&anchor(Edge::Bottom, 960.), flyout(100., 800.)),
            Edge::Bottom
        );
        // A Dock at the top: the Flyout is below it, and faces it with its top.
        assert_eq!(
            exit_edge(&anchor(Edge::Top, 60.), flyout(100., 66.)),
            Edge::Top
        );
        // A Dock on the left: the Flyout is right of the tile, and faces it with its left edge.
        assert_eq!(
            exit_edge(&anchor(Edge::Left, 80.), flyout(86., 200.)),
            Edge::Left
        );
        // A Dock on the right: the Flyout is left of the tile, and faces it with its right edge.
        assert_eq!(
            exit_edge(&anchor(Edge::Right, 1840.), flyout(1534., 200.)),
            Edge::Right
        );
        // A Dock at the bottom whose Flyout did not fit above the tile and opened below it.
        assert_eq!(
            exit_edge(&anchor(Edge::Bottom, 100.), flyout(100., 106.)),
            Edge::Top
        );
    }

    #[test]
    fn the_slot_of_a_drop_counts_the_items_before_it_and_stays_in_the_pinned_block() {
        let centers = [20., 68., 116., 164.];
        let all = [true; 4];
        for (x, expected) in [(-30., 0), (20., 0), (44., 1), (68., 1)] {
            assert_eq!(
                drop_slot(&centers, &all, GroupPinned::Ungrouped, x),
                expected,
                "at {x}"
            );
        }
        assert_eq!(drop_slot(&centers, &all, GroupPinned::Ungrouped, 92.), 2);
        assert_eq!(drop_slot(&centers, &all, GroupPinned::Ungrouped, 140.), 3);
        assert_eq!(drop_slot(&centers, &all, GroupPinned::Ungrouped, 900.), 4);
        // Pinned first: a drop among the running applications stays after the last pinned one.
        let start = [true, true, false, false];
        assert_eq!(drop_slot(&centers, &start, GroupPinned::Start, 164.), 2);
        assert_eq!(drop_slot(&centers, &start, GroupPinned::Start, 900.), 2);
        assert_eq!(drop_slot(&centers, &start, GroupPinned::Start, 44.), 1);
        // Pinned last: a drop before the running ones stays before the first pinned one.
        let end = [false, false, true, true];
        assert_eq!(drop_slot(&centers, &end, GroupPinned::End, -30.), 2);
        assert_eq!(drop_slot(&centers, &end, GroupPinned::End, 900.), 4);
        // Not grouped: the whole list is open.
        assert_eq!(drop_slot(&centers, &start, GroupPinned::Ungrouped, 900.), 4);
        assert_eq!(drop_slot(&[], &[], GroupPinned::Start, 10.), 0);
    }

    #[test]
    fn a_drop_names_the_pinned_neighbour_it_lands_next_to() {
        let keys = ["a", "group:1", "b", "run"];
        let pinned = [true, true, true, false];
        let place = |slot| drop_place(&keys, &pinned, slot);
        assert_eq!(place(0), Some(DropPlace::Before("a".into())));
        assert_eq!(place(1), Some(DropPlace::Before("group:1".into())));
        assert_eq!(place(2), Some(DropPlace::Before("b".into())));
        // Before a running application that is not pinned: after the pinned one in front of it.
        assert_eq!(place(3), Some(DropPlace::After("b".into())));
        // After the last one: after it, even when it is not pinned and nothing else can name it.
        assert_eq!(place(4), Some(DropPlace::After("run".into())));
        assert_eq!(place(99), Some(DropPlace::After("run".into())));
        assert_eq!(
            drop_place(&["run", "other"], &[false, false], 1),
            Some(DropPlace::Before("other".into()))
        );
        assert_eq!(drop_place(&[], &[], 0), None);
    }

    #[test]
    fn a_drop_between_two_items_asks_for_that_place_and_elsewhere_for_none() {
        assert_eq!(
            ungroup_command("a", Some(&DropPlace::Before("b".into()))),
            (
                "dock.ungroup",
                serde_json::json!({ "app_key": "a", "before": "b" })
            )
        );
        assert_eq!(
            ungroup_command("a", Some(&DropPlace::After("b".into()))),
            (
                "dock.ungroup",
                serde_json::json!({ "app_key": "a", "after": "b" })
            )
        );
        // Beyond the edge but not over the Dock: right after the group, as before.
        assert_eq!(
            ungroup_command("a", None),
            ("dock.ungroup", serde_json::json!({ "app_key": "a" }))
        );
    }

    #[test]
    fn the_caption_reads_what_releasing_does_while_an_icon_is_dragged_out() {
        let items = vec![
            FlyoutItem {
                entry: app("Alpha", &[], None),
                image: None,
                fade: 1.,
            },
            FlyoutItem {
                entry: app("Beta", &[], None),
                image: None,
                fade: 1.,
            },
        ];
        let exit = Edge::Bottom;
        let mut drag = IconDrag::press(1, (100., 60.));
        // Pressed, not lifted yet: as without the press.
        assert_eq!(
            caption_line("Work", &items, Some(0), Some(&drag), SIZE, exit, None),
            "Alpha"
        );
        drag.moved((130., 60.), DRAG_THRESHOLD);
        assert_eq!(
            caption_line("Work", &items, Some(0), Some(&drag), SIZE, exit, None),
            "Beta",
            "the icon in the air is the one named"
        );
        drag.moved((130., 200.), DRAG_THRESHOLD);
        assert_eq!(
            caption_line("Work", &items, Some(0), Some(&drag), SIZE, exit, None),
            "Release to move out of group"
        );
        // Beyond another edge, releasing does nothing: the icon keeps its name.
        assert_eq!(
            caption_line("Work", &items, Some(0), Some(&drag), SIZE, Edge::Left, None),
            "Beta"
        );
        assert_eq!(
            caption_line("Work", &items, None, None, SIZE, exit, None),
            "Work"
        );
    }

    #[test]
    fn the_lifted_icon_follows_the_pointer_and_stays_inside_the_flyout() {
        // Centred on the pointer...
        assert_eq!(ghost_position((150., 60.), SIZE, 64.), (118., 28.));
        // ...kept in view beyond every edge.
        assert_eq!(ghost_position((-50., -50.), SIZE, 64.), (0., 0.));
        assert_eq!(ghost_position((999., 999.), SIZE, 64.), (236., 56.));
        // A window smaller than the icon does not make the clamp panic.
        assert_eq!(ghost_position((10., 10.), (40., 40.), 64.), (0., 0.));
    }

    #[test]
    fn a_cell_is_centred_where_the_grid_puts_it() {
        for count in [1, 3, 4, 5, 9] {
            let layout = FlyoutLayout::new(count, 48.);
            let first = layout.cell_center_x(0);
            let last = layout.cell_center_x(layout.columns - 1);
            // The grid is centred in the window, whichever side holds the room.
            assert!(
                ((first + last) / 2. - layout.width / 2.).abs() < 1e-3,
                "{count} icons"
            );
            if layout.columns > 1 {
                let step = layout.cell + FLYOUT_GAP;
                assert!((layout.cell_center_x(1) - first - step).abs() < 1e-3);
            }
        }
        // A new row starts under the first column.
        let five = FlyoutLayout::new(5, 48.);
        assert_eq!((five.columns, five.rows), (3, 2));
        assert_eq!(five.cell_center_x(3), five.cell_center_x(0));
    }

    #[test]
    fn a_click_on_a_folder_in_the_flyout_lists_it_while_the_rest_opens_directly() {
        let folder = path_item("c:\\docs", "Docs", EntryKind::Folder);
        assert_eq!(
            item_click(&folder),
            ItemClick::Folder {
                key: "c:\\docs".into()
            }
        );
        // A file opens in its application, an application focuses or launches, as on the Dock.
        let file = path_item("c:\\a.txt", "a.txt", EntryKind::File);
        assert_eq!(
            item_click(&file),
            ItemClick::Commands(click_commands(&file))
        );
        let running = app("code", &[3], Some(3));
        assert_eq!(
            item_click(&running),
            ItemClick::Commands(vec![("window.minimize", serde_json::json!({ "id": 3 }))])
        );
        let idle = app("code", &[], None);
        assert_eq!(
            item_click(&idle),
            ItemClick::Commands(vec![(
                "app.launch",
                serde_json::json!({ "app_key": "code" })
            )])
        );
    }

    #[test]
    fn the_flyout_of_a_folder_stacks_on_the_edge_of_the_group_facing_away_from_the_dock() {
        let screen = Bounds::new(
            gpui::point(px(0.), px(0.)),
            gpui::size(px(1920.), px(1080.)),
        );
        let menus = |y: f32, tile_edge: f32| FlyoutMenus {
            owner: "dock-group:dock:group:1".into(),
            bounds: Bounds::new(gpui::point(px(100.), px(y)), gpui::size(px(300.), px(150.))),
            anchor: Anchor {
                span: (px(200.), px(260.)),
                edge: px(tile_edge),
                side: crate::args::Edge::Bottom,
                screen,
                work: screen,
            },
            screen,
            allow_pin: true,
            manage: None,
            icon_menu: None,
        };
        // A Dock at the bottom: the Flyout is above the tile, the folder goes above the Flyout.
        let bottom = menus(800., 960.).folder_anchor(40., 50.);
        assert_eq!(bottom.edge, px(800.));
        assert_eq!(bottom.span, (px(140.), px(140.)));
        // A Dock at the top: the Flyout is below the tile, the folder goes below the Flyout.
        let top = menus(60., 40.).folder_anchor(40., 50.);
        assert_eq!(top.edge, px(210.));
        assert_eq!(top.screen, screen);
        // The Flyout of the folder is centred on the icon, and above the group Flyout.
        let placed = bottom.place(
            crate::popup::Align::Center,
            gpui::size(px(280.), px(100.)),
            8.,
            0.,
        );
        assert_eq!(placed.origin.x, px(0.));
        assert_eq!(placed.origin.y, px(800. - 100. - 8.));
        // A Dock on the left: the group Flyout is right of the tile, the folder goes right of it,
        // centred on the icon along the Dock.
        let left = FlyoutMenus {
            anchor: Anchor {
                edge: px(80.),
                side: crate::args::Edge::Left,
                ..menus(300., 0.).anchor
            },
            ..menus(300., 0.)
        }
        .folder_anchor(40., 50.);
        assert_eq!(left.edge, px(400.), "the far edge of the group Flyout");
        assert_eq!(left.span, (px(350.), px(350.)));
        // On the right, the group Flyout is left of the tile: the folder goes left of it.
        let right = FlyoutMenus {
            anchor: Anchor {
                edge: px(1840.),
                side: crate::args::Edge::Right,
                ..menus(300., 0.).anchor
            },
            ..menus(300., 0.)
        }
        .folder_anchor(40., 50.);
        assert_eq!(right.edge, px(100.));
    }

    #[test]
    fn the_name_of_a_group_is_edited_all_selected_then_typed_over() {
        let mut edit = NameEdit::new("Work");
        assert!(edit.all_selected());
        assert_eq!((edit.text(), edit.cursor()), ("Work", 4));
        edit.insert("Fun");
        assert_eq!(
            (edit.text(), edit.cursor(), edit.all_selected()),
            ("Fun", 3, false)
        );
        edit.insert(" & games");
        assert_eq!(edit.text(), "Fun & games");
        // Control characters are not typed.
        edit.insert("\r\n\t");
        assert_eq!(edit.text(), "Fun & games");
        // Backspace and Delete on all selected clear it.
        edit.select_all();
        edit.backspace();
        assert_eq!((edit.text(), edit.cursor()), ("", 0));
        edit.insert("abc");
        edit.select_all();
        edit.delete();
        assert_eq!(edit.text(), "");
    }

    #[test]
    fn the_caret_moves_by_characters_whatever_their_width() {
        let mut edit = NameEdit::new("a\u{e9}\u{1f600}z");
        edit.left(); // collapses the selection at the start
        assert_eq!(edit.cursor(), 0);
        edit.right();
        edit.right();
        edit.right();
        assert_eq!(edit.cursor(), "a\u{e9}\u{1f600}".len());
        edit.backspace();
        assert_eq!(edit.text(), "a\u{e9}z");
        edit.left();
        edit.delete();
        assert_eq!(edit.text(), "az");
        edit.end();
        edit.insert("!");
        edit.home();
        edit.insert(">");
        assert_eq!(edit.text(), ">az!");
        // Nothing before the start or after the end.
        edit.home();
        edit.backspace();
        edit.left();
        assert_eq!(edit.text(), ">az!");
        edit.end();
        edit.delete();
        edit.right();
        assert_eq!(edit.text(), ">az!");
        // Right from a selection collapses it at the end.
        let mut edit = NameEdit::new("ab");
        edit.right();
        assert_eq!((edit.cursor(), edit.all_selected()), (2, false));
    }

    #[test]
    fn a_name_stops_growing_at_the_limit_the_core_accepts() {
        let mut edit = NameEdit::new("");
        edit.insert(&"x".repeat(MAX_NAME + 20));
        assert_eq!(edit.text().chars().count(), MAX_NAME);
        edit.insert("y");
        assert_eq!(edit.text().chars().count(), MAX_NAME, "no room left");
        edit.backspace();
        edit.insert("y");
        assert!(edit.text().ends_with('y'));
        assert_eq!(MAX_NAME, 64);
    }

    #[test]
    fn a_name_is_sent_only_if_it_changed_and_a_blank_one_restores_the_default() {
        // The name is all selected: what is typed replaces it, and nothing typed is a Backspace.
        let committed = |name: &str, typed: &str| {
            let mut edit = NameEdit::new(name);
            if typed.is_empty() {
                edit.backspace();
            } else {
                edit.insert(typed);
            }
            edit.commit()
        };
        assert_eq!(committed("Work", "Games"), Some("Games".into()));
        assert_eq!(
            committed("Work", "  Games  "),
            Some("Games".into()),
            "trimmed"
        );
        assert_eq!(committed("Work", "Work"), None, "unchanged");
        assert_eq!(
            committed("Work", ""),
            Some(String::new()),
            "back to the default"
        );
        // Only blanks: nothing is left once trimmed.
        assert_eq!(committed("Work", "   "), Some(String::new()));
        // A group that shows its default name has nothing to restore.
        assert_eq!(committed("Group", ""), None);
        assert_eq!(committed("Group", "Group"), None);
        assert_eq!(committed("Group", "Fun"), Some("Fun".into()));
        // Left alone, an edit changes nothing.
        assert_eq!(NameEdit::new("Work").commit(), None);
    }

    #[test]
    fn keys_edit_the_name_enter_keeps_it_and_escape_drops_it() {
        let mut edit = NameEdit::new("Work");
        let key = |edit: &mut NameEdit, key: &str, typed: Option<&str>, command: bool| {
            apply_key(edit, key, typed, command)
        };
        assert_eq!(key(&mut edit, "x", Some("x"), false), EditKey::Editing);
        assert_eq!(key(&mut edit, "space", None, false), EditKey::Editing);
        assert_eq!(key(&mut edit, "y", Some("Y"), false), EditKey::Editing);
        assert_eq!(edit.text(), "x Y");
        assert_eq!(key(&mut edit, "left", None, false), EditKey::Editing);
        assert_eq!(key(&mut edit, "backspace", None, false), EditKey::Editing);
        assert_eq!(edit.text(), "xY");
        assert_eq!(key(&mut edit, "home", None, false), EditKey::Editing);
        assert_eq!(key(&mut edit, "delete", None, false), EditKey::Editing);
        assert_eq!(edit.text(), "Y");
        // Control+A selects all; a character with Control held types nothing.
        assert_eq!(key(&mut edit, "a", Some("a"), true), EditKey::Editing);
        assert!(edit.all_selected());
        assert_eq!(key(&mut edit, "c", Some("c"), true), EditKey::Editing);
        assert_eq!(edit.text(), "Y");
        // Keys with no text and no meaning here are ignored.
        assert_eq!(key(&mut edit, "up", None, false), EditKey::Editing);
        assert_eq!(key(&mut edit, "f5", None, false), EditKey::Editing);
        assert_eq!(edit.text(), "Y");
        assert_eq!(key(&mut edit, "enter", None, false), EditKey::Commit);
        assert_eq!(key(&mut edit, "escape", None, false), EditKey::Cancel);
    }
}
