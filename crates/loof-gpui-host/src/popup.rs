//! Host popup: a single transient popup open at a time (Dock and Bar menus, systray flyout). Like
//! the PopupHost of the former web host, it takes focus on opening and closes when it
//! loses it, on Escape, on an action, or when a shell surface receives a click. A popup that closes
//! is no longer open, but it plays its exit to its end in its own window, while the popup that
//! took its place enters in another window of its level, over it.
//!
//! A popup can carry a child, and that child one of its own, three levels deep: the context menu of
//! an icon of a group Flyout opens in its own window, over the Flyout, which stays open underneath,
//! and a submenu of that menu (`Icon ›`) opens over both. Each level has its own window, material
//! and state. A popup does not close when the activation moves to a level above it, Escape closes
//! the topmost level first, a click inside a level closes the levels above it only, a click
//! anywhere else closes them all, and closing a popup closes what is stacked on it.
//!
//! Closings requested from a window procedure are deferred to the host's tick, which
//! alone holds the GPUI context; each targets the popup open at the time of the request, never its
//! replacement.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, Context, FocusHandle, FontWeight, KeyDownEvent, MouseMoveEvent, Pixels, Point,
    SharedString, Timer, Window, WindowBackgroundAppearance, WindowBounds, WindowKind,
    WindowOptions, div, point, prelude::*, px, size,
};

use crate::args::Edge;
use crate::core_link::Command;
use loof_style::popup_body::{PopupBody, PopupLiquid, Tuning};
use loof_style::popup_motion::{self, Pose, entry_progress, entry_shift};
use loof_style::popup_score::{Frame, Score};

const WIDTH: f32 = 248.;
const ITEM: f32 = 30.;
/// Width of a submenu: three tiles across.
const SUBMENU_WIDTH: f32 = 200.;
/// Gap between a menu and the submenu beside it.
const SUBMENU_GAP: f32 = 4.;
/// How close a submenu comes to the edge of the screen.
const SUBMENU_MARGIN: f32 = 8.;
/// How long the pointer rests on a row before its submenu opens (or the open one closes).
const SUBMENU_DELAY: Duration = Duration::from_millis(180);
/// A row of tiles: its title, then the tiles, then a little air.
const TILES_TITLE: f32 = 26.;
const TILE_HEIGHT: f32 = 72.;
const TILES_HEIGHT: f32 = TILES_TITLE + TILE_HEIGHT + 4.;
/// The square a tile's picture lies on, its radius and the picture itself, in logical pixels.
const TILE_SQUARE: f32 = 44.;
const TILE_SQUARE_RADIUS: f32 = 10.;
const TILE_PICTURE: f32 = 32.;
const TILE_RADIUS: f32 = 8.;
const SEPARATOR: f32 = 9.;
const PADDING: f32 = 6.;
/// Gap between the anchor and the popup.
const OFFSET: f32 = 8.;

/// Commands of a menu action: IPC method and parameters of each.
pub type Commands = Vec<(&'static str, serde_json::Value)>;

/// A menu row: an action (one or several commands), a separator, a note, a row that opens a submenu,
/// or a row of tiles (only in a submenu). A destructive action first asks for confirmation
/// (`confirm`: label of the confirmation button).
#[derive(Clone, Debug, PartialEq)]
pub enum MenuEntry {
    Action {
        label: String,
        commands: Commands,
        confirm: Option<String>,
    },
    Separator,
    /// A faded row, without action: a piece of information at the bottom of a menu.
    Note(String),
    /// A row that opens a submenu of `entries` beside the menu. `value` is the current choice it
    /// stands for, shown faded before the chevron; `None` when there is none to say.
    Submenu {
        label: String,
        value: Option<String>,
        entries: Vec<MenuEntry>,
    },
    /// A titled row of tiles to choose from, one stop of the keyboard.
    Tiles(Tiles),
}

/// A titled row of tiles, each a picture over a word. Choosing one runs its commands.
#[derive(Clone, Debug, PartialEq)]
pub struct Tiles {
    pub title: String,
    pub tiles: Vec<Tile>,
    /// The tile marked as the current choice.
    pub chosen: usize,
    /// What the pictures lie on: the fill of each tile's square.
    pub ground: loof_style::Rgba,
    /// How the pictures are made, when the submenu opens. `None`: the tiles show only their word.
    pub pictures: Option<Pictures>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tile {
    pub label: String,
    pub commands: Commands,
}

/// The pictures of a row of [`Tiles`], one per tile in order, made in the background when the
/// submenu opens and thrown away when it closes. It receives the picture's side in physical pixels.
/// Two are equal when they are the same function.
#[derive(Clone)]
pub struct Pictures(std::sync::Arc<PictureMaker>);

type PictureMaker = dyn Fn(&App, u32) -> gpui::Task<Option<Vec<std::sync::Arc<gpui::Image>>>>;

impl Pictures {
    pub fn new(
        make: impl Fn(&App, u32) -> gpui::Task<Option<Vec<std::sync::Arc<gpui::Image>>>> + 'static,
    ) -> Self {
        Self(std::sync::Arc::new(make))
    }
}

impl std::fmt::Debug for Pictures {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Pictures")
    }
}

impl PartialEq for Pictures {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

impl MenuEntry {
    pub fn action(label: impl Into<String>, commands: Commands) -> Self {
        Self::Action {
            label: label.into(),
            commands,
            confirm: None,
        }
    }
}

/// Logical height of the menu, inner border included; also tall enough for its confirmation.
pub fn menu_height(entries: &[MenuEntry]) -> f32 {
    let rows = entries
        .iter()
        .map(|entry| match entry {
            MenuEntry::Action { .. } | MenuEntry::Note(_) | MenuEntry::Submenu { .. } => ITEM,
            MenuEntry::Separator => SEPARATOR,
            MenuEntry::Tiles(_) => TILES_HEIGHT,
        })
        .sum::<f32>();
    let confirms = entries.iter().any(|entry| {
        matches!(
            entry,
            MenuEntry::Action {
                confirm: Some(_),
                ..
            }
        )
    });
    2. * PADDING + if confirms { rows.max(3. * ITEM) } else { rows }
}

/// Bounds of a popup opened above the anchor, or below for lack of room, kept on screen.
/// `anchor` is the edge of the surface that opens it: top of the Dock, bottom of the Bar. Against a
/// side surface (`side`), it opens beside the anchor, toward the inside of the screen.
pub fn popup_bounds(
    anchor: Point<Pixels>,
    side: Edge,
    popup: gpui::Size<Pixels>,
    screen: Bounds<Pixels>,
) -> Bounds<Pixels> {
    let max_x = screen.origin.x + screen.size.width - popup.width;
    if side.lateral() {
        let x = if side == Edge::Left {
            anchor.x + px(OFFSET)
        } else {
            anchor.x - popup.width - px(OFFSET)
        };
        let max_y = screen.origin.y + screen.size.height - popup.height;
        return Bounds::new(
            point(
                x.min(max_x).max(screen.origin.x),
                anchor.y.min(max_y).max(screen.origin.y),
            ),
            popup,
        );
    }
    let x = anchor.x.min(max_x).max(screen.origin.x);
    let above = anchor.y - popup.height - px(OFFSET);
    let below = anchor.y + px(OFFSET);
    let bottom = screen.origin.y + screen.size.height;
    // In the top half of the screen the popup opens below, toward its inside.
    let y = if (side == Edge::Top || anchor.y < screen.origin.y + screen.size.height / 2.)
        && below + popup.height <= bottom
    {
        below
    } else if above >= screen.origin.y {
        above
    } else {
        below
    };
    Bounds::new(point(x, y), popup)
}

struct Open {
    id: u64,
    /// Popup trigger (button, item): a second click on it closes it without reopening it.
    owner: String,
    hwnd: isize,
    /// The window it is shown in, see [`SLOTS`].
    slot: usize,
    /// Duration of the exit; 0 hides the window at once.
    exit_ms: f32,
    /// Opened while Pick was on: it stays open, whatever takes the activation or the clicks, until
    /// Pick ends (`release_pinned`). Carve points at its parts from the editor.
    pinned: bool,
    /// A sample held open while its page of the editor is open ([`crate::carve_sample`]): it
    /// stays open whatever takes the activation or the clicks, and is no popup the user opened.
    held: bool,
}

/// Single popup window, like the PopupHost of the former web host: created hidden, kept from one
/// opening to the next with its material. Its capture stays subscribed and its HWNDs excluded from
/// the capture well before the first opening; a new popup therefore starts neither from a cold
/// capture nor from an exclusion not yet taken into account.
#[derive(Clone, Copy)]
struct Host {
    window: gpui::WindowHandle<Stage>,
    hwnd: isize,
}

/// Popup levels: the popup itself, its child stacked over it, and the child's own (the submenu of
/// the menu of an icon of a group Flyout): three levels, no more.
const LEVELS: usize = 3;
const PARENT: usize = 0;
const CHILD: usize = 1;

/// Windows each level may show popups in at once: a popup that leaves plays its exit to its
/// end in its own window while the popup that took its place enters in another, over it. A third
/// lets a popup reopened while it still leaves enter beside its leaving copy and the one that
/// replaced it; past that the oldest exit in the way is cut.
const WINDOWS: usize = 3;

/// The popup windows, each a slot: slot `level + LEVELS * n` is the `n`th window of `level`, so that
/// the first window of each level has the level's own index.
const SLOTS: usize = LEVELS * WINDOWS;

/// The level the window of `slot` serves.
const fn level_of(slot: usize) -> usize {
    slot % LEVELS
}

/// The slots of `level`, its first window first.
fn slots_of(level: usize) -> impl Iterator<Item = usize> {
    (0..WINDOWS).map(move |n| level + LEVELS * n)
}

thread_local! {
    /// Popup connection to the core: the only one allowed for actions triggered from a popup.
    static LINK: RefCell<Option<Sender<Command>>> = const { RefCell::new(None) };
    /// The popup open at each level.
    static OPEN: RefCell<[Option<Open>; LEVELS]> = const { RefCell::new([const { None }; LEVELS]) };
    /// The window of each slot, made on first need.
    static HOST: Cell<[Option<Host>; SLOTS]> = const { Cell::new([None; SLOTS]) };
    /// The popup shown by the window of each slot, open or leaving, `0` for none.
    static SHOWN: Cell<[u64; SLOTS]> = const { Cell::new([0; SLOTS]) };
    static NEXT: Cell<u64> = const { Cell::new(1) };
    static CLOSE: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
    /// The popup whose view edits a text: Escape cancels the edit, it does not close the popup.
    static EDITING: Cell<u64> = const { Cell::new(0) };
    /// The surface (Flyout, Panel, Overlay) each slot shows, for the parts Pick names.
    static KINDS: Cell<[Option<crate::popup_theme::Kind>; SLOTS]> = const { Cell::new([None; SLOTS]) };
    /// The window of each slot shows the Launcher, which has its own surface.
    static LAUNCHER: Cell<[bool; SLOTS]> = const { Cell::new([false; SLOTS]) };
    /// The window of each slot plays the exit of its popup.
    static LEAVING: Cell<[bool; SLOTS]> = const { Cell::new([false; SLOTS]) };
}

fn host_at(slot: usize) -> Option<Host> {
    HOST.get()[slot]
}

fn set_host(slot: usize, host: Host) {
    let mut hosts = HOST.get();
    hosts[slot] = Some(host);
    HOST.set(hosts);
}

fn shown(slot: usize) -> u64 {
    SHOWN.get()[slot]
}

fn set_shown(slot: usize, id: u64) {
    let mut shown = SHOWN.get();
    shown[slot] = id;
    SHOWN.set(shown);
}

fn revealed(slot: usize) -> u64 {
    REVEALED.get()[slot]
}

fn set_revealed(slot: usize, id: u64) {
    let mut revealed = REVEALED.get();
    revealed[slot] = id;
    REVEALED.set(revealed);
}

fn set_leaving(slot: usize, leaving: bool) {
    let mut all = LEAVING.get();
    all[slot] = leaving;
    LEAVING.set(all);
}

fn set_launcher(slot: usize, launcher: bool) {
    let mut all = LAUNCHER.get();
    all[slot] = launcher;
    LAUNCHER.set(all);
}

/// Id and window of the popup open at `level`.
fn open_at(level: usize) -> Option<(u64, isize)> {
    OPEN.with_borrow(|open| open[level].as_ref().map(|open| (open.id, open.hwnd)))
}

/// The slot of the popup open at `level`.
fn slot_at(level: usize) -> Option<usize> {
    OPEN.with_borrow(|open| open[level].as_ref().map(|open| open.slot))
}

pub fn set_link(link: Sender<Command>) {
    LINK.with_borrow_mut(|current| *current = Some(link));
}

/// Sender of the Popup connection with no target surface: the commands a popup view sends on its
/// own account, like the Launcher's `launcher.*`. `None` before the connection exists.
pub fn untargeted_link() -> Option<Sender<Command>> {
    LINK.with_borrow(Clone::clone)
}

/// Command sender of a popup open for `target`: each command goes out through the Popup connection
/// designating that surface, like the PopupHost of the former web host. The relay stops with
/// the sender.
pub fn link(target: loof_ipc::SurfaceId) -> Sender<Command> {
    let (sender, receiver) = std::sync::mpsc::channel::<Command>();
    if let Some(link) = LINK.with_borrow(Clone::clone) {
        std::thread::spawn(move || {
            for mut command in receiver {
                command.target = Some(target.clone());
                if link.send(command).is_err() {
                    return;
                }
            }
        });
    }
    sender
}

/// The open popup, if any, closes at the next tick, with its child. A sample held for the editor
/// stays: it is not the user's popup.
pub fn request_close() {
    if let Some((id, _)) = open_at(PARENT)
        && !held_id(id)
    {
        close_later(id);
    }
}

/// Is a popup open (any thumbnail must then stay hidden)? A sample held for the editor does not
/// count: whatever the user opens takes its place.
pub fn is_open() -> bool {
    open_at(PARENT).is_some_and(|(id, _)| !held_id(id))
}

/// Is the popup `id` a sample held for the editor?
fn held_id(id: u64) -> bool {
    OPEN.with_borrow(|open| open.iter().flatten().any(|open| open.id == id && open.held))
}

/// Does the open popup come from `owner`? The click on the surface has already requested its
/// closing: the trigger must not reopen it, which makes it a toggle.
pub fn is_open_from(owner: &str) -> bool {
    OPEN.with_borrow(|open| {
        open[PARENT]
            .as_ref()
            .is_some_and(|open| open.owner == owner)
    })
}

/// Does the child open over the popup come from `owner`?
pub fn is_child_open_from(owner: &str) -> bool {
    OPEN.with_borrow(|open| open[CHILD].as_ref().is_some_and(|open| open.owner == owner))
}

/// Is the popup `id` still the open popup?
pub fn is_open_id(id: u64) -> bool {
    OPEN.with_borrow(|open| open.iter().flatten().any(|open| open.id == id))
}

/// The window of the popup `id`, while it is open at some level.
pub fn window_of(id: u64) -> Option<isize> {
    OPEN.with_borrow(|open| {
        open.iter()
            .flatten()
            .find(|open| open.id == id)
            .map(|open| open.hwnd)
    })
}

/// Margin between the window of a small popup (`shell`) and its content on each side (top, right,
/// bottom, left): the border of that side and the inset.
pub fn shell_insets() -> [f32; 4] {
    let surface = *crate::popup_theme::current().surface(crate::popup_theme::Kind::Flyout);
    surface.border_width.map(|width| PADDING + width.max(0.))
}

/// Closing requested by a popup itself (action done), by its identifier.
pub fn close_later(id: u64) {
    CLOSE.with_borrow_mut(|close| close.push(id));
}

/// Close requested by the window `hwnd` itself (loss of focus): no effect if another popup already
/// replaced it.
pub fn request_close_for(hwnd: isize) {
    if let Some(id) = OPEN.with_borrow(|open| {
        open.iter()
            .flatten()
            .find(|open| open.hwnd == hwnd)
            .map(|open| open.id)
    }) {
        close_later(id);
    }
}

/// Escape in the window `hwnd`: the topmost level first, down to the popup. A view that edits a text keeps the
/// key: it cancels its edit and the popup stays open.
pub fn request_escape(hwnd: isize) {
    if let Some(level) = (CHILD..LEVELS)
        .rev()
        .find(|&level| open_at(level).is_some())
        && let Some((id, _)) = open_at(level)
    {
        leave_by_key(level, id);
        return;
    }
    let editing = EDITING.get();
    if editing != 0
        && OPEN.with_borrow(|open| {
            open.iter()
                .flatten()
                .any(|open| open.id == editing && open.hwnd == hwnd)
        })
    {
        return;
    }
    request_close_for(hwnd);
}

/// A view of the popup `id` edits (or stops editing) a text: Escape is theirs.
pub fn set_editing(id: u64, editing: bool) {
    EDITING.set(if editing { id } else { 0 });
}

/// Does the activation of the window `key` move to `other`, a popup stacked over it? It then stays
/// open.
pub fn hands_over(key: isize, other: isize) -> bool {
    hands_over_in(&windows(), key, other)
}

/// The window of the popup open at each level.
fn windows() -> [Option<isize>; LEVELS] {
    std::array::from_fn(|level| open_at(level).map(|(_, hwnd)| hwnd))
}

/// [`hands_over`] over the windows of the open levels: `other` is above `key`.
fn hands_over_in(windows: &[Option<isize>; LEVELS], key: isize, other: isize) -> bool {
    let level_of = |hwnd: isize| windows.iter().position(|window| *window == Some(hwnd));
    matches!((level_of(key), level_of(other)), (Some(under), Some(over)) if under < over)
}

/// How long after a right click on an icon of the Flyout its application may take the activation
/// to show its context menu. The core relays the click, the application then calls
/// `SetForegroundWindow` and opens its menu: well under a second, so this is generous.
pub(crate) const MENU_GRACE: Duration = Duration::from_secs(2);

thread_local! {
    /// The popup whose icon was right-clicked, with when: the activation it loses next goes to
    /// the application's own menu, which the popup must outlive.
    static MENU: Cell<Option<(u64, Instant)>> = const { Cell::new(None) };
}

/// A right click was relayed to the application of an icon of the popup `id`: the loss of the
/// activation that follows is the application showing its context menu, not a click elsewhere. The
/// popup stays open, and still closes on a click outside it (the mouse hook sees the one that
/// dismisses or answers the menu too), on Escape once it has the keyboard back, or on its next
/// ordinary loss of the activation.
pub fn expect_external_menu(id: u64) {
    MENU.set(Some((id, Instant::now())));
    // What the application shows may be an ordinary window: the Flyout steps down so as not to hide it.
    crate::menu_rank::begin(id);
}

/// Does the loss of the activation by the window `key` go to the context menu of an application?
/// It does once per [`expect_external_menu`], within [`MENU_GRACE`] of it.
pub fn menu_holds(key: isize) -> bool {
    menu_holds_at(key, Instant::now())
}

fn menu_holds_at(key: isize, now: Instant) -> bool {
    let Some((id, since)) = MENU.get() else {
        return false;
    };
    if now.saturating_duration_since(since) > MENU_GRACE {
        MENU.set(None);
        return false;
    }
    let ours = OPEN.with_borrow(|open| {
        open.iter()
            .flatten()
            .any(|open| open.id == id && open.hwnd == key)
    });
    if ours {
        MENU.set(None);
    }
    ours
}

thread_local! {
    /// The window being hidden to show its next popup, see [`hide_for_replacement`].
    static REPLACING: Cell<isize> = const { Cell::new(0) };
}

/// Runs `hide`, which hides the window `hwnd` of a popup replaced in place. A window that holds the
/// activation loses it right there, through a synchronous message: a popup opened from itself. That
/// loss says nothing of a click elsewhere, and must not close the popup that has just taken the
/// window.
fn hide_for_replacement(hwnd: isize, hide: impl FnOnce()) {
    REPLACING.set(hwnd);
    hide();
    REPLACING.set(0);
}

/// The window `key` lost the activation to `other`: it closes. A popup stacked on others that loses
/// it anywhere but to one of them closes them too, which nothing else would tell.
pub fn deactivated(key: isize, other: isize) {
    if REPLACING.get() == key {
        return;
    }
    // Opened in Pick, a popup waits for Pick to end: the editor has the keyboard meanwhile.
    if pinned_window(key) {
        return;
    }
    let windows = windows();
    let parent_pinned = windows[PARENT].is_some_and(pinned_window);
    match deactivation_closes(&windows, key, other, parent_pinned) {
        Some(level) => {
            if let Some((id, _)) = open_at(level) {
                close_later(id);
            }
        }
        None => request_close_for(key),
    }
}

/// The level that closes when the window `key` loses the activation to `other`: a popup stacked on
/// others that loses it to one of those below it closes with what is above it, that is, the level
/// right over `other`; one that loses it anywhere else closes everything, which nothing else would
/// tell (the levels below never hear of it), unless the popup at the bottom is kept for Pick.
/// `None`: the window closes by itself.
fn deactivation_closes(
    windows: &[Option<isize>; LEVELS],
    key: isize,
    other: isize,
    parent_pinned: bool,
) -> Option<usize> {
    let level_of = |hwnd: isize| windows.iter().position(|window| *window == Some(hwnd));
    let level = level_of(key).filter(|&level| level > PARENT)?;
    match level_of(other) {
        Some(below) if below < level => Some(below + 1),
        _ if parent_pinned => None,
        _ => Some(PARENT),
    }
}

/// Mouse click at the physical screen point (`x`, `y`): a shown popup closes if the click is
/// elsewhere. A click on its trigger closes it too; the trigger, which still sees the popup open,
/// does not reopen it. With levels stacked, a click inside one closes what is above it only, a click
/// outside all of them closes everything.
pub fn close_unless_inside(x: i32, y: i32) {
    // A popup counts once its window is shown, with whether the click is on it.
    let shown_at = |level: usize| {
        let slot = slot_at(level)?;
        open_at(level)
            .filter(|(id, _)| revealed(slot) == *id)
            .map(|(id, hwnd)| (id, on_surface(hwnd, inset_at(slot), x, y)))
    };
    for id in clicks_close(std::array::from_fn(shown_at)) {
        // A click elsewhere while Pick is on is Pick's, not a dismissal.
        if !pinned_id(id) {
            close_later(id);
        }
    }
}

/// Is the physical screen point (`x`, `y`) on the surface of the popup window `hwnd`, which leaves
/// `inset` logical px around it for the liquid? A click in that room is outside the popup.
fn on_surface(hwnd: isize, inset: [f32; 4], x: i32, y: i32) -> bool {
    if inset == [0.; 4] {
        return crate::native::contains_point(hwnd, x, y);
    }
    let (Some((left, top)), Some((width, height, scale))) = (
        crate::native::client_origin(hwnd),
        crate::native::client_metrics(hwnd),
    ) else {
        return crate::native::contains_point(hwnd, x, y);
    };
    let side = |at: usize| (inset[at] * scale).round() as i32;
    (left + side(0)..left + width - side(2)).contains(&x)
        && (top + side(1)..top + height - side(3)).contains(&y)
}

/// Is the popup `id` kept open for Pick, or held for the editor?
fn pinned_id(id: u64) -> bool {
    OPEN.with_borrow(|open| {
        open.iter()
            .flatten()
            .any(|open| open.id == id && (open.pinned || open.held))
    })
}

/// Is the popup in the window `key` kept open for Pick, or held for the editor?
fn pinned_window(key: isize) -> bool {
    OPEN.with_borrow(|open| {
        open.iter()
            .flatten()
            .any(|open| open.hwnd == key && (open.pinned || open.held))
    })
}

/// Pick ended: the popups it kept open close, with their children.
pub fn release_pinned() {
    let pinned: Vec<u64> = OPEN.with_borrow_mut(|open| {
        open.iter_mut()
            .flatten()
            .filter_map(|open| std::mem::take(&mut open.pinned).then_some(open.id))
            .collect()
    });
    for id in pinned {
        close_later(id);
    }
}

/// Pick turned on, moved its outlines or ended: the windows of the popups draw it too.
pub fn refresh(cx: &mut App) {
    for slot in 0..SLOTS {
        if let Some(host) = host_at(slot) {
            let _ = host.window.update(cx, |_, window, _| window.refresh());
        }
    }
}

/// The popups a click closes, given the popup of each level as `(id, click is on it)` when shown.
/// A click on a level closes the levels above it and nothing else, even beyond the edge of the ones
/// below; one anywhere else closes them all. The topmost goes first.
fn clicks_close(levels: [Option<(u64, bool)>; LEVELS]) -> Vec<u64> {
    let hit = levels
        .iter()
        .rposition(|level| level.is_some_and(|(_, inside)| inside));
    levels
        .iter()
        .enumerate()
        .rev()
        .filter(|&(at, _)| hit.is_none_or(|hit| at > hit))
        .filter_map(|(_, level)| level.map(|(id, _)| id))
        .collect()
}

/// Applies the requested closings; called at the host's tick.
pub fn poll(cx: &mut App) {
    close_requested(cx);
    // A sample held for the editor comes back once what took its place has closed.
    crate::carve_sample::poll(cx);
}

fn close_requested(cx: &mut App) {
    let requested = CLOSE.with_borrow_mut(std::mem::take);
    if requested.is_empty() {
        return;
    }
    let closing = OPEN.with_borrow_mut(|open| take_closing(open, &requested));
    // The mouse hook only lives while a popup is open.
    crate::native::follow_outside_clicks(OPEN.with_borrow(|open| open.iter().any(Option::is_some)));
    let left_by_key = closing.iter().any(|(level, _)| *level > PARENT);
    for (_, open) in closing {
        close_level(cx, open);
    }
    if left_by_key {
        regain(cx);
    }
}

thread_local! {
    /// The popup that takes the keyboard back from the popup stacked on it, which just left by a key
    /// (Left, Escape), `0` for none.
    static REGAIN: Cell<u64> = const { Cell::new(0) };
}

/// The popup at `level`, stacked on another, leaves by the keyboard: closes it, and the popup below
/// takes the keyboard back, its highlight on the row that opened this one.
fn leave_by_key(level: usize, id: u64) {
    if level > PARENT
        && let Some((below, _)) = open_at(level - 1)
    {
        REGAIN.set(below);
    }
    close_later(id);
}

/// Gives the keyboard to the popup that a popup left by a key was stacked on: the window takes the
/// activation, its view the highlight.
fn regain(cx: &mut App) {
    let below = REGAIN.replace(0);
    let Some(level) = (0..LEVELS).find(|&level| open_at(level).is_some_and(|(id, _)| id == below))
    else {
        return;
    };
    let Some(host) = slot_at(level).and_then(host_at) else {
        return;
    };
    let _ = host.window.update(cx, |stage, _, cx| {
        if let Some(menu) = stage
            .content
            .clone()
            .and_then(|content| content.downcast::<Menu>().ok())
        {
            menu.update(cx, |menu, cx| menu.regain(cx));
        }
    });
    // Outside this update, like any Win32 call that makes the window answer synchronously.
    cx.spawn(async move |_| {
        crate::native::activate_popup(host.hwnd);
    })
    .detach();
}

/// Takes the popups of `open` that `requested` names, and any child stacked on one of them.
fn take_closing(open: &mut [Option<Open>; LEVELS], requested: &[u64]) -> Vec<(usize, Open)> {
    let mut below_goes = false;
    let mut closing = Vec::new();
    for (level, slot) in open.iter_mut().enumerate() {
        let asked = slot
            .as_ref()
            .is_some_and(|open| requested.contains(&open.id));
        if (asked || below_goes)
            && let Some(open) = slot.take()
        {
            closing.push((level, open));
        }
        below_goes = below_goes || asked;
    }
    closing
}

/// Closes the popup `open` of `level`, with its exit animation if it has one.
fn close_level(cx: &mut App, open: Open) {
    if EDITING.get() == open.id {
        EDITING.set(0);
    }
    let Some(host) = host_at(open.slot) else {
        return;
    };
    let Some(delay) = exit_delay(open.exit_ms) else {
        let _ = host
            .window
            .update(cx, |stage, _, cx| stage.hide(open.id, cx));
        return;
    };
    // The exit plays to its end in the popup's own window, which is no longer the open popup: a
    // popup opened meanwhile enters in another window of its level, over this one, and the
    // end of this exit hides nothing if a cut gave this window to another popup.
    let _ = host
        .window
        .update(cx, |stage, window, cx| stage.start_exit(window, cx));
    cx.spawn(async move |cx| {
        Timer::after(delay).await;
        let _ = host
            .window
            .update(cx, |stage, _, cx| stage.hide(open.id, cx));
    })
    .detach();
}

/// How long after it starts the exit of a popup whose exit lasts `exit_ms` hides its window: `None`
/// hides it at once.
fn exit_delay(exit_ms: f32) -> Option<Duration> {
    (exit_ms > 0.).then(|| Duration::from_secs_f32(exit_ms / 1_000.))
}

/// Popup window of `slot`, created hidden on first need.
fn host(cx: &mut App, slot: usize) -> Option<Host> {
    if let Some(host) = host_at(slot) {
        return Some(host);
    }
    let opened = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(0.), px(0.)),
                size(px(1.), px(1.)),
            ))),
            titlebar: None,
            focus: false,
            show: false,
            kind: WindowKind::PopUp,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            window_background: WindowBackgroundAppearance::Transparent,
            ..Default::default()
        },
        |window, cx| {
            crate::native::make_popup_surface(window);
            cx.new(|_| Stage::new(slot))
        },
    );
    match opened {
        Ok(window) => {
            let hwnd = window
                .update(cx, |_, window, _| crate::native::hwnd_of(window))
                .ok()
                .flatten()?;
            let host = Host { window, hwnd };
            set_host(slot, host);
            Some(host)
        }
        Err(error) => {
            eprintln!("[loof-gpui-host] popup window not created: {error}");
            None
        }
    }
}

/// Prepares the popup window as soon as the style is known, then its material a moment later, off
/// any interaction: the first popup opened after the start finds its decoration, its glass
/// pass and its capture already made, and plays its entry like the next ones. The window of the
/// third level, a submenu over a stacked menu, is rare: it is made at its first opening, so
/// that the shell at rest does not hold it. The second window of the popup itself is prepared too:
/// the popup that takes the place of another enters in it while the other leaves, the
/// everyday gesture of going from a Bar module to the next. Further windows are made when needed.
pub fn prewarm(cx: &mut App) {
    for slot in WARM_SLOTS {
        let _ = host(cx, slot);
    }
    if WARMED.replace(true) {
        return;
    }
    cx.spawn(async move |_| {
        // After the start itself: the Bars and the Docks come first.
        Timer::after(WARM_DELAY).await;
        for slot in WARM_SLOTS {
            warm_material(slot).await;
        }
    })
    .detach();
}

/// The windows [`prewarm`] prepares: the first of the popup and of its child, the second of the
/// popup.
const WARM_SLOTS: [usize; 3] = [PARENT, CHILD, PARENT + LEVELS];

thread_local! {
    /// The materials of the popups were prepared once, see [`prewarm`].
    static WARMED: Cell<bool> = const { Cell::new(false) };
}

/// How long after the style is known the materials of the popups are prepared.
const WARM_DELAY: Duration = Duration::from_millis(1500);

/// Makes the material of the popups of `slot` under its hidden window, waits for its first image,
/// then leaves it concealed, as a closed popup leaves it. A popup that opens meanwhile takes over.
/// Outside a GPUI update, as [`prime_material`] asks.
async fn warm_material(slot: usize) {
    let Some(host) = host_at(slot) else {
        return;
    };
    let made = MATERIAL.with(|slots| slots.try_borrow().is_ok_and(|slots| slots[slot].is_some()));
    if made || shown(slot) != 0 {
        return;
    }
    let surface = surface_at(slot, crate::popup_theme::Kind::Flyout);
    if surface.material == loof_style::Material::Off {
        return;
    }
    let bounds = Bounds::new(point(px(0.), px(0.)), size(px(320.), px(240.)));
    crate::native::place_window_at(host.hwnd, bounds, false);
    prime_material(host, slot, &surface, bounds, [0.; 4], false);
    let deadline = Instant::now() + MATERIAL_WAIT;
    while shown(slot) == 0 && !material_ready(slot) && Instant::now() < deadline {
        Timer::after(Duration::from_millis(4)).await;
    }
    if shown(slot) != 0 {
        return;
    }
    MATERIAL.with(|slots| {
        if let Ok(mut slots) = slots.try_borrow_mut()
            && let Some(material) = slots[slot].as_mut()
        {
            let _ = material.conceal();
        }
    });
}

/// The smallest scale a popup is drawn at, in the content and in the native decoration: an entrance
/// or an exit may go to a scale of 0 (a genie starts from a point), and nothing may divide by it. The
/// content is painted through a matrix that a scale of 0 makes singular, and the decoration's captured
/// image is locked to the screen by an expression of `1 / Scale` (`lock_content_to_window`, in
/// `loof-shell-native`), which a scale of 0 sends to infinity. A thousandth of its size is a point on
/// any screen.
const MIN_PAINT_SCALE: f32 = 0.001;

/// Native decoration keyframes for a motion: `frames`, the sampled poses of the very function the
/// content is drawn with (`Score::enter_frame`, `Score::exit_frame`), played linearly, so that any
/// curve and a bounce
/// are the same on both sides; `dpi` converts the logical offsets into physical pixels. A channel
/// that never leaves its rest value (an opacity of 1, a scale of 1, no offset) has no animation.
fn native_motion(
    duration_ms: f32,
    center: (f32, f32),
    frames: &[(f32, Pose)],
    dpi: f32,
) -> crate::materials::Motion {
    let varies = |channel: &dyn Fn(&Pose) -> bool| frames.iter().any(|(_, pose)| channel(pose));
    crate::materials::Motion {
        duration_ms,
        easing: (0., 0., 1., 1.),
        center,
        opacity: if varies(&|pose| pose.opacity != 1.) {
            frames
                .iter()
                .map(|(at, pose)| (*at, pose.opacity))
                .collect()
        } else {
            Vec::new()
        },
        scale: if varies(&|pose| pose.scale != 1.) {
            frames
                .iter()
                .map(|(at, pose)| (*at, pose.scale.max(MIN_PAINT_SCALE)))
                .collect()
        } else {
            Vec::new()
        },
        offset: if varies(&|pose| pose.offset != (0., 0.)) {
            frames
                .iter()
                .map(|(at, pose)| (*at, (pose.offset.0 * dpi, pose.offset.1 * dpi)))
                .collect()
        } else {
            Vec::new()
        },
    }
}

/// Native decoration keyframes for the entry, the very poses of the score's entrance
/// (`loof_style::popup_score`), sampled ([`popup_motion::bake`]).
fn entry_motion(
    motion: &Score,
    center: (f32, f32),
    shift: (f32, f32),
    dpi: f32,
) -> crate::materials::Motion {
    let frames = popup_motion::bake(|at| motion.enter_frame(at, shift).pose);
    native_motion(motion.enter_duration_ms(), center, &frames, dpi)
}

/// Native decoration keyframes for the exit, the very poses of the score's exit: about `center`
/// (the origin of the motion), its slide toward `shift`.
fn exit_motion(
    motion: &Score,
    center: (f32, f32),
    shift: (f32, f32),
    dpi: f32,
) -> crate::materials::Motion {
    let frames = popup_motion::bake(|at| motion.exit_frame(at, shift).pose);
    native_motion(motion.exit_duration_ms(), center, &frames, dpi)
}

/// Content of the popups window: the open view and its entry then exit animated by the Effect
/// Popup motion (`loof_style::popup_score`). Where the Effect Liquid applies, the surface is a
/// liquid body that the motion sloshes (`loof_style::popup_body`): its window leaves room
/// around the surface for it. The background material (`--*-background-material`) lives
/// apart ([`MATERIAL`]): it is configured outside any GPUI update, and only its
/// Windows Composition animation starts from here, at the same instant as that of the content.
struct Stage {
    /// The window's slot ([`SLOTS`]), of the level of the popup ([`PARENT`]) or of a child.
    slot: usize,
    /// Popup shown, `0` for none.
    id: u64,
    content: Option<gpui::AnyView>,
    surface: crate::popup_theme::Surface,
    /// How the popup enters and leaves: still where the Effect is off or does not apply, and only
    /// what a pose plays where nothing can draw its warp ([`Score::posed`]).
    motion: Score,
    /// The liquid its material is made of, where the Effect Liquid applies: `None` under
    /// reduced motion or with an amount of zero.
    liquid: Option<PopupLiquid>,
    /// The room the window leaves around the surface for the liquid, logical px (left, top,
    /// right, bottom): zero without a liquid, and on a side where the screen ends.
    inset: [f32; 4],
    /// The liquid body of the surface, from its entry until it is hidden.
    body: Option<PopupBody>,
    /// The time on the clock of the wind at the last frame its gusts stirred the body.
    wind_clock: Option<f64>,
    /// The next frame the wind asks for while it blows over a liquid popup at rest.
    wind_wake: Option<gpui::Task<()>>,
    /// The outline the frame paints while the body moves, shared with its canvas.
    paint: Rc<RefCell<crate::liquid_skin::Paint>>,
    /// The same outline for the material, in physical pixels, kept between frames.
    glass: crate::material_geometry::Hill,
    /// The material follows the body in this frame: once it is calm, it gets its plain shape back.
    bodied: bool,
    /// Content depth of the Custom Glass when the popup opened: how much of the liquid's
    /// lens its content takes while the body moves. 0 leaves the content out of the glass.
    depth: f32,
    /// The glass is over the content in this frame, while the body moves: who shows the
    /// content, the window or the glass, from the images the glass is seen to draw.
    over: Option<Handover>,
    /// In this frame the glass shows the whole content: GPUI leaves the fade to it and the window's
    /// own picture is hidden.
    carried: bool,
    /// The glass never showed the content in time: this popup keeps its content out of it.
    over_failed: bool,
    /// The point this popup's warp comes out of and goes back into, surface and content
    /// warped as one by its glass, each component of the warp on its own range of the time: px of
    /// the window. `None` zooms and slides.
    funnel: Option<(f32, f32)>,
    /// When the glass first showed the content of this entrance: the funnel plays from then on.
    funnel_since: Option<Instant>,
    /// Frames since the window was given its own picture back at the end of a warped entrance: the
    /// glass stays over it for a few, so that the two are never both missing.
    handback: u8,
    /// The warped entrance is over and the glass back under the content: whatever the glass does
    /// over the content from then on (the liquid) is not that entrance to end again.
    landed: bool,
    /// Since when the glass that carried the entrance fades into the popup's real material.
    fading: Option<Instant>,
    /// Where the pointer last was over the surface, px of the surface: its next move sweeps
    /// the liquid from there.
    pointer: Option<(f32, f32)>,
    opened: Instant,
    /// Origin of the motion as a fraction of the bounds, and where the slide of the entrance comes
    /// from and the one of the exit goes to.
    origin: (f32, f32),
    shift: (f32, f32),
    exit_shift: (f32, f32),
    /// Start of the exit.
    closing: Option<Instant>,
    /// Entry to launch at the first frame after display, content and material together.
    entry_pending: bool,
    /// The material was held out of sight for an entrance that could not be started on it.
    material_held: bool,
    /// Window to hide once an empty frame has been presented, so as never to redisplay the old one.
    hide_pending: bool,
}

thread_local! {
    /// The material of the popup window of each slot, created at the first opening.
    static MATERIAL: RefCell<[Option<crate::materials::Surface>; SLOTS]> =
        const { RefCell::new([const { None }; SLOTS]) };
    /// The popup whose window is shown, ready for its entry, in each slot.
    static REVEALED: Cell<[u64; SLOTS]> = const { Cell::new([0; SLOTS]) };
    /// The pose the Stage of each slot drew its content with at its last frame.
    static STAGED: Cell<[Option<Staged>; SLOTS]> = const { Cell::new([None; SLOTS]) };
    /// The popup whose content stays out of its glass ([`keep_out_of_glass`]), `0` for none.
    static OUT_OF_GLASS: Cell<u64> = const { Cell::new(0) };
    /// The room the popup window of each slot leaves around its surface for the liquid,
    /// logical px: left, top, right, bottom.
    static INSETS: Cell<[[f32; 4]; SLOTS]> = const { Cell::new([[0.; 4]; SLOTS]) };
    /// The Stage being drawn paints the frame's background and border along its liquid body: the
    /// content's frame leaves them out (`plain_frame_on`).
    static SKINNED: Cell<bool> = const { Cell::new(false) };
}

fn set_inset(slot: usize, inset: [f32; 4]) {
    let mut all = INSETS.get();
    all[slot] = inset;
    INSETS.set(all);
}

/// The room the popup window of `slot` leaves around its surface, see [`INSETS`].
fn inset_at(slot: usize) -> [f32; 4] {
    INSETS.get()[slot]
}

/// `bounds` grown by `inset` (left, top, right, bottom): the window of a surface at `bounds`.
fn grown(bounds: Bounds<Pixels>, [left, top, right, bottom]: [f32; 4]) -> Bounds<Pixels> {
    Bounds::new(
        point(bounds.origin.x - px(left), bounds.origin.y - px(top)),
        size(
            bounds.size.width + px(left + right),
            bounds.size.height + px(top + bottom),
        ),
    )
}

/// The room a liquid popup's window leaves around its surface at `bounds` on each side (left, top,
/// right, bottom), logical px: `margin`, less where the screen `screen` ends first, in whole
/// pixels. A side with no room pins the liquid there: it can only come in (an Overlay, which
/// fills its screen, and any popup set against a screen edge).
fn liquid_inset(bounds: Bounds<Pixels>, screen: Option<Bounds<Pixels>>, margin: f32) -> [f32; 4] {
    let Some(screen) = screen else {
        return [0.; 4];
    };
    [
        bounds.left() - screen.left(),
        bounds.top() - screen.top(),
        screen.right() - bounds.right(),
        screen.bottom() - bounds.bottom(),
    ]
    .map(|room| f32::from(room).clamp(0., margin.max(0.)).floor())
}

/// The pose a popup's content is drawn with: what a native layer over it (a DWM thumbnail, which
/// GPUI does not transform) follows to enter and leave with it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Staged {
    pub id: u64,
    pub pose: Pose,
    /// Pivot of the zoom, as a fraction of the surface.
    pub origin: (f32, f32),
    /// The entry or the exit is still playing.
    pub animating: bool,
    /// The room the window leaves around the surface, logical px (left, top, right, bottom).
    pub inset: [f32; 4],
}

impl Staged {
    /// Where the pose puts the logical point (`x`, `y`) of a window of `size`.
    pub fn place(&self, size: (f32, f32), (x, y): (f32, f32)) -> (f32, f32) {
        let [left, top, right, bottom] = self.inset;
        let pivot = (
            left + (size.0 - left - right) * self.origin.0,
            top + (size.1 - top - bottom) * self.origin.1,
        );
        (
            pivot.0 + (x - pivot.0) * self.pose.scale + self.pose.offset.0,
            pivot.1 + (y - pivot.1) * self.pose.scale + self.pose.offset.1,
        )
    }
}

fn set_staged(slot: usize, staged: Option<Staged>) {
    let mut all = STAGED.get();
    all[slot] = staged;
    STAGED.set(all);
}

/// The popup `id` keeps its content out of its glass for as long as it is open: a native layer
/// over its window (DWM thumbnails, which are in no image of its content) would be left beside a
/// content the glass bends, and covered by the glass drawn over the window.
pub fn keep_out_of_glass(id: u64) {
    OUT_OF_GLASS.set(id);
}

/// A popup `id` at rest, for a test that draws a popup's view outside the popups' window.
#[cfg(test)]
pub(crate) fn stage_at_rest(id: u64) {
    set_staged(
        PARENT,
        Some(Staged {
            id,
            pose: Pose::REST,
            origin: (0.5, 0.5),
            animating: false,
            inset: [0.; 4],
        }),
    );
}

/// The pose the popup `id` was drawn with at its last frame, while it is shown.
pub fn staged(id: u64) -> Option<Staged> {
    STAGED
        .get()
        .into_iter()
        .flatten()
        .find(|staged| staged.id == id)
}

/// Material geometry: the surface of a popup window of `size`, `inset` inside it (logical px:
/// left, top, right, bottom), at its surface's radius, in physical pixels.
fn material_geometry(
    size: gpui::Size<Pixels>,
    scale: f32,
    radius: f32,
    inset: [f32; 4],
) -> crate::material_geometry::GlassGeometry {
    let radius = radius * scale;
    let [left, top, right, bottom] = inset;
    crate::material_geometry::GlassGeometry {
        left: (left * scale).round(),
        top: (top * scale).round(),
        right: ((f32::from(size.width) - right) * scale).round(),
        bottom: ((f32::from(size.height) - bottom) * scale).round(),
        radius_top_left: radius,
        radius_top_right: radius,
        radius_bottom_right: radius,
        radius_bottom_left: radius,
    }
}

impl Stage {
    fn new(slot: usize) -> Self {
        Self {
            slot,
            id: 0,
            content: None,
            surface: *crate::popup_theme::current().surface(crate::popup_theme::Kind::Flyout),
            motion: Score::STILL,
            liquid: None,
            inset: [0.; 4],
            body: None,
            wind_clock: None,
            wind_wake: None,
            paint: Rc::default(),
            glass: crate::material_geometry::Hill::default(),
            bodied: false,
            depth: 0.,
            over: None,
            carried: false,
            over_failed: false,
            funnel: None,
            funnel_since: None,
            handback: 0,
            landed: false,
            fading: None,
            pointer: None,
            opened: Instant::now(),
            origin: (0.5, 0.5),
            shift: (0., 0.),
            exit_shift: (0., 0.),
            closing: None,
            entry_pending: false,
            material_held: false,
            hide_pending: false,
        }
    }

    fn show(
        &mut self,
        id: u64,
        kind: crate::popup_theme::Kind,
        content: gpui::AnyView,
        placement: Placement,
    ) {
        self.id = id;
        let mut kinds = KINDS.get();
        kinds[self.slot] = Some(kind);
        KINDS.set(kinds);
        self.surface = placement.surface;
        self.motion = placement.motion;
        self.liquid = placement.liquid;
        self.inset = placement.inset;
        set_inset(self.slot, placement.inset);
        self.body = None;
        self.bodied = false;
        self.paint.borrow_mut().on = false;
        // A popup replaced in place while it rippled leaves no glass over the next one.
        self.leave_glass(false);
        self.over_failed = false;
        self.funnel = placement.funnel;
        self.handback = 0;
        self.landed = false;
        self.end_fade();
        self.funnel_since = None;
        self.pointer = None;
        self.depth = crate::popup_theme::current().content_depth;
        self.content = Some(content);
        self.opened = Instant::now();
        self.origin = placement.origin;
        self.shift = placement.shift;
        self.exit_shift = placement.exit_shift;
        self.closing = None;
        set_leaving(self.slot, false);
        self.entry_pending = true;
        self.hide_pending = false;
        set_shown(self.slot, id);
    }

    /// Launches the entry of the content and the material at the same instant.
    fn begin_entry(&mut self, window: &Window) {
        self.entry_pending = false;
        self.opened = Instant::now();
        let scale = window.scale_factor();
        let geometry = material_geometry(
            window.viewport_size(),
            scale,
            self.surface.radius,
            self.inset,
        );
        let center = (
            geometry.left + (geometry.right - geometry.left) * self.origin.0,
            geometry.top + (geometry.bottom - geometry.top) * self.origin.1,
        );
        let motion = entry_motion(&self.motion, center, self.shift, scale);
        // The liquid body of the surface, sloshed from the first pose of the entry on.
        let surface = self.surface_size(window);
        self.body = self.liquid.as_ref().and_then(|liquid| {
            PopupBody::new(liquid, surface, [self.surface.radius; 4], self.inset)
        });
        if self.funnel.is_some() {
            // The glass plays the entrance, content and all: the material stands in place, the
            // window's own picture is out of sight until the glass has shown it. The liquid is not
            // drawn in the warp: it goes through the entrance as the popup lands.
            self.funnel_since = None;
            if let Some(hwnd) = crate::native::hwnd_of(window) {
                crate::content_bridge::hide_own_picture(hwnd, true);
            }
            // Still held: shown once its glass is over the content ([`Self::advance_funnel`]).
            self.material_held = false;
            return;
        }
        let first = self.pose_at(false, 0.);
        let pivot = (surface.0 * self.origin.0, surface.1 * self.origin.1);
        if let Some(body) = &mut self.body {
            body.enter(pivot, first);
        }
        // A busy material (nested Win32 loop) keeps its pose: the entry does not wait for it. It
        // was held out of sight until now (`Surface::hold`): one that could not be reached is
        // released on a later frame ([`Self::release_material`]).
        self.material_held = !MATERIAL.with(|material| {
            let Ok(material) = material.try_borrow() else {
                return false;
            };
            if let Some(material) = material[self.slot].as_ref()
                && let Err(error) = material.animate(&motion)
            {
                eprintln!("[loof-gpui-host] material enter failed ({error})");
                material.settle();
            }
            true
        });
    }

    /// Shows a material that was held for an entrance it could not be given: at its rest pose.
    fn release_material(&mut self) {
        self.material_held = !MATERIAL.with(|material| {
            let Ok(material) = material.try_borrow() else {
                return false;
            };
            if let Some(material) = material[self.slot].as_ref() {
                material.settle();
            }
            true
        });
    }

    fn start_exit(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.closing = Some(Instant::now());
        set_leaving(self.slot, true);
        let scale = window.scale_factor();
        let geometry = material_geometry(
            window.viewport_size(),
            scale,
            self.surface.radius,
            self.inset,
        );
        // The exit is about the same origin as the entrance.
        let origin = self.origin;
        let motion = exit_motion(
            &self.motion,
            (geometry.right * origin.0, geometry.bottom * origin.1),
            self.exit_shift,
            window.scale_factor(),
        );
        // The liquid feels the exit from the point it shrinks toward.
        let surface = self.surface_size(window);
        if let Some(body) = &mut self.body {
            body.leave((surface.0 * origin.0, surface.1 * origin.1));
        }
        if self.funnels() {
            // The glass plays the exit, on a calm surface: the liquid is gone first.
            self.end_fade();
            self.body = None;
            self.bodied = false;
            self.paint.borrow_mut().on = false;
            self.handback = 0;
            cx.notify();
            return;
        }
        // An exit of its own after a funnel: the glass back under the content, in place.
        if self.funnel.is_some() {
            self.end_fade();
            self.leave_glass(false);
        }
        MATERIAL.with(|material| {
            if let Ok(material) = material.try_borrow()
                && let Some(material) = material[self.slot].as_ref()
                && let Err(error) = material.animate(&motion)
            {
                eprintln!("[loof-gpui-host] material exit failed ({error})");
            }
        });
        cx.notify();
    }

    /// Empties the window, if `id` is still the displayed popup; it hides after having
    /// presented an empty frame.
    fn hide(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.id != id {
            return;
        }
        self.id = 0;
        set_shown(self.slot, 0);
        set_revealed(self.slot, 0);
        set_staged(self.slot, None);
        set_leaving(self.slot, false);
        self.content = None;
        self.closing = None;
        self.entry_pending = false;
        self.hide_pending = true;
        self.body = None;
        self.bodied = false;
        self.paint.borrow_mut().on = false;
        if self.funnels() {
            // Gone into its funnel: the glass keeps drawing nothing and the window's picture stays
            // hidden until the window is ([`conceal_host`]). Back in place, the glass would show
            // whole for a frame.
            self.over = None;
            self.carried = false;
            MATERIAL.with(|material| {
                if let Ok(material) = material.try_borrow()
                    && let Some(material) = material[self.slot].as_ref()
                {
                    material.set_warp(Some(crate::material_geometry::Warp::GONE));
                }
            });
        } else {
            self.leave_glass(false);
        }
        cx.notify();
    }

    /// The pointer moved to `position` in the window: over the surface of a liquid popup that
    /// is in place, it pushes the liquid from where it last was. Not while the popup enters or
    /// leaves: its frame is then zoomed and slid, and the motion itself disturbs the liquid.
    fn pointer_moved(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let at = (
            f32::from(position.x) - self.inset[0],
            f32::from(position.y) - self.inset[1],
        );
        let from = self.pointer.replace(at);
        if self.closing.is_some() || !self.landed_in_place() {
            return;
        }
        if let (Some(from), Some(body)) = (from, self.body.as_mut())
            && body.sweep(from, at)
        {
            cx.notify();
        }
    }

    /// The content laid in the surface moved by `delta` px under `at` in the window, over a band
    /// `span` px wide: the liquid it lies on is dragged along. Not while the popup enters or
    /// leaves, as for the pointer ([`Self::pointer_moved`]).
    fn content_moved(
        &mut self,
        at: Point<Pixels>,
        delta: (f32, f32),
        span: f32,
        cx: &mut Context<Self>,
    ) {
        if self.closing.is_some() || !self.landed_in_place() {
            return;
        }
        let at = (
            f32::from(at.x) - self.inset[0],
            f32::from(at.y) - self.inset[1],
        );
        if let Some(body) = self.body.as_mut()
            && body.stir(at, delta, span)
        {
            cx.notify();
        }
    }

    /// Whether the entrance is over: the frame is in place, no longer zoomed or slid.
    fn landed_in_place(&self) -> bool {
        !self.entry_pending && self.opened.elapsed().as_secs_f32() * 1_000. >= self.motion.enter_ms
    }

    /// The glass goes back under the content and the window shows its own picture again.
    ///
    /// `keep_stage`: the room the glass played in stays around it ([`Surface::leave_over`]).
    fn leave_glass(&mut self, keep_stage: bool) {
        self.over = None;
        self.carried = false;
        if let Some(host) = host_at(self.slot) {
            crate::content_bridge::hide_own_picture(host.hwnd, false);
        }
        MATERIAL.with(|material| {
            if let Ok(mut material) = material.try_borrow_mut()
                && let Some(material) = material[self.slot].as_mut()
            {
                material.leave_over(keep_stage);
            }
        });
    }

    /// The popup's own material again, after the glass that carried its warp.
    fn dress(&self, window: &Window) {
        let surface = self.surface;
        let keeps_stage = self.keeps_stage();
        let fading = self.fading.is_some();
        let scale = window.scale_factor();
        let geometry = material_geometry(window.viewport_size(), scale, surface.radius, self.inset);
        MATERIAL.with(|material| {
            if let Ok(mut material) = material.try_borrow_mut()
                && let Some(material) = material[self.slot].as_mut()
            {
                if !keeps_stage && !fading {
                    material.set_stage(None);
                }
                let result = if surface.material == loof_style::Material::Off {
                    // Nothing under the content: the glass fades into it, then goes.
                    if fading { Ok(()) } else { material.conceal() }
                } else {
                    material.set(
                        surface.material,
                        surface.blur_radius,
                        surface.veil,
                        crate::popup_theme::glass_on(&surface),
                        scale,
                        geometry,
                    )
                };
                if let Err(error) = result {
                    eprintln!("[loof-gpui-host] popup material not set back ({error})");
                }
            }
        });
    }

    /// Is this popup's own material drawn by the pass that carried its warp (Custom Glass, Blur)?
    /// The stage stays around it once in place; the others have windows and layers of their own.
    fn keeps_stage(&self) -> bool {
        matches!(
            crate::materials::available(self.surface.material),
            loof_style::Material::CustomGlass | loof_style::Material::Blur
        )
    }

    /// Does the glass that carried the warp fade into this popup's material? Where that material
    /// is not the pass's own: a system material, drawn by windows under the popup, or none.
    fn carrier_fades(&self) -> bool {
        matches!(
            crate::materials::available(self.surface.material),
            loof_style::Material::Off
                | loof_style::Material::Acrylic
                | loof_style::Material::Thin
                | loof_style::Material::Mica
                | loof_style::Material::MicaAlt
        )
    }

    /// The fade of the carrying glass into the real material is given up: the glass shows whole
    /// again, and the material set next takes its place as it always did.
    fn end_fade(&mut self) {
        if self.fading.take().is_none() {
            return;
        }
        MATERIAL.with(|material| {
            if let Ok(mut material) = material.try_borrow_mut()
                && let Some(material) = material[self.slot].as_mut()
            {
                material.keep_carrier(false);
                material.set_carrier_opacity(1.);
            }
        });
    }

    /// The speed each point of the surface came in at through its warp, px/s of the surface: how
    /// far the warp had it from its place early in the entrance, over the time it took to get
    /// there. What the liquid keeps of the entrance as the surface lands ([`PopupBody::land`]).
    fn arrival(&self, window: &Window, at: (f32, f32)) -> impl Fn(f32, f32) -> (f32, f32) + use<> {
        let motion = self.motion;
        let scale = window.scale_factor();
        let geometry = material_geometry(
            window.viewport_size(),
            scale,
            self.surface.radius,
            self.inset,
        );
        let rect = [geometry.left, geometry.top, geometry.right, geometry.bottom];
        let place = loof_style::popup_warp::Place {
            rect,
            origin: (at.0 * scale, at.1 * scale),
            pivot: (
                rect[0] + (rect[2] - rect[0]) * self.origin.0,
                rect[1] + (rect[3] - rect[1]) * self.origin.1,
            ),
            unit: scale,
        };
        let frame = motion.enter_frame(ARRIVAL_FROM, self.shift);
        let early = loof_style::popup_warp::Strip::at_each(
            &motion.enter.played(),
            place,
            frame.pose,
            frame.gone,
        );
        let seconds = (motion.enter_ms * (1. - ARRIVAL_FROM) / 1_000.).max(0.05);
        move |x: f32, y: f32| {
            let rest = (rect[0] + x * scale, rect[1] + y * scale);
            let from = early.place(rest);
            (
                (rest.0 - from.0) / scale / seconds,
                (rest.1 - from.1) / scale / seconds,
            )
        }
    }

    /// Does this popup enter and leave through its warp? Not once its glass failed to show
    /// its content in time: it then stands in place; nor for an exit that does not warp.
    fn funnels(&self) -> bool {
        self.funnel.is_some()
            && !self.over_failed
            && (self.closing.is_none() || self.motion.exit_act().warps())
    }

    /// One frame of the funnel: how much of the surface is gone into its origin, from the clock of
    /// the entrance (which starts when the glass first shows the content) or of the exit, then the
    /// glass warped so. True while it moves.
    fn advance_funnel(&mut self, window: &Window) -> bool {
        let Some(at) = self.funnel.filter(|_| self.funnels()) else {
            return false;
        };
        let motion = self.motion;
        let ms = |since: Instant| since.elapsed().as_secs_f32() * 1_000.;
        // The pose is played by the glass too: the zoom, the slide and the fade combine with the
        // warp, about the point they scale about, each component on its own range of the time.
        let act = if self.closing.is_some() {
            motion.exit_act()
        } else {
            motion.enter
        };
        let (frame, pivot) = match (self.closing, self.funnel_since) {
            (Some(since), _) => {
                let progress = entry_progress(ms(since), motion.exit_duration_ms());
                (motion.exit_frame(progress, self.exit_shift), self.origin)
            }
            (None, since) => {
                let progress = since.map_or(0., |since| {
                    entry_progress(ms(since), motion.enter_duration_ms())
                });
                if progress >= 1. {
                    if self.landed {
                        return false;
                    }
                    // In place: the window shows its own picture again, and the glass goes back
                    // under only once that picture has been presented. Both at once, the popup was
                    // seen through for a frame.
                    self.handback = self.handback.saturating_add(1);
                    window.request_animation_frame();
                    if self.handback > HANDBACK_FRAMES {
                        // A material that is not the pass's own comes in under the glass, which
                        // fades into it: the two never look quite the same.
                        if self.carrier_fades() && self.fading.is_none() {
                            self.fading = Some(Instant::now());
                            MATERIAL.with(|material| {
                                if let Ok(mut material) = material.try_borrow_mut()
                                    && let Some(material) = material[self.slot].as_mut()
                                {
                                    material.keep_carrier(true);
                                }
                            });
                            self.dress(window);
                        }
                        let left = self
                            .fading
                            .map_or(0., |since| 1. - (ms(since) / CARRIER_FADE_MS).min(1.));
                        if left > 0. {
                            MATERIAL.with(|material| {
                                if let Ok(mut material) = material.try_borrow_mut()
                                    && let Some(material) = material[self.slot].as_mut()
                                {
                                    material.set_carrier_opacity(left);
                                }
                            });
                            return true;
                        }
                        self.handback = 0;
                        self.landed = true;
                        if self.fading.take().is_some() {
                            // Faded out: the glass goes, unseen, and shows whole again after.
                            MATERIAL.with(|material| {
                                if let Ok(mut material) = material.try_borrow_mut()
                                    && let Some(material) = material[self.slot].as_mut()
                                {
                                    material.set_carrier_opacity(0.);
                                    material.keep_carrier(false);
                                }
                            });
                            self.dress(window);
                            self.leave_glass(false);
                            MATERIAL.with(|material| {
                                if let Ok(mut material) = material.try_borrow_mut()
                                    && let Some(material) = material[self.slot].as_mut()
                                {
                                    material.set_carrier_opacity(1.);
                                }
                            });
                        } else {
                            self.leave_glass(self.keeps_stage());
                            self.dress(window);
                        }
                        let surface = self.surface_size(window);
                        if self.body.is_none() {
                            self.body = self.liquid.as_ref().and_then(|liquid| {
                                PopupBody::new(
                                    liquid,
                                    surface,
                                    [self.surface.radius; 4],
                                    self.inset,
                                )
                            });
                        }
                        // The surface stops and its liquid goes on: each point of it at the
                        // speed the warp brought it in at, whatever the warp is made of.
                        let came = self.arrival(window, at);
                        if let Some(body) = &mut self.body {
                            body.land(came);
                        }
                        return false;
                    }
                    (Frame::REST, self.origin)
                } else {
                    (motion.enter_frame(progress, self.shift), self.origin)
                }
            }
        };
        let scale = window.scale_factor();
        let size = window.viewport_size();
        let geometry = material_geometry(size, scale, self.surface.radius, self.inset);
        let rect = [geometry.left, geometry.top, geometry.right, geometry.bottom];
        let place = loof_style::popup_warp::Place {
            rect,
            origin: (at.0 * scale, at.1 * scale),
            pivot: (
                rect[0] + (rect[2] - rect[0]) * pivot.0,
                rect[1] + (rect[3] - rect[1]) * pivot.1,
            ),
            unit: scale,
        };
        // The glass plays on a stage as wide as the warp reaches, beyond the window: the room it
        // needs on each side of it.
        let deform = act.played();
        let reach = deform.reach(place, act.slid() * scale, act.overshoot());
        let stage = [
            -reach[0],
            -reach[1],
            reach[2] - f32::from(size.width) * scale,
            reach[3] - f32::from(size.height) * scale,
        ]
        .map(|room| room.max(0.).ceil() as i32);
        let strip = loof_style::popup_warp::Strip::at_each(&deform, place, frame.pose, frame.gone);
        let warp = warp_of(&strip);
        let surface = self.surface;
        let mut shown_by_glass = None;
        MATERIAL.with(|material| {
            if let Ok(mut material) = material.try_borrow_mut()
                && let Some(material) = material[self.slot].as_mut()
            {
                material.set_warp(Some(warp));
                let (blur_radius, glass, tint) = carrier(&surface).unwrap_or((
                    surface.blur_radius,
                    crate::popup_theme::glass_on(&surface),
                    [0.; 4],
                ));
                let over = crate::material_surface::GlassOver {
                    tint,
                    content_lens: 0.,
                    content_tone: 0.,
                    content_on_top: true,
                };
                if self.closing.is_some() {
                    // Seen as it goes over: under the window until the content is in it.
                    material.set_over_when_shown(over);
                } else {
                    material.set_over(Some(over));
                }
                material.set_hill(None);
                if let Err(error) = material.set(
                    loof_style::Material::CustomGlass,
                    blur_radius,
                    surface.veil,
                    glass,
                    scale,
                    geometry,
                ) {
                    eprintln!("[loof-gpui-host] popup material not warped ({error})");
                }
                // Held out of sight since it was primed: its glass now draws only what the funnel
                // lets out.
                material.settle();
                shown_by_glass = material.content_shown();
                // A stage is never drawn without its warp, which a glass under its window does
                // not play.
                if material.over_raised() {
                    material.set_stage(Some(stage));
                }
            }
        });
        self.follow_glass_over(true, shown_by_glass, window);
        if self.over_failed {
            self.leave_glass(false);
            return false;
        }
        if self.carried && self.funnel_since.is_none() && self.closing.is_none() {
            let now = Instant::now();
            self.funnel_since = Some(now);
            // The clock of the entrance, for the liquid that feels it.
            self.opened = now;
        }
        // An entrance whose glass has not shown the content yet keeps the window's picture hidden;
        // one that never will (`over_failed`) has just been given it back by the handover.
        if !self.carried
            && self.closing.is_none()
            && let Some(hwnd) = crate::native::hwnd_of(window)
        {
            crate::content_bridge::hide_own_picture(hwnd, true);
        }
        // Handing back: the window's picture comes out under the glass that still shows it.
        if self.handback > 0
            && let Some(hwnd) = crate::native::hwnd_of(window)
        {
            crate::content_bridge::hide_own_picture(hwnd, false);
        }
        true
    }

    /// Does the content of this popup go into its glass while its body moves? Only on
    /// Custom Glass, the one material whose glass can be drawn over a window, with some depth.
    fn wants_glass_over(&self) -> bool {
        !self.over_failed
            && OUT_OF_GLASS.get() != self.id
            && self.depth > 0.
            && crate::materials::available(self.surface.material)
                == loof_style::Material::CustomGlass
    }

    /// The size of the surface in the window, logical px: the window less the room around it.
    fn surface_size(&self, window: &Window) -> (f32, f32) {
        let size = window.viewport_size();
        let [left, top, right, bottom] = self.inset;
        (
            (f32::from(size.width) - left - right).max(0.),
            (f32::from(size.height) - top - bottom).max(0.),
        )
    }

    /// The pose of the surface `t` s into its entry, or into its exit when `closing`, and the
    /// pose it is drawn with.
    fn pose_at(&self, closing: bool, t: f32) -> Pose {
        let motion = self.motion;
        let elapsed = t * 1_000.;
        if closing {
            let progress = entry_progress(elapsed, motion.exit_duration_ms());
            motion.exit_frame(progress, self.exit_shift).pose
        } else {
            // An entrance that moves nothing is over at once: no frame is asked for it.
            let progress = entry_progress(elapsed, motion.enter_duration_ms());
            motion.enter_frame(progress, self.shift).pose
        }
    }

    /// One frame of the liquid body: a step on the motion of this frame, then the outline the frame
    /// and the material follow. `pose` and `origin` are what the frame is drawn with. True while it
    /// moves. Without a body, nothing.
    fn advance_body(&mut self, window: &Window, pose: Pose, origin: (f32, f32)) -> bool {
        let (since, closing) = match self.closing {
            Some(since) => (since, true),
            None => (self.opened, false),
        };
        let clock = since.elapsed().as_secs_f32();
        let Some(mut body) = self.body.take() else {
            return false;
        };
        // The Launcher's card changes height with what it holds: its liquid follows.
        body.fit(
            self.surface_size(window),
            [self.surface.radius; 4],
            self.inset,
        );
        self.blow(window, &mut body);
        let moving = body.advance(clock, |t| self.pose_at(closing, t));
        let shown = body.active();
        {
            let paint = &mut *self.paint.borrow_mut();
            paint.on = shown;
            if shown {
                paint.hill.edge = crate::material_geometry::HillEdge::Top;
                paint.hill.heights.clear();
                let shape = paint.hill.body.get_or_insert_with(Default::default);
                body_shape(&mut body, shape);
            }
        }
        self.body = Some(body);
        self.follow_body(window, shown, pose, origin);
        moving
    }

    /// The gusts of Windy stir the liquid of the surface where they blow, as the pointer
    /// does: the surface samples the screen's one wind where it stands, along its long side, and is
    /// pushed from where the wind blows, as the Bar or the Dock beside it is at the same moment.
    /// Nothing without wind.
    fn blow(&mut self, window: &Window, body: &mut PopupBody) {
        let wind = self.surface.wind;
        if !wind.is_on() {
            self.wind_clock = None;
            return;
        }
        let gust = crate::wind_lean::Gust::over(wind, window);
        let now = gust.time;
        let dt = self
            .wind_clock
            .map_or(1. / 60., |last| (now - last).clamp(0., 0.05) as f32);
        self.wind_clock = Some(now);
        let (width, height) = body.size();
        let along_x = width >= height;
        let [left, top] = [self.inset[0], self.inset[1]];
        let middle = gust.point(left + 0.5 * width, top + 0.5 * height);
        let toward = wind.air(now, middle).dir;
        let breath = loof_style::windy::Breath::sample(
            if along_x { width } else { height },
            now.rem_euclid(loof_shell_native::wind::SHADER_PERIOD) as f32,
            along_x,
            toward,
            |x| {
                let at = if along_x {
                    gust.point(left + x, top + 0.5 * height)
                } else {
                    gust.point(left + 0.5 * width, top + x)
                };
                wind.stir_at(now, at)
            },
        );
        body.blow(&breath, dt);
    }

    /// Asks for the next frame of the wind over a liquid popup at rest, unless one is
    /// already asked for: the gust that comes next is met as it comes.
    fn schedule_wind_wake(&mut self, cx: &mut Context<Self>) {
        if self.wind_wake.is_some() {
            return;
        }
        self.wind_wake = Some(cx.spawn(async move |stage, cx| {
            gpui::Timer::after(WIND_FRAME).await;
            let _ = stage.update(cx, |stage, cx| {
                stage.wind_wake = None;
                cx.notify();
            });
        }));
    }

    /// The material takes the outline of the body while it shows, and its plain shape back once
    /// it is calm. While the body moves on Custom Glass, the glass is also drawn over the content:
    /// the content is seen through the liquid, and the glass then follows the pose the
    /// frame is drawn with, so that the two stay one.
    ///
    /// Once over, the glass keeps the content when the liquid rests, as the glass of a Bar or a
    /// Dock does: handed back to the window, the content was laid on the glass by Windows,
    /// whose composite is a shade darker than the glass's own, and the popup darkened as the
    /// liquid settled.
    fn follow_body(&mut self, window: &Window, shown: bool, pose: Pose, origin: (f32, f32)) {
        let over = (shown || self.over.is_some()) && self.wants_glass_over();
        if !shown && !self.bodied && self.over.is_none() {
            return;
        }
        let scale = window.scale_factor();
        // The glass over the content follows the pose; under it, it stays where it was. The frame
        // painted along the body goes where its glass goes.
        let zoom = if over { pose.scale } else { 1. };
        self.paint.borrow_mut().pose = over.then_some(crate::liquid_skin::Pose {
            scale: pose.scale.max(MIN_PAINT_SCALE),
            origin,
            offset: pose.offset,
        });
        if shown {
            let paint = self.paint.borrow();
            let Some(source) = paint.hill.body.as_ref() else {
                return;
            };
            self.glass.edge = crate::material_geometry::HillEdge::Top;
            self.glass.heights.clear();
            let out = self.glass.body.get_or_insert_with(Default::default);
            crate::liquid_skin::body_in_pixels(
                source,
                scale * zoom,
                self.inset,
                crate::material_geometry::HillEdge::Top,
                out,
            );
        }
        self.bodied = shown;
        let size = window.viewport_size();
        let geometry = if over {
            posed_geometry(size, scale, self.surface.radius, self.inset, pose, origin)
        } else {
            material_geometry(size, scale, self.surface.radius, self.inset)
        };
        let surface = self.surface;
        let hill = shown.then_some(&self.glass);
        let glass_over = over.then_some(crate::material_surface::GlassOver {
            // The content brings its own background: nothing is laid under it.
            tint: [0.; 4],
            content_lens: self.depth,
            content_tone: 0.,
            content_on_top: true,
        });
        // The glass goes back under the content (the glass log says when): only when it
        // can no longer be over it, never because the liquid rests.
        if !over && self.over.is_some() {
            loof_shell_native::glass_log::line(&format!(
                "popup {} glass back under its content after {} ms",
                self.id,
                self.opened.elapsed().as_millis()
            ));
        }
        let mut shown_by_glass = None;
        // As the Dock does each frame: the shape of the material, set from the frame.
        MATERIAL.with(|material| {
            if let Ok(mut material) = material.try_borrow_mut()
                && let Some(material) = material[self.slot].as_mut()
                && surface.material != loof_style::Material::Off
            {
                match glass_over {
                    // Under the window until the content is in it: never without its material.
                    Some(over) => material.set_over_when_shown(over),
                    None => material.set_over(None),
                }
                material.set_hill(hill);
                if let Err(error) = material.set(
                    surface.material,
                    surface.blur_radius,
                    surface.veil,
                    crate::popup_theme::glass_on(&surface),
                    scale,
                    geometry,
                ) {
                    eprintln!("[loof-gpui-host] popup material not shaped by its liquid ({error})");
                }
                shown_by_glass = material.content_shown();
            }
        });
        self.follow_glass_over(over, shown_by_glass, window);
    }

    /// Who shows the content in this frame: the glass, once it has drawn an image of this
    /// showing, or the window as always. The glass keeps the content only while it keeps up with
    /// what the window draws: a glass that stays on one image is given up for this popup, and the
    /// window shows its own picture again (see [`Handover`]).
    fn follow_glass_over(&mut self, over: bool, shown_by_glass: Option<u64>, window: &Window) {
        let was = self.carried;
        let hwnd = crate::native::hwnd_of(window);
        let mut carries = false;
        if over {
            let now = Instant::now();
            let stats = hwnd.map(crate::content_bridge::stats).unwrap_or_default();
            let published = stats.copied;
            let handover = self
                .over
                .get_or_insert_with(|| Handover::new(now, published));
            match handover.step(now, shown_by_glass, published) {
                Shows::Window => {}
                Shows::Glass => carries = true,
                Shows::Nobody => {
                    eprintln!(
                        "[loof-gpui-host] popup content taken back from its glass: no new image of it drawn in {} frames ({} published and {} drawn since it went over; {} copies left busy, {} failed since the window opened)",
                        handover.waited,
                        published.saturating_sub(handover.first.saturating_sub(1)),
                        handover
                            .drawn
                            .saturating_sub(handover.first.saturating_sub(1)),
                        stats.busy,
                        stats.failed,
                    );
                    self.over_failed = true;
                }
            }
        } else {
            self.over = None;
        }
        self.carried = carries;
        if let Some(hwnd) = hwnd {
            crate::content_bridge::hide_own_picture(hwnd, carries);
        }
        // The window's picture comes back with its next present: one is asked for.
        if was && !carries {
            window.request_animation_frame();
        }
    }
}

/// How long a popup's glass may stay on one image of its content while the popup draws new ones,
/// before the content is left out of it for the rest of the popup's life: this long, and
/// [`OVER_FRAMES`] frames of the popup. Both: a frame that took long is not a glass that lags.
const OVER_GRACE: Duration = Duration::from_millis(200);
const OVER_FRAMES: u32 = 12;

/// The passing of a popup's content between its window and its glass, while the glass is over it.
/// The window draws and publishes an image at each frame; the glass shows the content only
/// once it has drawn an image published since it went over it (never one of an earlier showing),
/// and only while it goes on drawing the new ones. Otherwise what is seen would be an old image of
/// the content: a first frame of the entry, almost transparent, held for as long as the body moves.
#[derive(Clone, Copy, Debug)]
struct Handover {
    /// The first image published since the glass went over the content.
    first: u64,
    /// The newest image the glass was seen to show, since when, and for how many frames of the
    /// popup it has shown no newer one.
    drawn: u64,
    fresh: Instant,
    waited: u32,
}

/// Who shows the content of a popup whose glass is over it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shows {
    /// The window, as always: the glass has drawn nothing of this showing yet.
    Window,
    /// The glass: the window's own picture is hidden.
    Glass,
    /// The glass does not keep up: the window takes its content back for good.
    Nobody,
}

impl Handover {
    /// The glass goes over the content at `now`, `published` images after the window's first.
    fn new(now: Instant, published: u64) -> Self {
        Self {
            first: published + 1,
            drawn: published,
            fresh: now,
            waited: 0,
        }
    }

    /// One frame of the popup: the glass shows the image `shown` of its content, or none, and the
    /// window has `published` images in all.
    fn step(&mut self, now: Instant, shown: Option<u64>, published: u64) -> Shows {
        match shown {
            Some(shown) if shown > self.drawn => {
                self.drawn = shown;
                self.fresh = now;
                self.waited = 0;
            }
            // Nothing newer to draw than the image of this showing it shows: the glass is up to
            // date, as at rest, when the window draws nothing new.
            Some(shown) if shown >= self.first && published <= shown => {
                self.fresh = now;
                self.waited = 0;
            }
            _ => self.waited += 1,
        }
        if self.waited >= OVER_FRAMES && now.duration_since(self.fresh) >= OVER_GRACE {
            Shows::Nobody
        } else if shown.is_some() && self.drawn >= self.first {
            Shows::Glass
        } else {
            Shows::Window
        }
    }
}

/// [`material_geometry`] at `pose`, zoomed around `origin` (a fraction of the surface) and slid,
/// as the frame's content is drawn: the glass over the content follows it.
fn posed_geometry(
    size: gpui::Size<Pixels>,
    scale: f32,
    radius: f32,
    inset: [f32; 4],
    pose: Pose,
    origin: (f32, f32),
) -> crate::material_geometry::GlassGeometry {
    let [left, top, right, bottom] = inset;
    let (right, bottom) = (
        f32::from(size.width) - right,
        f32::from(size.height) - bottom,
    );
    let pivot = (
        left + (right - left) * origin.0,
        top + (bottom - top) * origin.1,
    );
    let place = |x: f32, pivot: f32, offset: f32| pivot + (x - pivot) * pose.scale + offset;
    let radius = radius * pose.scale * scale;
    crate::material_geometry::GlassGeometry {
        left: (place(left, pivot.0, pose.offset.0) * scale).round(),
        top: (place(top, pivot.1, pose.offset.1) * scale).round(),
        right: (place(right, pivot.0, pose.offset.0) * scale).round(),
        bottom: (place(bottom, pivot.1, pose.offset.1) * scale).round(),
        radius_top_left: radius,
        radius_top_right: radius,
        radius_bottom_right: radius,
        radius_bottom_left: radius,
    }
}

/// The outline and the depth of `body` for the glass and the frame, logical px of the surface.
fn body_shape(body: &mut PopupBody, shape: &mut crate::material_geometry::BodyShape) {
    shape.reach = body.reach();
    shape.optics = body.optics();
    let body = body.body_mut();
    body.outline_into(&mut shape.ring);
    body.thickness_into(&mut shape.thickness);
    let (cols, rows, origin, cell) = body.grid();
    shape.grid = (cols as u32, rows as u32);
    shape.origin = origin;
    shape.cell = cell;
}

/// Full-screen application in the foreground, or end of it: the hidden material of the popups
/// reapplies its capture rule.
pub fn follow_saving() {
    for slot in 0..SLOTS {
        if shown(slot) != 0 {
            continue;
        }
        MATERIAL.with(|material| {
            if let Ok(mut material) = material.try_borrow_mut()
                && let Some(material) = material[slot].as_mut()
            {
                let _ = material.conceal();
            }
        });
    }
}

/// How many frames the glass stays over a popup after its window got its own picture back at the
/// end of a warped entrance: the time for that picture to be presented.
const HANDBACK_FRAMES: u8 = 2;

/// How long the glass that carried a warp takes to fade into the popup's real material, ms.
const CARRIER_FADE_MS: f32 = 120.;

/// How far into a warped entrance the surface is taken to have started from, for the speed it
/// lands at: right at its start a warp has the whole surface in one point.
const ARRIVAL_FROM: f32 = 0.1;

/// Hides the popup window of `slot` and its material, outside any GPUI update, unless a popup took
/// it back in the meantime.
fn conceal_host(host: Host, slot: usize) {
    if shown(slot) != 0 {
        return;
    }
    crate::content_bridge::hide_own_picture(host.hwnd, false);
    MATERIAL.with(|material| {
        if let Ok(mut material) = material.try_borrow_mut()
            && let Some(material) = material[slot].as_mut()
        {
            // Hidden first: a glass leaving its funnel is not seen back in place.
            let _ = material.conceal();
            material.set_stage(None);
            material.set_warp(None);
            material.set_over(None);
            material.settle();
        }
    });
    crate::native::hide_popup(host.hwnd);
}

impl Render for Stage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _span = crate::frame_trace::span("render popup");
        // Before its content renders: the content takes the ink of this popup's surface.
        crate::popup_theme::draw_on(KINDS.get()[self.slot].unwrap_or_default());
        let Some(content) = self.content.clone() else {
            if std::mem::take(&mut self.hide_pending) {
                let slot = self.slot;
                window.on_next_frame(move |_, cx| {
                    // Outside the current update, like any Win32 command on the window.
                    cx.spawn(async move |_| {
                        if let Some(host) = host_at(slot) {
                            conceal_host(host, slot);
                        }
                    })
                    .detach();
                });
                window.request_animation_frame();
            }
            return div().size_full();
        };
        if self.entry_pending {
            if revealed(self.slot) == self.id {
                self.begin_entry(window);
            } else {
                // Not yet displayed in place: nothing shows, the entry waits.
                self.opened = Instant::now();
                return div().size_full();
            }
        } else if self.material_held {
            self.release_material();
        }
        // The surface as the Theme has it now, not as it was when the popup opened: a popup shown
        // while its Theme changes (a sample for the editor) has its material set anew from the
        // Theme, and its liquid and its warp would otherwise put the old one back.
        // Not while the open popups are being changed: the next frame reads it.
        let free = OPEN.with(|open| open.try_borrow().is_ok());
        if free && let Some(kind) = KINDS.get()[self.slot] {
            self.surface = surface_at(self.slot, kind);
        }
        let motion = self.motion;
        let elapsed = |since: Instant| since.elapsed().as_secs_f32() * 1_000.;
        let (pose, origin, progress) = match self.closing {
            Some(since) => {
                let progress = entry_progress(elapsed(since), motion.exit_duration_ms());
                let pose = motion.exit_frame(progress, self.exit_shift).pose;
                (pose, self.origin, progress)
            }
            None => {
                // An entrance that moves nothing is over at once: no frame is asked for it.
                let progress = entry_progress(elapsed(self.opened), motion.enter_duration_ms());
                let pose = motion.enter_frame(progress, self.shift).pose;
                (pose, self.origin, progress)
            }
        };
        // Through its funnel, the frame is drawn in place and the glass warps it.
        let funnelling = self.advance_funnel(window);
        let (pose, progress) = if self.funnels() {
            let moving = funnelling && self.closing.is_none();
            (Pose::REST, if moving { 0. } else { progress })
        } else {
            (pose, progress)
        };
        // A warp is drawn on a calm surface: the liquid waits for the popup to land.
        let sloshing = !funnelling && self.advance_body(window, pose, origin);
        if progress < 1. || sloshing || funnelling {
            window.request_animation_frame();
        } else if self.body.is_some() && self.surface.wind.is_on() {
            // A liquid popup at rest under the wind of Windy: looked at 30 times a second,
            // so that a gust stirs it as it comes.
            self.schedule_wind_wake(cx);
        }
        set_staged(
            self.slot,
            Some(Staged {
                id: self.id,
                pose,
                origin,
                animating: progress < 1.,
                inset: self.inset,
            }),
        );
        // The frame's background and border are painted along the body while it moves: the
        // content leaves them out (`plain_frame_on`).
        let skinned = self.paint.borrow().on;
        SKINNED.set(skinned);
        let surface = self.surface;
        let skin = skinned.then(|| {
            let color = crate::dock_theme::color;
            let [top, right, bottom, left] = surface.border_width;
            div()
                .absolute()
                .top(px(top))
                .right(px(right))
                .bottom(px(bottom))
                .left(px(left))
                .child(crate::liquid_skin::skin(
                    Rc::clone(&self.paint),
                    [surface.radius; 4],
                    surface.border_width,
                    Some(color(surface.background)),
                    color(surface.border),
                ))
        });
        let [left, top, right, bottom] = self.inset;
        // Pick: the outlines of the popup's parts, and its clicks, above the content. Not
        // for a popup that leaves: its level's parts are the ones of the popup open there.
        let leaving = self.closing.is_some();
        let pick = (!leaving)
            .then(|| {
                crate::pick::layer(
                    &surface_name(level_of(self.slot)),
                    untargeted_link().unwrap_or_else(|| std::sync::mpsc::channel().0),
                )
            })
            .flatten();
        // A popup that leaves takes no pointer: it may still be under the one that replaced
        // it, and none of its rows acts any more.
        let shield = leaving.then(|| div().absolute().top_0().left_0().size_full().occlude());
        // While the glass shows the content, its fade is the glass's: the material fades as a
        // whole, content included, so the content is drawn opaque for it.
        let opacity = if self.carried { 1. } else { pose.opacity };
        // The pointer disturbs the liquid where it goes: read before the content takes it.
        let sweeps = self.body.is_some().then(|| {
            let stage = cx.entity().downgrade();
            gpui::canvas(
                |_, _, _| (),
                move |_, (), window, _| {
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                        if phase == gpui::DispatchPhase::Capture {
                            let _ = stage
                                .update(cx, |stage, cx| stage.pointer_moved(event.position, cx));
                        }
                    });
                },
            )
            .absolute()
            .size_full()
        });
        div()
            .size_full()
            .pl(px(left))
            .pt(px(top))
            .pr(px(right))
            .pb(px(bottom))
            .opacity(opacity)
            .child(crate::dock::Transformed::around(
                div().relative().size_full().children(skin).child(content),
                pose.scale.max(MIN_PAINT_SCALE),
                origin,
                pose.offset,
            ))
            .children(sweeps)
            .children(pick)
            .children(shield)
    }
}

/// The content of the popup shown in `window` moved by `delta` px (right and down) under `at`, a
/// point of the window, over a band `span` px wide: a list that scrolls, a page that slides.
/// Over a liquid popup, the liquid it lies on is dragged along and what is seen through it ripples.
/// Nothing in any other window, or where the popup is not liquid.
///
/// May be called from an event or from the content's render: the stage hears of it once the frame
/// is drawn, so that it can ask for the next one.
pub fn content_moved(
    window: &Window,
    cx: &mut App,
    at: Point<Pixels>,
    delta: (f32, f32),
    span: f32,
) {
    window.defer(cx, move |window, cx| {
        if let Some(stage) = window.root::<Stage>().flatten() {
            stage.update(cx, |stage, cx| stage.content_moved(at, delta, span, cx));
        }
    });
}

/// The name Pick gives the surface of the popup window of `level`.
fn surface_name(level: usize) -> String {
    format!("popup:{level}")
}

/// The level and the surface of the popup the window `window` shows; `None` for any other window.
fn stage_of(window: &Window) -> Option<(usize, crate::popup_theme::Kind)> {
    let id = window.window_handle().window_id();
    let slot =
        (0..SLOTS).find(|&slot| host_at(slot).is_some_and(|h| h.window.window_id() == id))?;
    // A popup that leaves has no parts left to pick: those of its level are its replacement's.
    if LEAVING.get()[slot] {
        return None;
    }
    Some((level_of(slot), KINDS.get()[slot]?))
}

/// The registry nodes of a popup surface, as Pick tags them: the surface, its frame, its background
/// and its items.
struct Nodes {
    surface: &'static str,
    frame: &'static str,
    background: &'static str,
    items: &'static str,
}

fn nodes(kind: crate::popup_theme::Kind) -> Nodes {
    use crate::popup_theme::Kind;
    match kind {
        Kind::Flyout => Nodes {
            surface: "surfaces.flyout",
            frame: "surfaces.flyout.frame",
            background: "surfaces.flyout.background",
            items: "surfaces.flyout.items",
        },
        Kind::Panel => Nodes {
            surface: "surfaces.panel",
            frame: "surfaces.panel.frame",
            background: "surfaces.panel.background",
            items: "surfaces.panel.items",
        },
        Kind::Overlay => Nodes {
            surface: "surfaces.overlay",
            frame: "surfaces.overlay.frame",
            background: "surfaces.overlay.background",
            items: "surfaces.overlay.items",
        },
    }
}

/// Every registry node a popup tags with Pick, for the coverage gate.
#[cfg(test)]
pub(crate) fn tagged_nodes() -> Vec<&'static str> {
    use crate::popup_theme::Kind;
    [Kind::Flyout, Kind::Panel, Kind::Overlay]
        .into_iter()
        .flat_map(|kind| {
            let nodes = nodes(kind);
            [nodes.surface, nodes.frame, nodes.background, nodes.items]
        })
        .collect()
}

/// A box that tags its parent for Pick, in the surface of the popup window it is drawn in; in no
/// other window (a view of a popup drawn elsewhere, a capture, has no surface to be picked in).
/// `None` while Pick is off. `spot` reads the surface the window shows.
fn tag(
    spot: impl Fn(crate::popup_theme::Kind) -> crate::pick::Spot + 'static,
) -> Option<impl IntoElement> {
    crate::pick::active().then(|| {
        gpui::canvas(
            move |bounds, window, _| {
                let Some((level, kind)) = stage_of(window) else {
                    return;
                };
                crate::pick::record(
                    &surface_name(level),
                    crate::pick::Spot {
                        bounds,
                        ..spot(kind)
                    },
                );
            },
            |_, (), _, _| {},
        )
        .absolute()
        .left_0()
        .top_0()
        .size_full()
    })
}

/// The frame of a popup for Pick: the surface its window shows, its border band and what shows inside
/// it.
fn tag_frame(surface: crate::popup_theme::Surface) -> Option<impl IntoElement> {
    tag(move |kind| {
        let nodes = nodes(kind);
        crate::pick::Spot::new(nodes.surface, None)
            .framed(
                nodes.frame,
                surface.widest_border_width().max(3.),
                nodes.background,
            )
            .rounded(surface.radius)
    })
}

/// An item of a popup (a row, a tile, a button) for Pick, of the surface its window shows.
fn tag_item(radius: f32) -> Option<impl IntoElement> {
    tag(move |kind| crate::pick::Spot::new(nodes(kind).items, None).rounded(radius))
}

/// Origin of the motion (fraction of the bounds), where the slides of a placed popup come from and
/// go to, and how it enters and leaves.
#[derive(Clone, Copy)]
struct Placement {
    origin: (f32, f32),
    shift: (f32, f32),
    exit_shift: (f32, f32),
    motion: Score,
    /// The liquid its material is made of, see [`Stage::liquid`].
    liquid: Option<PopupLiquid>,
    /// The room its window leaves around it for the liquid, see [`Stage::inset`].
    inset: [f32; 4],
    /// The surface the popup is drawn on: its kind's, or the Launcher's over it.
    surface: crate::popup_theme::Surface,
    /// The point of its warp, see [`Stage::funnel`].
    funnel: Option<(f32, f32)>,
}

/// `strip` as the glass pass draws it.
fn warp_of(strip: &loof_style::popup_warp::Strip) -> crate::material_geometry::Warp {
    crate::material_geometry::Warp {
        side: strip.side.code(),
        profile: strip.profile,
        rect: strip.rect,
        origin: strip.origin,
        near: strip.near,
        far: strip.far,
        neck: [strip.neck.0, strip.neck.1],
        wave: strip.wave,
        fold: strip.fold,
        inverse: strip.inverse,
        pivot: [strip.pivot.0, strip.pivot.1],
        placed: [strip.placed.0, strip.placed.1],
        opacity: strip.opacity,
        // Filled in by the surface when its window is a stage.
        stage: [0.; 2],
    }
}

/// Prepares the material of `surface` under the window set hidden at `bounds`, the surface `inset`
/// inside it: shape, capture, then last capture redrawn in the background. Outside a GPUI update:
/// the capture subscription and the exclusion can run a nested Win32 loop.
/// What carries the popup of `surface` while it plays a warp: see [`crate::materials::carrier`].
fn carrier(
    surface: &crate::popup_theme::Surface,
) -> Option<(f32, crate::material_surface::GlassProbeSettings, [f32; 4])> {
    crate::materials::carrier(
        surface.material,
        surface.blur_radius,
        surface.veil,
        crate::popup_theme::glass_on(surface),
    )
}

/// `warped`: the popup enters through a warp, so what is prepared is the glass that carries it.
fn prime_material(
    host: Host,
    slot: usize,
    surface: &crate::popup_theme::Surface,
    bounds: Bounds<Pixels>,
    inset: [f32; 4],
    warped: bool,
) {
    let scale = crate::native::scale_at(bounds.origin);
    let geometry = material_geometry(bounds.size, scale, surface.radius, inset);
    MATERIAL.with(|slots| {
        let Ok(mut slots) = slots.try_borrow_mut() else {
            return;
        };
        let made = &mut slots[slot];
        if made.is_none() {
            match crate::materials::Surface::new(host.hwnd) {
                Ok(material) => *made = Some(material),
                Err(error) => {
                    eprintln!("[loof-gpui-host] popup material unavailable ({error})");
                    return;
                }
            }
        }
        let Some(material) = made.as_mut() else {
            return;
        };
        // The liquid of the last popup no longer shapes it.
        material.set_hill(None);
        let result = match carrier(surface).filter(|_| warped) {
            Some((blur_radius, glass, _)) => material.set(
                loof_style::Material::CustomGlass,
                blur_radius,
                surface.veil,
                glass,
                scale,
                geometry,
            ),
            None if surface.material == loof_style::Material::Off => material.conceal(),
            None => material.set(
                surface.material,
                surface.blur_radius,
                surface.veil,
                crate::popup_theme::glass_on(surface),
                scale,
                geometry,
            ),
        };
        if let Err(error) = result {
            eprintln!("[loof-gpui-host] popup material not prepared ({error})");
        }
        material.prime();
    });
}

/// Does the material of the popup window of `slot` have its image?
fn material_ready(slot: usize) -> bool {
    MATERIAL.with(|material| {
        material.try_borrow().ok().is_none_or(|material| {
            material[slot]
                .as_ref()
                .is_none_or(crate::materials::Surface::is_ready)
        })
    })
}

/// Does a popup of `owner` take the window of `old`, the popup open at its level, at once, with no
/// exit for `old`? When it comes from the same trigger (a view opened again at a new place or with
/// a new content), when `old` has no exit to play, or when `old` is not on screen yet (`revealed`:
/// the popup its window shows ready). Otherwise it enters in a window of its own while `old`
/// plays its whole exit.
fn replaced_in_place(old: &Open, owner: &str, revealed: u64) -> bool {
    old.owner == owner || exit_delay(old.exit_ms).is_none() || revealed != old.id
}

/// Popups taken from their levels, each with its level.
type Taken = Vec<(usize, Open)>;

/// Puts `popup` at `level` of `open`. `beside`: the popup open there leaves with its exit, and what
/// was stacked on it with theirs, returned first; otherwise only what was stacked on it is taken,
/// returned second, to be hidden at once (the popup it replaces is gone with its window).
fn take_place(
    open: &mut [Option<Open>; LEVELS],
    level: usize,
    popup: Open,
    beside: bool,
) -> (Taken, Taken) {
    let from = if beside { level } else { level + 1 };
    let taken: Taken = (from..LEVELS)
        .filter_map(|above| open[above].take().map(|gone| (above, gone)))
        .collect();
    open[level] = Some(popup);
    if beside {
        (taken, Vec::new())
    } else {
        (Vec::new(), taken)
    }
}

/// The slot a popup opening at `level` beside the window `leaving` (the one the popup it replaces
/// leaves in, if any) is shown in: a free window of the level that already exists, the first one
/// first, else a new one, else the first busy one, whose exit is cut. `busy`: the window shows a
/// popup, open or leaving; `made`: the window exists.
fn choose_slot(
    level: usize,
    leaving: Option<usize>,
    busy: impl Fn(usize) -> bool,
    made: impl Fn(usize) -> bool,
) -> usize {
    let candidates = || slots_of(level).filter(|&slot| Some(slot) != leaving);
    candidates()
        .find(|&slot| made(slot) && !busy(slot))
        .or_else(|| candidates().find(|&slot| !made(slot)))
        .or_else(|| candidates().next())
        .unwrap_or(level)
}

/// Opens `bounds` in the surface `kind` with the view built by `build` (which receives the id of
/// the popup), replacing the open popup and its child. `trigger`: the screen point of the trigger,
/// where the entry starts.
pub fn open_popup<V: Render + 'static>(
    cx: &mut App,
    owner: String,
    kind: crate::popup_theme::Kind,
    bounds: Bounds<Pixels>,
    trigger: Option<Point<Pixels>>,
    build: impl FnOnce(u64, &mut Context<V>) -> V + 'static,
) {
    open_popup_with(cx, owner, kind, bounds, trigger, true, build);
}

/// Like `open_popup`; without `activate`, the popup is displayed without taking the keyboard:
/// opened in the middle of a mouse gesture, it does not take it away from the window that follows
/// it.
pub fn open_popup_with<V: Render + 'static>(
    cx: &mut App,
    owner: String,
    kind: crate::popup_theme::Kind,
    bounds: Bounds<Pixels>,
    trigger: Option<Point<Pixels>>,
    activate: bool,
    build: impl FnOnce(u64, &mut Context<V>) -> V + 'static,
) {
    open_at_level(
        cx, PARENT, owner, kind, bounds, trigger, activate, false, build,
    );
}

/// Like [`open_popup`], but stacked over the open popup, which stays open underneath; with no open
/// popup it opens as an ordinary popup. It replaces the child already open.
pub fn open_child<V: Render + 'static>(
    cx: &mut App,
    owner: String,
    kind: crate::popup_theme::Kind,
    bounds: Bounds<Pixels>,
    trigger: Option<Point<Pixels>>,
    build: impl FnOnce(u64, &mut Context<V>) -> V + 'static,
) {
    let level = if is_open() { CHILD } else { PARENT };
    open_at_level(cx, level, owner, kind, bounds, trigger, true, false, build);
}

#[allow(clippy::too_many_arguments)]
fn open_at_level<V: Render + 'static>(
    cx: &mut App,
    level: usize,
    owner: String,
    kind: crate::popup_theme::Kind,
    bounds: Bounds<Pixels>,
    trigger: Option<Point<Pixels>>,
    activate: bool,
    still: bool,
    build: impl FnOnce(u64, &mut Context<V>) -> V + 'static,
) {
    // A sample for the editor opens only while it is still wanted and nothing the user opened
    // holds the place; it takes neither the foreground nor the keyboard.
    let held = crate::carve_sample::is_sample_owner(&owner);
    let sample = held.then(|| crate::carve_sample::kind_of(kind, &owner));
    if sample.is_some_and(|sample| level != PARENT || !crate::carve_sample::accepts(sample)) {
        return;
    }
    let activate = activate && !held;
    let theme = crate::popup_theme::current();
    let surface = surface_of(&theme, kind, &owner);
    // `still`: a submenu does not animate, whatever the Effect says.
    let reduced = still || crate::materials::reduced_motion();
    let motion = still_if_reduced(theme.motion(kind), reduced);
    let liquid = liquid_if_moving(theme.liquid(kind), reduced);
    let size = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    // A liquid surface gets room around it in its window, where the screen leaves some.
    let inset = match liquid {
        Some(_) => liquid_inset(
            bounds,
            crate::native::monitor_at(bounds.center()),
            PopupBody::window_margin(&Tuning::DEFAULT, size, [surface.radius; 4]),
        ),
        None => [0.; 4],
    };
    let window_bounds = grown(bounds, inset);
    let local = |at: Point<Pixels>| {
        (
            f32::from(at.x - bounds.origin.x),
            f32::from(at.y - bounds.origin.y),
        )
    };
    // The origin of the motion: the trigger (an Overlay has none: its center), the pointer
    // or one of nine points of the popup.
    let trigger_at = trigger
        .filter(|_| kind != crate::popup_theme::Kind::Overlay)
        .map(local);
    let origin = motion.origin.local(
        size,
        trigger_at,
        crate::native::cursor_position().map(local),
    );
    // What a pose cannot draw is played by the glass pass, which draws the content of its
    // window, whatever the material of the popup (`materials::carrier`), from the origin.
    let funnel = (motion.warps() && motion.enters() && carrier(&surface).is_some())
        .then_some((origin.0 + inset[0], origin.1 + inset[1]));
    let warped = funnel.is_some();
    // Elsewhere the pose alone plays, and a popup that would have come out of its origin zooms
    // from it instead.
    let motion = if warped { motion } else { motion.posed() };
    let placement = Placement {
        origin: if size.0 > 0. && size.1 > 0. {
            (origin.0 / size.0, origin.1 / size.1)
        } else {
            (0.5, 0.5)
        },
        shift: entry_shift(origin, size, motion.enter.slid()),
        exit_shift: entry_shift(origin, size, motion.exit_act().slid()),
        motion,
        liquid,
        inset,
        surface,
        funnel,
    };
    let exit_ms = motion.exit_duration_ms();
    let enters = motion.enters();
    // The popup open at this level, if any, and whether the new one takes its window at once.
    let replaced = OPEN.with_borrow(|open| {
        open[level]
            .as_ref()
            .map(|old| (old.slot, replaced_in_place(old, &owner, revealed(old.slot))))
    });
    let slot = match replaced {
        Some((slot, true)) => slot,
        replaced => choose_slot(
            level,
            replaced.map(|(slot, _)| slot),
            |slot| shown(slot) != 0,
            |slot| host_at(slot).is_some(),
        ),
    };
    let Some(host) = host(cx, slot) else {
        return;
    };
    let beside = matches!(replaced, Some((_, false)));
    let id = NEXT.with(|next| next.replace(next.get() + 1));
    set_launcher(slot, crate::launcher::is_owner(&owner));
    // In place, the open popup goes without an exit: its content is gone from this frame (nothing
    // is drawn before the next one is shown), and what was stacked on it does not outlive it.
    // Beside it, it leaves with its exit, and what was stacked on it with theirs, while the
    // new one enters over them.
    let popup = Open {
        id,
        owner,
        slot,
        hwnd: host.hwnd,
        exit_ms,
        pinned: crate::pick::active(),
        held,
    };
    let (leaving, orphans) = OPEN.with_borrow_mut(|open| take_place(open, level, popup, beside));
    if let Some(sample) = sample {
        crate::carve_sample::opened(id, sample);
    }
    crate::native::follow_outside_clicks(true);
    for (_, orphan) in orphans {
        if let Some(above_host) = host_at(orphan.slot) {
            let _ = above_host
                .window
                .update(cx, |stage, _, cx| stage.hide(orphan.id, cx));
        }
    }
    EDITING.set(0);
    for (_, gone) in leaving {
        close_level(cx, gone);
    }
    set_revealed(slot, 0);
    let _ = host.window.update(cx, |stage, _, cx| {
        let content = cx.new(|cx| build(id, cx));
        stage.show(id, kind, content.into(), placement);
        cx.notify();
    });
    // Hidden, set, material prepared and drawn, then displayed: content and material start
    // together. Win32 calls are made outside any app update: Windows answers them
    // with synchronous messages (size, activation) that GPUI would otherwise lose.
    cx.spawn(async move |cx| {
        if crate::native::is_visible(host.hwnd) {
            MATERIAL.with(|material| {
                if let Ok(mut material) = material.try_borrow_mut()
                    && let Some(material) = material[slot].as_mut()
                {
                    let _ = material.conceal();
                }
            });
            hide_for_replacement(host.hwnd, || crate::native::hide_window(host.hwnd));
        }
        crate::native::place_window_at(host.hwnd, window_bounds, false);
        let started = Instant::now();
        prime_material(host, slot, &surface, window_bounds, inset, warped);
        // Out of sight until the entrance starts on it, with the content's first frame.
        if enters {
            MATERIAL.with(|material| {
                if let Ok(material) = material.try_borrow()
                    && let Some(material) = material[slot].as_ref()
                {
                    material.hold();
                }
            });
        }
        let primed = started.elapsed();
        let deadline = Instant::now() + MATERIAL_WAIT;
        loop {
            if shown(slot) != id {
                return;
            }
            if material_ready(slot) || Instant::now() >= deadline {
                break;
            }
            Timer::after(Duration::from_millis(4)).await;
        }
        // A popup that waits for its material shows late: say where the time went.
        if started.elapsed() > SLOW_OPENING {
            eprintln!(
                "[loof-gpui-host] popup material slow to open: prepared in {} ms, first image after {} ms",
                primed.as_millis(),
                started.elapsed().as_millis()
            );
        }
        // Shown last, at the top of the topmost windows: over a popup that still leaves.
        crate::native::place_window_at(host.hwnd, window_bounds, true);
        // The displayed window really joins the capture exclusion (see `materials::Surface`).
        if let Err(error) = crate::capture::refresh_window_exclusions() {
            eprintln!("[loof-gpui-host] popup capture exclusion not refreshed ({error})");
        }
        set_revealed(slot, id);
        let _ = cx.update(|cx| host.window.update(cx, |_, window, _| window.refresh()));
        // Without the foreground the popup gets no key: the pointer still works, and a click on it
        // activates it (Windows' own rule), so this only says why a key did nothing.
        if activate && !crate::native::activate_popup(host.hwnd) {
            eprintln!("[loof-gpui-host] popup not given the foreground: keys will not reach it");
        }
    })
    .detach();
}

/// The popup `id`, shown at some level, now covers `bounds`: a view whose content changed height
/// (the Launcher, as the list under its field grows and shrinks). Its window and its material follow.
/// Called outside any GPUI update, as the opening is: Windows answers a resize with synchronous
/// messages that GPUI would lose otherwise. A popup that is gone, or not shown yet, is left alone:
/// the answer says whether it was resized.
pub fn resize(id: u64, kind: crate::popup_theme::Kind, bounds: Bounds<Pixels>) -> bool {
    // A popup that leaves is not placed again: that would put it back over the one that replaced it.
    if !is_open_id(id) {
        return false;
    }
    let Some((slot, host)) = (0..SLOTS)
        .find(|&slot| shown(slot) == id && revealed(slot) == id)
        .and_then(|slot| host_at(slot).map(|host| (slot, host)))
    else {
        return false;
    };
    let surface = surface_at(slot, kind);
    // The window keeps the room it left around the surface for the liquid.
    let inset = inset_at(slot);
    let bounds = grown(bounds, inset);
    crate::native::place_window_at(host.hwnd, bounds, true);
    let scale = crate::native::scale_at(bounds.origin);
    let geometry = material_geometry(bounds.size, scale, surface.radius, inset);
    MATERIAL.with(|slots| {
        let Ok(mut slots) = slots.try_borrow_mut() else {
            return;
        };
        let Some(material) = slots[slot].as_mut() else {
            return;
        };
        let result = if surface.material == loof_style::Material::Off {
            material.conceal()
        } else {
            material.set(
                surface.material,
                surface.blur_radius,
                surface.veil,
                crate::popup_theme::glass_on(&surface),
                scale,
                geometry,
            )
        };
        match result {
            // The last capture, drawn again at the new size, until the next frame of the screen.
            Ok(()) => material.redraw(),
            Err(error) => eprintln!("[loof-gpui-host] popup material not resized ({error})"),
        }
    });
    true
}

/// One popup passing to the place of the next one: the Dock's window previews, from one
/// application to another, move and resize in one movement instead of closing and opening again.
/// A new passage starts from where the popup stands, so that crossing several icons never jumps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glide {
    from: Bounds<Pixels>,
    to: Bounds<Pixels>,
    started: Instant,
    duration: Duration,
}

impl Glide {
    /// The length of a passage: about the entry of a popup, so that both read as one motion.
    pub const DURATION: Duration = Duration::from_millis(220);

    /// From `from` to `to`, starting at `now`; at once under reduced motion.
    pub fn new(from: Bounds<Pixels>, to: Bounds<Pixels>, now: Instant, reduced: bool) -> Self {
        Self {
            from,
            to,
            started: now,
            duration: if reduced {
                Duration::ZERO
            } else {
                Self::DURATION
            },
        }
    }

    /// How far the passage has come at `now`, eased out (fast, then settling): 0 to 1.
    pub fn progress(&self, now: Instant) -> f32 {
        if self.duration.is_zero() {
            return 1.;
        }
        let t = (now.saturating_duration_since(self.started).as_secs_f32()
            / self.duration.as_secs_f32())
        .clamp(0., 1.);
        1. - (1. - t).powi(3)
    }

    /// Where the popup stands at `now`, and whether it arrived.
    pub fn at(&self, now: Instant) -> (Bounds<Pixels>, bool) {
        let progress = self.progress(now);
        let mix = |from: Pixels, to: Pixels| from + (to - from) * progress;
        let bounds = Bounds::new(
            point(
                mix(self.from.origin.x, self.to.origin.x),
                mix(self.from.origin.y, self.to.origin.y),
            ),
            size(
                mix(self.from.size.width, self.to.size.width),
                mix(self.from.size.height, self.to.size.height),
            ),
        );
        if progress >= 1. {
            (self.to, true)
        } else {
            (bounds, false)
        }
    }
}

/// The Theme changed: the popups on screen draw again with it. Nothing else asks them to: one that
/// stays open (Pick keeps them) would show the old Theme until the next event.
pub fn repaint_shown(cx: &mut App) {
    for slot in 0..SLOTS {
        if shown(slot) != 0
            && let Some(host) = host_at(slot)
        {
            let _ = host.window.update(cx, |_, _, cx| cx.notify());
        }
    }
}

/// The Theme changed while popups are on screen: their frame repaints with it, their material was
/// only set when they opened. It takes the new shape and the new material here, or it would stay
/// behind with the old ones. Called outside any GPUI update, like the opening.
pub fn follow_theme() {
    for slot in 0..SLOTS {
        let Some(kind) = KINDS.get()[slot] else {
            continue;
        };
        if shown(slot) == 0 || revealed(slot) != shown(slot) {
            continue;
        }
        let Some(host) = host_at(slot) else {
            continue;
        };
        let Some((width, height, scale)) = crate::native::client_metrics(host.hwnd) else {
            continue;
        };
        let surface = surface_at(slot, kind);
        let logical = size(px(width as f32 / scale), px(height as f32 / scale));
        let geometry = material_geometry(logical, scale, surface.radius, inset_at(slot));
        MATERIAL.with(|slots| {
            let Ok(mut slots) = slots.try_borrow_mut() else {
                return;
            };
            let Some(material) = slots[slot].as_mut() else {
                return;
            };
            let result = if surface.material == loof_style::Material::Off {
                material.conceal()
            } else {
                material.set(
                    surface.material,
                    surface.blur_radius,
                    surface.veil,
                    crate::popup_theme::glass_on(&surface),
                    scale,
                    geometry,
                )
            };
            if let Err(error) = result {
                eprintln!("[loof-gpui-host] popup material not updated ({error})");
            }
        });
    }
}

/// Windows "Animation effects" off (`prefers-reduced-motion`): a popup appears and leaves without
/// zoom, slide or fade (the guard the module Flyouts' mockup found missing), whatever the
/// Effect Popup motion says.
fn still_if_reduced(motion: Score, reduced: bool) -> Score {
    if reduced { Score::STILL } else { motion }
}

/// The liquid a popup's material is made of: none under reduced motion, nor where the amount
/// leaves it still.
fn liquid_if_moving(liquid: Option<PopupLiquid>, reduced: bool) -> Option<PopupLiquid> {
    liquid.filter(|liquid| !reduced && liquid.moves())
}

/// The surface a popup of `owner` is drawn on: its kind's, or the Launcher's over it.
fn surface_of(
    theme: &crate::popup_theme::Theme,
    kind: crate::popup_theme::Kind,
    owner: &str,
) -> crate::popup_theme::Surface {
    if crate::launcher::is_owner(owner) {
        theme.launcher_surface(kind)
    } else {
        *theme.surface(kind)
    }
}

/// [`surface_of`] for the popup shown in the window of `slot`, open or leaving.
fn surface_at(slot: usize, kind: crate::popup_theme::Kind) -> crate::popup_theme::Surface {
    let theme = crate::popup_theme::current();
    if LAUNCHER.get()[slot] {
        theme.launcher_surface(kind)
    } else {
        *theme.surface(kind)
    }
}

/// The wind looks at a liquid popup at rest at 30 frames per second, as at a Dock.
const WIND_FRAME: Duration = Duration::from_millis(33);

/// Wait of at most the first material frame before displaying a popup.
const MATERIAL_WAIT: Duration = Duration::from_millis(400);

/// Past this wait for its material, the opening of a popup is reported in the log.
const SLOW_OPENING: Duration = Duration::from_millis(50);
/// Frame of a popup surface with the Theme tokens (`.popup-shell`): background, border, radius and
/// text. Without the `0 18px 60px` shadow: the window hugs the frame, it would only show its
/// corners.
pub fn frame(kind: crate::popup_theme::Kind) -> gpui::Div {
    let surface = *crate::popup_theme::current().surface(kind);
    plain_frame(kind).children(tag_frame(surface))
}

/// [`frame`] that Pick does not tag: the Launcher, which opens on its shortcut and is chosen in
/// Settings, not picked on the desktop.
pub fn plain_frame(kind: crate::popup_theme::Kind) -> gpui::Div {
    plain_frame_on(*crate::popup_theme::current().surface(kind))
}

/// [`plain_frame`] on a given surface: the Launcher's, which is its popup's with the Theme's Launcher over it.
pub fn plain_frame_on(surface: crate::popup_theme::Surface) -> gpui::Div {
    let color = crate::dock_theme::color;
    // Painted along the liquid body while it moves: the frame keeps its border widths, so
    // that nothing inside it moves, but not their colours.
    let surface = if SKINNED.get() {
        crate::popup_theme::Surface {
            background: loof_style::Rgba::TRANSPARENT,
            border: loof_style::Rgba::TRANSPARENT,
            ..surface
        }
    } else {
        surface
    };
    div()
        .relative()
        .size_full()
        .flex()
        .flex_col()
        .rounded(px(surface.radius))
        .bg(color(surface.background))
        .when(surface.widest_border_width() > 0., |frame| {
            let [top, right, bottom, left] = surface.border_width;
            frame
                .border_t(px(top))
                .border_r(px(right))
                .border_b(px(bottom))
                .border_l(px(left))
                .border_color(color(surface.border))
        })
        .text_color(color(surface.ink.text))
        .text_size(px(13.))
        .child(crate::glass::decoration(
            surface.glass.for_material(surface.material),
            crate::glass::inner_radii([surface.radius; 4], surface.border_width),
        ))
}

/// Common frame of the host's menus and small popups: a Flyout.
pub fn shell() -> gpui::Div {
    frame(crate::popup_theme::Kind::Flyout)
        .p(px(PADDING))
        .font_weight(FontWeight::MEDIUM)
}

/// Background of a hovered menu row, `.popup-item:hover`: `color-mix(item 90%, text)`.
pub(crate) fn row_hover() -> gpui::Rgba {
    item_hover(crate::popup_theme::current().flyout.item)
}

/// The hover over the item fill of a given surface: `color-mix(item 90%, text)`.
pub(crate) fn item_hover(item: loof_style::Rgba) -> gpui::Rgba {
    let text = crate::popup_theme::current().text;
    let lerp = |a: f32, b: f32| a + (b - a) * 0.1;
    crate::dock_theme::color(loof_style::Rgba::new(
        lerp(item.r, text.r),
        lerp(item.g, text.g),
        lerp(item.b, text.b),
        item.a,
    ))
}

/// Keyboard navigation of a popup, shared by its views. The model is pure (rows are told apart only
/// by whether they can take the focus), so it is tested without a window.
///
/// As in a Windows menu, a popup opened by the pointer shows no focus: the first key press shows it.
/// From then on the keyboard owns the highlight (the pointer's own hover is quiet) until the pointer
/// moves again, so a row is never highlighted twice.
pub(crate) mod nav {
    use gpui::Keystroke;

    /// A key a popup acts on, with the arrows, Tab, Home and End folded into movements.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Key {
        Previous,
        Next,
        /// Up: the row above in a list (like Previous), the cell above in a grid.
        Above,
        /// Down: the row below in a list (like Next), the cell below in a grid.
        Below,
        First,
        Last,
        /// Enter or Space.
        Activate,
        /// Left: out of a stacked menu, or one step back in a flow of tiles.
        Back,
        /// Right: one step on in a flow of tiles.
        Forward,
    }

    impl Key {
        /// `key` is the name GPUI gives a keystroke (`up`, `enter`, ...).
        pub fn parse(key: &str, shift: bool) -> Option<Self> {
            Some(match (key, shift) {
                ("tab", true) => Self::Previous,
                ("tab", false) => Self::Next,
                ("up", _) => Self::Above,
                ("down", _) => Self::Below,
                ("home", _) => Self::First,
                ("end", _) => Self::Last,
                ("enter" | "space", _) => Self::Activate,
                ("left", _) => Self::Back,
                ("right", _) => Self::Forward,
                _ => return None,
            })
        }

        /// A shortcut (Ctrl, Alt, Win) is not for the popup.
        pub fn from_stroke(stroke: &Keystroke) -> Option<Self> {
            let modifiers = &stroke.modifiers;
            if modifiers.control || modifiers.alt || modifiers.platform {
                return None;
            }
            Self::parse(&stroke.key, modifiers.shift)
        }

        /// In a flow of tiles (or a row of buttons) Left and Right step like Previous and Next.
        pub fn flowing(self) -> Self {
            match self {
                Self::Back => Self::Previous,
                Self::Forward => Self::Next,
                key => key,
            }
        }
    }

    /// What a key press did.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Press {
        /// Not for the model (or nothing to move to): the key goes on its way.
        Ignored,
        /// The focus moved, or appeared.
        Moved,
        /// The row `0` is activated.
        Activate(usize),
    }

    /// How a row is drawn.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Look {
        /// No keyboard focus anywhere: the pointer's hover applies.
        Hoverable,
        /// The keyboard has the focus elsewhere: this row is plain, whatever is under the pointer.
        Plain,
        /// The keyboard focus: highlight and ring.
        Focused,
    }

    #[derive(Clone, Copy, Debug)]
    enum Movement {
        Next,
        Previous,
        First,
        Last,
    }

    /// The row a movement leads to from `from`, over `rows` (`true`: can take the focus), wrapping
    /// at both ends and skipping the rows that cannot. `None` when no row can.
    fn step(rows: &[bool], from: Option<usize>, movement: Movement) -> Option<usize> {
        let count = rows.len();
        match movement {
            Movement::First => rows.iter().position(|&actionable| actionable),
            Movement::Last => rows.iter().rposition(|&actionable| actionable),
            Movement::Next => {
                let start = from.map_or(0, |at| at + 1);
                (0..count)
                    .map(|offset| (start + offset) % count)
                    .find(|&at| rows[at])
            }
            Movement::Previous => {
                // Before the first row (that is, from the last) when nothing has the focus.
                let base = from.map_or(count, |at| at.min(count));
                (1..=count)
                    .map(|offset| (base + count - offset) % count)
                    .find(|&at| rows[at])
            }
        }
    }

    /// The cell above or below `from` in its column, over a grid of `columns` laid out in reading
    /// order (`true`: can take the focus). It wraps inside the column, which the last, partial
    /// row may cut short, and skips the cells that cannot. `None` when no other cell of the column
    /// can.
    fn step_in_column(rows: &[bool], columns: usize, from: usize, down: bool) -> Option<usize> {
        let column: Vec<usize> = (from % columns..rows.len()).step_by(columns).collect();
        let at = column.iter().position(|&cell| cell == from)?;
        let count = column.len();
        (1..count)
            .map(|offset| {
                if down {
                    (at + offset) % count
                } else {
                    (at + count - offset) % count
                }
            })
            .map(|at| column[at])
            .find(|&cell| rows[cell])
    }

    /// The focus of a popup: a row, or none while the pointer drives.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Nav {
        focus: Option<usize>,
    }

    impl Nav {
        /// A popup opened by the keyboard, or whose action was: the focus is shown on `row`.
        pub fn on(row: usize) -> Self {
            Self { focus: Some(row) }
        }

        pub fn current(&self) -> Option<usize> {
            self.focus
        }

        /// The pointer moved: it takes the highlight back.
        pub fn clear(&mut self) {
            self.focus = None;
        }

        pub fn look(&self, row: usize) -> Look {
            match self.focus {
                None => Look::Hoverable,
                Some(focus) if focus == row => Look::Focused,
                Some(_) => Look::Plain,
            }
        }

        /// A key press over `rows` (`true`: the row can take the focus). `held`: the key repeats.
        pub fn press(&mut self, key: Key, rows: &[bool], held: bool) -> Press {
            let movement = match key {
                Key::Back | Key::Forward => return Press::Ignored,
                Key::Next | Key::Below => Movement::Next,
                Key::Previous | Key::Above => Movement::Previous,
                Key::First => Movement::First,
                Key::Last => Movement::Last,
                Key::Activate => {
                    // A held key does not activate twice (the popup is gone before it repeats).
                    if held {
                        return Press::Ignored;
                    }
                    return match self.focus.filter(|&row| rows.get(row) == Some(&true)) {
                        Some(row) => Press::Activate(row),
                        // The first key press only shows the focus.
                        None => self.move_to(step(rows, None, Movement::First)),
                    };
                }
            };
            let from = self.focus;
            self.move_to(step(rows, from, movement))
        }

        /// A key press over a grid of `columns` columns, its cells in reading order (`rows`, as for
        /// [`Nav::press`]). Up and Down move along the column, Left and Right (and Tab) step through
        /// the cells in reading order, wrapping at the ends; Home, End and Enter are as in a list.
        pub fn press_grid(&mut self, key: Key, rows: &[bool], columns: usize, held: bool) -> Press {
            let down = match key {
                Key::Below => true,
                Key::Above => false,
                key => return self.press(key.flowing(), rows, held),
            };
            let from = self.focus.filter(|&at| at < rows.len());
            let Some(from) = from else {
                // The first key press only shows the focus, at the edge the arrow points from.
                let movement = if down {
                    Movement::First
                } else {
                    Movement::Last
                };
                return self.move_to(step(rows, None, movement));
            };
            self.move_to(step_in_column(rows, columns.max(1), from, down))
        }

        fn move_to(&mut self, row: Option<usize>) -> Press {
            match row {
                Some(row) => {
                    self.focus = Some(row);
                    Press::Moved
                }
                None => Press::Ignored,
            }
        }

        /// The rows changed under the focus (one was removed): it stays at the same place if it can,
        /// else on the nearest row that can take it. A pointer-driven popup keeps none.
        pub fn rows_changed(&mut self, rows: &[bool]) {
            self.focus = self.focus.and_then(|row| {
                let row = row.min(rows.len().saturating_sub(1));
                (row..rows.len()).chain((0..row).rev()).find(|&at| rows[at])
            });
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// Action, separator, note, action, action.
        const ROWS: [bool; 5] = [true, false, false, true, true];

        fn press(nav: &mut Nav, key: Key) -> Press {
            nav.press(key, &ROWS, false)
        }

        #[test]
        fn keys_fold_into_movements_and_shortcuts_are_not_for_the_popup() {
            assert_eq!(Key::parse("up", false), Some(Key::Above));
            assert_eq!(Key::parse("down", false), Some(Key::Below));
            assert_eq!(Key::parse("tab", false), Some(Key::Next));
            assert_eq!(Key::parse("tab", true), Some(Key::Previous));
            assert_eq!(Key::parse("home", false), Some(Key::First));
            assert_eq!(Key::parse("end", false), Some(Key::Last));
            assert_eq!(Key::parse("enter", false), Some(Key::Activate));
            assert_eq!(Key::parse("space", false), Some(Key::Activate));
            assert_eq!(Key::parse("left", false), Some(Key::Back));
            assert_eq!(Key::parse("right", false), Some(Key::Forward));
            // Escape is the window's (see `request_escape`), the rest is typing.
            assert_eq!(Key::parse("escape", false), None);
            assert_eq!(Key::parse("a", false), None);
            assert_eq!(Key::Back.flowing(), Key::Previous);
            assert_eq!(Key::Forward.flowing(), Key::Next);
            assert_eq!(Key::Activate.flowing(), Key::Activate);
            let stroke = |text: &str| Keystroke::parse(text).expect("a keystroke");
            assert_eq!(Key::from_stroke(&stroke("down")), Some(Key::Below));
            assert_eq!(Key::from_stroke(&stroke("shift-tab")), Some(Key::Previous));
            assert_eq!(Key::from_stroke(&stroke("ctrl-down")), None);
            assert_eq!(Key::from_stroke(&stroke("alt-enter")), None);
        }

        #[test]
        fn the_focus_skips_what_cannot_take_it_and_wraps_at_both_ends() {
            let mut nav = Nav::default();
            // The first press shows the focus: down on the first row, up on the last.
            assert_eq!(press(&mut nav, Key::Next), Press::Moved);
            assert_eq!(nav.current(), Some(0));
            for expected in [3, 4, 0, 3] {
                press(&mut nav, Key::Next);
                assert_eq!(nav.current(), Some(expected));
            }
            for expected in [0, 4, 3, 0] {
                press(&mut nav, Key::Previous);
                assert_eq!(nav.current(), Some(expected));
            }
            let mut nav = Nav::default();
            press(&mut nav, Key::Previous);
            assert_eq!(nav.current(), Some(4));
        }

        #[test]
        fn home_and_end_go_to_the_first_and_last_row_that_can_take_the_focus() {
            let rows = [false, true, false, true, false];
            let mut nav = Nav::default();
            nav.press(Key::Last, &rows, false);
            assert_eq!(nav.current(), Some(3));
            nav.press(Key::First, &rows, false);
            assert_eq!(nav.current(), Some(1));
        }

        #[test]
        fn a_single_row_keeps_the_focus_and_no_row_leaves_the_keys_alone() {
            let one = [false, true, false];
            let mut nav = Nav::default();
            nav.press(Key::Next, &one, false);
            nav.press(Key::Next, &one, false);
            nav.press(Key::Previous, &one, false);
            assert_eq!(nav.current(), Some(1));
            let none = [false, false];
            let mut nav = Nav::default();
            for key in [
                Key::Next,
                Key::Previous,
                Key::First,
                Key::Last,
                Key::Activate,
            ] {
                assert_eq!(nav.press(key, &none, false), Press::Ignored);
            }
            assert_eq!(nav.press(Key::Next, &[], false), Press::Ignored);
            assert_eq!(nav.current(), None);
        }

        #[test]
        fn enter_activates_the_focus_and_only_shows_it_the_first_time() {
            let mut nav = Nav::default();
            assert_eq!(press(&mut nav, Key::Activate), Press::Moved);
            assert_eq!(nav.current(), Some(0));
            assert_eq!(press(&mut nav, Key::Activate), Press::Activate(0));
            press(&mut nav, Key::Last);
            assert_eq!(press(&mut nav, Key::Activate), Press::Activate(4));
            // A repeating key never activates.
            assert_eq!(nav.press(Key::Activate, &ROWS, true), Press::Ignored);
            // Left and Right belong to the view.
            assert_eq!(press(&mut nav, Key::Back), Press::Ignored);
            assert_eq!(press(&mut nav, Key::Forward), Press::Ignored);
        }

        #[test]
        fn the_pointer_takes_the_highlight_back() {
            let mut nav = Nav::on(3);
            assert_eq!(nav.look(3), Look::Focused);
            assert_eq!(nav.look(0), Look::Plain);
            nav.clear();
            assert_eq!(nav.look(3), Look::Hoverable);
            assert_eq!(nav.look(0), Look::Hoverable);
            // The next key starts over from the edge, not from where the focus was.
            assert_eq!(press(&mut nav, Key::Next), Press::Moved);
            assert_eq!(nav.current(), Some(0));
        }

        #[test]
        fn up_and_down_step_through_a_list_like_previous_and_next() {
            let mut nav = Nav::default();
            press(&mut nav, Key::Below);
            assert_eq!(nav.current(), Some(0));
            press(&mut nav, Key::Below);
            assert_eq!(nav.current(), Some(3));
            press(&mut nav, Key::Above);
            assert_eq!(nav.current(), Some(0));
        }

        /// Seven cells in three columns: the last row holds one.
        ///   0 1 2
        ///   3 4 5
        ///   6
        const CELLS: [bool; 7] = [true; 7];

        fn grid(nav: &mut Nav, key: Key) -> Press {
            nav.press_grid(key, &CELLS, 3, false)
        }

        #[test]
        fn a_grid_moves_along_rows_with_left_and_right_and_along_columns_with_up_and_down() {
            let mut nav = Nav::default();
            // The first key shows the focus: from the start going down or right, from the end
            // going up or left.
            assert_eq!(grid(&mut nav, Key::Forward), Press::Moved);
            assert_eq!(nav.current(), Some(0));
            grid(&mut nav, Key::Forward);
            assert_eq!(nav.current(), Some(1));
            grid(&mut nav, Key::Below);
            assert_eq!(nav.current(), Some(4));
            grid(&mut nav, Key::Back);
            assert_eq!(nav.current(), Some(3));
            // Left and Right run on from one row to the next, and wrap at the ends.
            grid(&mut nav, Key::Back);
            assert_eq!(nav.current(), Some(2));
            grid(&mut nav, Key::Forward);
            assert_eq!(nav.current(), Some(3));
            let mut nav = Nav::on(6);
            grid(&mut nav, Key::Forward);
            assert_eq!(nav.current(), Some(0));
            grid(&mut nav, Key::Back);
            assert_eq!(nav.current(), Some(6));
            let mut nav = Nav::default();
            grid(&mut nav, Key::Back);
            assert_eq!(nav.current(), Some(6));
        }

        #[test]
        fn up_and_down_wrap_inside_their_column_whatever_the_last_row_holds() {
            let mut nav = Nav::on(0);
            for expected in [3, 6, 0, 3] {
                grid(&mut nav, Key::Below);
                assert_eq!(nav.current(), Some(expected));
            }
            for expected in [0, 6, 3] {
                grid(&mut nav, Key::Above);
                assert_eq!(nav.current(), Some(expected));
            }
            // The second column stops at its second row: the last row has no cell there.
            let mut nav = Nav::on(1);
            grid(&mut nav, Key::Below);
            assert_eq!(nav.current(), Some(4));
            grid(&mut nav, Key::Below);
            assert_eq!(nav.current(), Some(1));
            grid(&mut nav, Key::Above);
            assert_eq!(nav.current(), Some(4));
        }

        /// The systray Flyout list in two columns: 13 icons, 7 rows, the last place empty.
        ///   0  1
        ///   2  3
        ///   ...
        ///   12
        const TWO: [bool; 13] = [true; 13];

        fn two(nav: &mut Nav, key: Key) -> Press {
            nav.press_grid(key, &TWO, 2, false)
        }

        #[test]
        fn up_and_down_follow_the_column_of_a_list_in_two_columns() {
            let mut nav = Nav::on(0);
            for expected in [2, 4, 6, 8, 10, 12, 0, 2] {
                two(&mut nav, Key::Below);
                assert_eq!(nav.current(), Some(expected));
            }
            // The right column is a place shorter: it wraps at its sixth row.
            let mut nav = Nav::on(9);
            for expected in [11, 1, 3] {
                two(&mut nav, Key::Below);
                assert_eq!(nav.current(), Some(expected));
            }
            for expected in [1, 11, 9] {
                two(&mut nav, Key::Above);
                assert_eq!(nav.current(), Some(expected));
            }
            // Up from the top of the left column goes to its last row.
            let mut nav = Nav::on(0);
            two(&mut nav, Key::Above);
            assert_eq!(nav.current(), Some(12));
        }

        #[test]
        fn left_right_and_tab_follow_the_reading_order_of_a_list_in_two_columns() {
            // Right, then Tab, step 0, 1, 2, 3 ... from the left column to the right and down.
            let mut nav = Nav::on(0);
            for (key, expected) in [
                (Key::Forward, 1),
                (Key::Next, 2),
                (Key::Forward, 3),
                (Key::Back, 2),
                (Key::Previous, 1),
            ] {
                assert_eq!(two(&mut nav, key), Press::Moved);
                assert_eq!(nav.current(), Some(expected));
            }
            // Both ends wrap, through the empty place.
            let mut nav = Nav::on(12);
            two(&mut nav, Key::Next);
            assert_eq!(nav.current(), Some(0));
            two(&mut nav, Key::Previous);
            assert_eq!(nav.current(), Some(12));
            // Home and End are the first and last icon; Tab never leaves the icons for a button.
            two(&mut nav, Key::First);
            assert_eq!(nav.current(), Some(0));
            two(&mut nav, Key::Last);
            assert_eq!(nav.current(), Some(12));
            for _ in 0..13 {
                two(&mut nav, Key::Next);
            }
            assert_eq!(nav.current(), Some(12));
        }

        #[test]
        fn a_pinned_icon_leaves_the_focus_at_its_place_in_a_list() {
            // Pinned from the last place: the focus falls back on the last one left.
            let mut nav = Nav::on(12);
            nav.rows_changed(&[true; 12]);
            assert_eq!(nav.current(), Some(11));
            // Pinned elsewhere: the next icon takes the place.
            let mut nav = Nav::on(4);
            nav.rows_changed(&[true; 12]);
            assert_eq!(nav.current(), Some(4));
            // Nothing left, nothing to focus.
            nav.rows_changed(&[]);
            assert_eq!(nav.current(), None);
        }

        #[test]
        fn the_first_arrow_of_a_grid_starts_from_the_edge_it_comes_from() {
            let mut nav = Nav::default();
            grid(&mut nav, Key::Below);
            assert_eq!(nav.current(), Some(0));
            let mut nav = Nav::default();
            grid(&mut nav, Key::Above);
            assert_eq!(nav.current(), Some(6));
        }

        #[test]
        fn a_grid_skips_cells_that_cannot_take_the_focus_and_keeps_a_lone_cell() {
            // Middle row out of reach: down from the top lands on the last row.
            let rows = [true, true, true, false, false, false, true];
            let mut nav = Nav::on(0);
            nav.press_grid(Key::Below, &rows, 3, false);
            assert_eq!(nav.current(), Some(6));
            nav.press_grid(Key::Below, &rows, 3, false);
            assert_eq!(nav.current(), Some(0));
            // A column with a single reachable cell keeps the focus and leaves the key alone.
            let mut nav = Nav::on(1);
            assert_eq!(nav.press_grid(Key::Below, &rows, 3, false), Press::Ignored);
            assert_eq!(nav.current(), Some(1));
            // Reading order skips them too.
            let mut nav = Nav::on(2);
            nav.press_grid(Key::Forward, &rows, 3, false);
            assert_eq!(nav.current(), Some(6));
            // One column is a list; one row has no other cell above or below.
            let mut nav = Nav::on(1);
            assert_eq!(
                nav.press_grid(Key::Above, &[true; 3], 3, false),
                Press::Ignored
            );
            let mut nav = Nav::on(1);
            nav.press_grid(Key::Below, &[true; 3], 1, false);
            assert_eq!(nav.current(), Some(2));
            // Nothing to focus.
            let mut nav = Nav::default();
            assert_eq!(nav.press_grid(Key::Below, &[], 3, false), Press::Ignored);
        }

        #[test]
        fn a_grid_activates_the_focused_cell_once_and_homes_to_its_ends() {
            let mut nav = Nav::default();
            assert_eq!(grid(&mut nav, Key::Activate), Press::Moved);
            assert_eq!(grid(&mut nav, Key::Activate), Press::Activate(0));
            grid(&mut nav, Key::Last);
            assert_eq!(nav.current(), Some(6));
            grid(&mut nav, Key::First);
            assert_eq!(nav.current(), Some(0));
            assert_eq!(
                nav.press_grid(Key::Activate, &CELLS, 3, true),
                Press::Ignored
            );
        }

        #[test]
        fn a_removed_row_leaves_the_focus_on_its_neighbour() {
            let mut nav = Nav::on(2);
            nav.rows_changed(&[true, true, true]);
            assert_eq!(nav.current(), Some(2));
            // The last of three went: the focus falls back on the new last.
            nav.rows_changed(&[true, true]);
            assert_eq!(nav.current(), Some(1));
            nav.rows_changed(&[]);
            assert_eq!(nav.current(), None);
            // Not on a row that cannot take it.
            let mut nav = Nav::on(1);
            nav.rows_changed(&[true, false, true]);
            assert_eq!(nav.current(), Some(2));
            // A pointer-driven popup keeps no focus.
            let mut nav = Nav::default();
            nav.rows_changed(&[true]);
            assert_eq!(nav.current(), None);
        }
    }
}

/// Keyboard focus ring of a row: `primary-400` (the focus lights up one notch),
/// laid on the row without changing its layout. The row must be `relative()`.
pub(crate) fn focus_ring(radius: f32) -> gpui::Div {
    div()
        .absolute()
        .top_0()
        .right_0()
        .bottom_0()
        .left_0()
        .rounded(px(radius))
        .border_2()
        .border_color(crate::dock_theme::color(
            crate::popup_theme::current().primary_hover,
        ))
}

/// Hover and keyboard focus share a single background (`highlight`): hover when the keyboard
/// holds no focus, background and ring on the row it holds, nothing on the others.
pub(crate) fn highlight(
    row: gpui::Stateful<gpui::Div>,
    look: nav::Look,
    fill: gpui::Rgba,
    radius: f32,
) -> gpui::Stateful<gpui::Div> {
    let row = row.relative().children(tag_item(radius));
    match look {
        nav::Look::Hoverable => row.hover(move |style| style.bg(fill)),
        nav::Look::Plain => row,
        nav::Look::Focused => row.bg(fill).child(focus_ring(radius)),
    }
}

/// The view takes the GPUI focus of its window at its first frame: the keys of the activated popup
/// then reach its `on_key_down`. Only once, so as not to take it back from a field.
pub(crate) fn claim_focus(window: &mut Window, handle: &FocusHandle, claimed: &mut bool) {
    if !std::mem::replace(claimed, true) {
        window.focus(handle);
    }
}

/// `.context-menu-action`: transparent row, hovered like `.popup-item:hover`
/// (`color-mix(item 90%, text)`), or carrying the keyboard focus.
fn row(
    id: impl Into<gpui::ElementId>,
    label: String,
    look: nav::Look,
) -> gpui::Stateful<gpui::Div> {
    let theme = crate::popup_theme::current();
    let item = div()
        .id(id)
        .h(px(ITEM))
        .px_3()
        .flex()
        .items_center()
        .rounded(px(theme.radius))
        .child(SharedString::from(label));
    highlight(item, look, row_hover(), theme.radius)
}

/// Where a menu is: its owner, its level, its bounds on screen and the screen they are on.
struct Where {
    owner: String,
    level: usize,
    bounds: Bounds<Pixels>,
    screen: Bounds<Pixels>,
}

struct Menu {
    id: u64,
    entries: Vec<MenuEntry>,
    commands: Sender<Command>,
    /// Destructive action awaiting confirmation: label, confirmation, commands.
    confirming: Option<(String, String, Commands)>,
    /// Owner, level and place: the submenus of this menu open beside it.
    at: Where,
    focus: FocusHandle,
    /// The view took the window's focus (once, at its first frame).
    claimed: bool,
    nav: nav::Nav,
    /// The row of the action under confirmation, where the focus goes back if it is cancelled.
    asked: usize,
    /// The tile the keyboard is on, along a row of tiles.
    tile: usize,
    /// The row that opened a submenu, and the owner of that submenu.
    sub: Option<(usize, String)>,
    /// Counts the pointer's arrivals on a row: a delayed opening or closing only goes through if no
    /// other arrival came since.
    ticket: u64,
    /// The pictures of the row of tiles, once they are made; gone with the menu.
    pictures: Vec<std::sync::Arc<gpui::Image>>,
}

/// Rows of the confirmation: the question, the confirm button, Cancel.
const CONFIRM_ROW: usize = 1;
const CANCEL_ROW: usize = 2;

/// Can the keyboard stop on this row?
fn takes_focus(entry: &MenuEntry) -> bool {
    matches!(
        entry,
        MenuEntry::Action { .. } | MenuEntry::Submenu { .. } | MenuEntry::Tiles(_)
    )
}

/// Height of the rows of `entries` above the row `index`.
fn height_above(entries: &[MenuEntry], index: usize) -> f32 {
    entries
        .iter()
        .take(index)
        .map(|entry| match entry {
            MenuEntry::Separator => SEPARATOR,
            MenuEntry::Tiles(_) => TILES_HEIGHT,
            _ => ITEM,
        })
        .sum()
}

/// Bounds of the submenu of `size` that the row of `parent` whose top is at `row_top` opens: right
/// of the menu at [`SUBMENU_GAP`], or left of it for lack of room, and on the screen. Its first row
/// is level with the row that opens it (the frame's edge and padding put it a little higher), but it
/// never goes lower than the bottom of the menu, so the surface under the menu stays in view.
fn submenu_bounds(
    parent: Bounds<Pixels>,
    row_top: Pixels,
    size: gpui::Size<Pixels>,
    screen: Bounds<Pixels>,
) -> Bounds<Pixels> {
    let margin = px(SUBMENU_MARGIN);
    let right = parent.right() + px(SUBMENU_GAP);
    let left = if right + size.width > screen.right() - margin {
        parent.left() - px(SUBMENU_GAP) - size.width
    } else {
        right
    };
    let x = left
        .min(screen.right() - size.width - margin)
        .max(screen.left() + margin);
    let top = row_top.min(parent.bottom() - size.height);
    let y = top
        .min(screen.bottom() - size.height - margin)
        .max(screen.top() + margin);
    Bounds::new(point(x, y), size)
}

/// The tile the keyboard goes to from `tile`, among `count`, on `key`: Left and Right step to the
/// neighbour and stop at the ends. `None` for any other key, and for Left on the first tile, which
/// leaves the submenu.
fn along_tiles(tile: usize, count: usize, key: nav::Key) -> Option<usize> {
    match key {
        nav::Key::Back if tile > 0 => Some(tile - 1),
        nav::Key::Forward => Some((tile + 1).min(count.saturating_sub(1))),
        _ => None,
    }
}

impl Menu {
    fn new(
        id: u64,
        entries: Vec<MenuEntry>,
        commands: Sender<Command>,
        at: Where,
        keyboard: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let tiles = entries.iter().find_map(|entry| match entry {
            MenuEntry::Tiles(tiles) => Some(tiles.clone()),
            _ => None,
        });
        // A menu opened by a key shows its focus at once: on its first row, or on the tile chosen.
        let nav = match entries.iter().position(takes_focus) {
            Some(row) if keyboard => nav::Nav::on(row),
            _ => nav::Nav::default(),
        };
        let menu = Self {
            id,
            entries,
            commands,
            confirming: None,
            focus: cx.focus_handle(),
            claimed: false,
            nav,
            asked: 0,
            tile: tiles.as_ref().map_or(0, |tiles| tiles.chosen),
            sub: None,
            ticket: 0,
            pictures: Vec::new(),
            at,
        };
        if let Some(Tiles {
            pictures: Some(pictures),
            ..
        }) = tiles
        {
            // Made in the background: the menu is open already, the pictures land when they are
            // ready.
            let side = (TILE_PICTURE * crate::native::scale_at(menu.at.bounds.origin))
                .round()
                .max(1.) as u32;
            let task = (pictures.0)(cx, side);
            cx.spawn(async move |this, cx| {
                if let Some(images) = task.await {
                    let _ = this.update(cx, |menu, cx| {
                        menu.pictures = images;
                        cx.notify();
                    });
                }
            })
            .detach();
        }
        // Nothing of them stays once the menu is gone: GPUI's asset cache would keep them.
        cx.on_release(|menu, cx| {
            for image in &menu.pictures {
                gpui::ImageSource::from(image.clone()).remove_asset(cx);
            }
        })
        .detach();
        menu
    }

    /// Is the menu stacked over another popup (a Flyout, a menu)? Its action closes those too.
    fn over(&self) -> bool {
        self.at.level > PARENT
    }

    fn run(&self, commands: &[(&'static str, serde_json::Value)]) {
        for (method, params) in commands {
            let _ = self.commands.send(Command::notify(method, params.clone()));
        }
        if self.over() {
            request_close();
        }
        close_later(self.id);
    }

    /// Which rows can take the keyboard focus: the actions, the submenus and the tiles, never a
    /// separator or a note.
    fn focusable(&self) -> Vec<bool> {
        if self.confirming.is_some() {
            return vec![false, true, true];
        }
        self.entries.iter().map(takes_focus).collect()
    }

    /// How many tiles the row the keyboard is on holds, if it is a row of tiles.
    fn tiles_focus(&self) -> Option<usize> {
        if self.confirming.is_some() {
            return None;
        }
        match self.entries.get(self.nav.current()?)? {
            MenuEntry::Tiles(tiles) => Some(tiles.tiles.len()),
            _ => None,
        }
    }

    /// The row `index` is chosen, by click or key: the action runs, or asks first. A keyboard choice
    /// keeps the focus visible, on Cancel in a confirmation (the safe answer).
    fn choose(&mut self, index: usize, keyboard: bool, cx: &mut Context<Self>) {
        if let Some((_, _, commands)) = self.confirming.clone() {
            match index {
                CONFIRM_ROW => self.run(&commands),
                CANCEL_ROW => {
                    self.confirming = None;
                    self.nav = if keyboard {
                        nav::Nav::on(self.asked)
                    } else {
                        nav::Nav::default()
                    };
                }
                _ => {}
            }
            cx.notify();
            return;
        }
        let (label, commands, confirm) = match self.entries.get(index).cloned() {
            Some(MenuEntry::Action {
                label,
                commands,
                confirm,
            }) => (label, commands, confirm),
            Some(MenuEntry::Submenu { .. }) => {
                self.open_sub(index, keyboard, true, cx);
                return;
            }
            Some(MenuEntry::Tiles(_)) => {
                self.choose_tile(index, self.tile);
                return;
            }
            _ => return,
        };
        match confirm {
            Some(confirm) => {
                self.confirming = Some((label, confirm, commands));
                self.asked = index;
                self.nav = if keyboard {
                    nav::Nav::on(CANCEL_ROW)
                } else {
                    nav::Nav::default()
                };
                cx.notify();
            }
            None => self.run(&commands),
        }
    }

    /// The tile `tile` of the row `index` is chosen: its commands run, and the menus close.
    fn choose_tile(&mut self, index: usize, tile: usize) {
        let Some(MenuEntry::Tiles(tiles)) = self.entries.get(index) else {
            return;
        };
        let Some(Tile { commands, .. }) = tiles.tiles.get(tile).cloned() else {
            return;
        };
        self.run(&commands);
    }

    /// The row of the submenu this menu has open, if it still is.
    fn open_sub_row(&self) -> Option<usize> {
        let (row, owner) = self.sub.as_ref()?;
        let level = self.at.level + 1;
        (level < LEVELS
            && OPEN.with_borrow(|open| {
                open[level]
                    .as_ref()
                    .is_some_and(|open| &open.owner == owner)
            }))
        .then_some(*row)
    }

    /// Closes the submenu this menu has open.
    fn close_sub(&mut self) {
        if self.open_sub_row().is_some()
            && let Some((id, _)) = open_at(self.at.level + 1)
        {
            close_later(id);
        }
        self.sub = None;
    }

    /// Opens the submenu of the row `index` beside this menu. By the keyboard it takes the keys, with
    /// its focus shown on the tile chosen; opened by the pointer on a hover (`activate` off) it
    /// leaves them where they are.
    fn open_sub(&mut self, index: usize, keyboard: bool, activate: bool, cx: &mut Context<Self>) {
        let Some(MenuEntry::Submenu { label, entries, .. }) = self.entries.get(index).cloned()
        else {
            return;
        };
        let level = self.at.level + 1;
        if level >= LEVELS || (self.open_sub_row() == Some(index) && !keyboard) {
            return;
        }
        let bounds = submenu_bounds(
            self.at.bounds,
            self.at.bounds.top() + px(height_above(&self.entries, index)),
            size(px(SUBMENU_WIDTH), px(menu_height(&entries))),
            self.at.screen,
        );
        let owner = format!("{}:{label}", self.at.owner);
        self.sub = Some((index, owner.clone()));
        let (commands, screen) = (self.commands.clone(), self.at.screen);
        // After this event: the submenu opens in another window.
        cx.defer(move |cx| {
            let at = Where {
                owner: owner.clone(),
                level,
                bounds,
                screen,
            };
            let build = move |id, cx: &mut Context<Menu>| {
                Menu::new(id, entries, commands, at, keyboard, cx)
            };
            let kind = crate::popup_theme::Kind::Flyout;
            open_at_level(cx, level, owner, kind, bounds, None, activate, true, build);
        });
        cx.notify();
    }

    /// The pointer arrived on the row `index`: resting there opens its submenu, or closes the one
    /// that is open if the row has none.
    fn hovered(&mut self, index: usize, entered: bool, cx: &mut Context<Self>) {
        if !entered {
            return;
        }
        self.ticket += 1;
        let ticket = self.ticket;
        let opens = matches!(self.entries.get(index), Some(MenuEntry::Submenu { .. }));
        let open = self.open_sub_row();
        if open == Some(index) || (!opens && open.is_none()) {
            return;
        }
        cx.spawn(async move |this, cx| {
            Timer::after(SUBMENU_DELAY).await;
            let _ = this.update(cx, |menu, cx| {
                if menu.ticket != ticket {
                    return;
                }
                if opens {
                    menu.open_sub(index, false, false, cx);
                } else {
                    menu.close_sub();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The keyboard comes back from the submenu that left by a key: its row has the highlight.
    fn regain(&mut self, cx: &mut Context<Self>) {
        if let Some((row, _)) = self.sub.take() {
            self.nav = nav::Nav::on(row);
        }
        cx.notify();
    }

    fn key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Some(key) = nav::Key::from_stroke(&event.keystroke) else {
            return;
        };
        // Along a row of tiles Left and Right go from one to the next.
        if let Some(count) = self.tiles_focus()
            && let Some(tile) = along_tiles(self.tile, count, key)
        {
            self.tile = tile;
            cx.notify();
            cx.stop_propagation();
            return;
        }
        // Left leaves a menu stacked over its popup, like the submenu it stands for: what it is
        // stacked on gets the keyboard back.
        if self.over() && key == nav::Key::Back {
            leave_by_key(self.at.level, self.id);
            cx.stop_propagation();
            return;
        }
        // Right on a submenu row enters it.
        if key == nav::Key::Forward
            && self.confirming.is_none()
            && let Some(row) = self.nav.current()
            && matches!(self.entries.get(row), Some(MenuEntry::Submenu { .. }))
        {
            self.open_sub(row, true, true, cx);
            cx.stop_propagation();
            return;
        }
        match self.nav.press(key, &self.focusable(), event.is_held) {
            nav::Press::Ignored => return,
            nav::Press::Moved => cx.notify(),
            nav::Press::Activate(index) => self.choose(index, true, cx),
        }
        cx.stop_propagation();
    }

    /// The row of tiles `tiles` at `index`: its title, then the tiles side by side.
    fn tiles_row(&self, index: usize, tiles: &Tiles, cx: &Context<Self>) -> gpui::AnyElement {
        let theme = crate::popup_theme::current();
        let color = crate::dock_theme::color;
        let row_look = self.nav.look(index);
        let cells = tiles.tiles.iter().enumerate().map(|(at, tile)| {
            let chosen = at == tiles.chosen;
            let look = match row_look {
                // One stop along the rows: the keyboard is on one tile of the row.
                nav::Look::Focused if at != self.tile => nav::Look::Plain,
                // The choice keeps its own fill under the pointer.
                nav::Look::Hoverable if chosen => nav::Look::Plain,
                look => look,
            };
            let picture = self
                .pictures
                .get(at)
                .map(|image| gpui::img(image.clone()).size(px(TILE_PICTURE)));
            let square = div()
                .size(px(TILE_SQUARE))
                .rounded(px(TILE_SQUARE_RADIUS))
                .flex()
                .items_center()
                .justify_center()
                .bg(color(tiles.ground))
                .children(picture);
            let cell = div()
                .id(("menu-tile", index * 16 + at))
                .h(px(TILE_HEIGHT))
                .flex_1()
                .min_w_0()
                .p(px(4.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(2.))
                .rounded(px(TILE_RADIUS))
                .border_1()
                .border_color(gpui::transparent_black())
                .text_size(px(11.))
                .child(square)
                .child(
                    div()
                        .h(px(16.))
                        .flex()
                        .items_center()
                        .child(SharedString::from(tile.label.clone())),
                );
            let mut cell = highlight(cell, look, row_hover(), TILE_RADIUS);
            if chosen {
                // The choice: the primary, tinted, ringed in its deeper tone, never a full fill.
                cell = cell
                    .bg(color(loof_style::Rgba {
                        a: 0.3,
                        ..theme.primary_strong
                    }))
                    .border_color(color(theme.primary_strong))
                    .text_color(color(theme.strong));
            }
            cell.on_click(cx.listener(move |menu, event: &gpui::ClickEvent, _, cx| {
                // GPUI also clicks a focused element on the key up of Enter: the key down chose.
                if !event.is_keyboard() {
                    menu.choose_tile(index, at);
                    cx.notify();
                }
            }))
        });
        div()
            .h(px(TILES_HEIGHT))
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(TILES_TITLE))
                    .px_3()
                    .flex()
                    .items_center()
                    .text_size(px(12.))
                    .text_color(color(theme.muted))
                    .child(SharedString::from(tiles.title.clone())),
            )
            .child(div().flex().gap(px(4.)).children(cells))
            .into_any_element()
    }
}

impl Render for Menu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _span = crate::frame_trace::span("render menu");
        claim_focus(window, &self.focus, &mut self.claimed);
        let framed = || {
            shell()
                .id("menu")
                .track_focus(&self.focus)
                .on_key_down(cx.listener(|menu, event: &KeyDownEvent, _, cx| {
                    menu.key_down(event, cx);
                }))
                // The pointer takes the highlight back from the keyboard.
                .on_mouse_move(cx.listener(|menu, _: &MouseMoveEvent, _, cx| {
                    if menu.nav.current().is_some() {
                        menu.nav.clear();
                        cx.notify();
                    }
                }))
        };
        if let Some((label, confirm, _)) = self.confirming.clone() {
            return framed()
                .child(
                    div()
                        .h(px(ITEM))
                        .px_3()
                        .flex()
                        .items_center()
                        .text_color(crate::dock_theme::color(
                            crate::popup_theme::current().muted,
                        ))
                        .child(SharedString::from(format!("{label}?"))),
                )
                .child(
                    row("menu-confirm", confirm, self.nav.look(CONFIRM_ROW))
                        .text_color(crate::dock_theme::color(
                            crate::popup_theme::current().danger,
                        ))
                        .on_click(
                            cx.listener(|menu, _, _, cx| menu.choose(CONFIRM_ROW, false, cx)),
                        ),
                )
                .child(
                    row("menu-cancel", "Cancel".into(), self.nav.look(CANCEL_ROW))
                        .on_click(cx.listener(|menu, _, _, cx| menu.choose(CANCEL_ROW, false, cx))),
                );
        }
        let open_row = self.open_sub_row();
        let scale = window.scale_factor();
        let rows = self
            .entries
            .clone()
            .into_iter()
            .enumerate()
            .map(|(index, entry)| match entry {
                MenuEntry::Separator => div()
                    .h(px(SEPARATOR))
                    .flex()
                    .items_center()
                    // `.context-menu-separator`: the text at 16%.
                    .child(div().h(px(1.)).w_full().bg(crate::dock_theme::color(
                        loof_style::Rgba {
                            a: 0.16,
                            ..crate::popup_theme::current().text
                        },
                    )))
                    .into_any_element(),
                MenuEntry::Note(text) => div()
                    .h(px(ITEM))
                    .px_3()
                    .flex()
                    .items_center()
                    .text_size(px(12.))
                    .text_color(crate::dock_theme::color(
                        crate::popup_theme::current().muted,
                    ))
                    .child(SharedString::from(text))
                    .into_any_element(),
                MenuEntry::Action { label, .. } => {
                    row(("menu-item", index), label, self.nav.look(index))
                        .on_click(cx.listener(move |menu, event: &gpui::ClickEvent, _, cx| {
                            if !event.is_keyboard() {
                                menu.choose(index, false, cx);
                            }
                        }))
                        .on_hover(cx.listener(move |menu, entered: &bool, _, cx| {
                            menu.hovered(index, *entered, cx);
                        }))
                        .into_any_element()
                }
                MenuEntry::Submenu { label, value, .. } => {
                    let theme = crate::popup_theme::current();
                    let color = crate::dock_theme::color;
                    let item = div()
                        .id(("menu-item", index))
                        .h(px(ITEM))
                        .px_3()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .rounded(px(theme.radius))
                        .child(SharedString::from(label))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .children(value.map(|value| {
                                    div()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::NORMAL)
                                        .text_color(color(theme.muted))
                                        .child(SharedString::from(value))
                                }))
                                .child(
                                    gpui::img(crate::glyphs::chevron(0., theme.muted, 12., scale))
                                        .size(px(12.)),
                                ),
                        );
                    let mut item = highlight(item, self.nav.look(index), row_hover(), theme.radius);
                    if open_row == Some(index) {
                        // The row whose submenu is open keeps the hover.
                        item = item.bg(row_hover());
                    }
                    item.on_click(cx.listener(move |menu, event: &gpui::ClickEvent, _, cx| {
                        if !event.is_keyboard() {
                            menu.open_sub(index, false, true, cx);
                        }
                    }))
                    .on_hover(cx.listener(move |menu, entered: &bool, _, cx| {
                        menu.hovered(index, *entered, cx);
                    }))
                    .into_any_element()
                }
                MenuEntry::Tiles(tiles) => self.tiles_row(index, &tiles, cx),
            })
            .collect::<Vec<_>>();
        framed().children(rows)
    }
}

/// Alignment of a popup on the button that opens it (the `alignment` option of a Module).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Start,
    Center,
    End,
}

impl Align {
    pub fn parse(value: Option<&str>) -> Self {
        match value {
            Some("center") => Self::Center,
            Some("end") => Self::End,
            _ => Self::Start,
        }
    }

    /// The `alignment` option of a Module's declaration, `default` when absent or unknown.
    pub fn from_options(options: &serde_json::Value, default: Self) -> Self {
        match options.get("alignment").and_then(serde_json::Value::as_str) {
            Some("start") => Self::Start,
            Some("center") => Self::Center,
            Some("end") => Self::End,
            _ => default,
        }
    }

    /// Its value in a Module's declaration.
    pub fn name(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Center => "center",
            Self::End => "end",
        }
    }

    /// Left edge of a popup of width `width` aligned on the `[left, right]` button, like
    /// `desired_frame_left` of the former web host.
    pub fn left(self, left: Pixels, right: Pixels, width: Pixels) -> Pixels {
        match self {
            Self::Start => left,
            Self::Center => left + (right - left - width) / 2.,
            Self::End => right - width,
        }
    }
}

/// Button that opens a popup, in logical screen coordinates: its `[left, right]` width, the
/// edge of the surface to open against, and the screen then the work area that bound it.
/// Against a side surface (`side`), `span` is the `[top, bottom]` height of the button and `edge`
/// the abscissa of its inner edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    pub span: (Pixels, Pixels),
    pub edge: Pixels,
    pub side: Edge,
    pub screen: Bounds<Pixels>,
    pub work: Bounds<Pixels>,
}

impl Anchor {
    /// Anchor of a surface window: the window's screen, converted Win32 work area.
    pub fn in_window(span: (Pixels, Pixels), edge: Pixels, window: &Window, cx: &App) -> Self {
        // The screen Win32 says the window is on, read now: GPUI's cached display can stay on the
        // screen above a Bar of the top edge, which then opened its popups there.
        let screen = crate::native::hwnd_of(window)
            .and_then(crate::native::window_monitor_area)
            .map(|(screen, _)| screen)
            .or_else(|| window.display(cx).map(|display| display.bounds()))
            .unwrap_or_else(|| window.bounds());
        let scale = window.scale_factor();
        let work = crate::native::hwnd_of(window)
            .and_then(crate::native::work_insets)
            .map_or(screen, |[top, right, bottom, left]| {
                let inset = |value: i32| px(value as f32 / scale);
                Bounds::new(
                    point(screen.origin.x + inset(left), screen.origin.y + inset(top)),
                    size(
                        screen.size.width - inset(left) - inset(right),
                        screen.size.height - inset(top) - inset(bottom),
                    ),
                )
            });
        Self {
            span,
            edge,
            side: Edge::Bottom,
            screen,
            work,
        }
    }

    /// The same anchor against a surface resting on `side` of the screen.
    pub fn beside(self, side: Edge) -> Self {
        Self { side, ..self }
    }

    /// Trigger point: middle of the button, on the surface's edge.
    pub fn trigger(&self) -> Point<Pixels> {
        let middle = (self.span.0 + self.span.1) / 2.;
        if self.side.lateral() {
            point(self.edge, middle)
        } else {
            point(middle, self.edge)
        }
    }

    /// Height a popup may take against this anchor at `gap`: the screen beside a lateral surface,
    /// else the larger of the spaces above and below the edge, the two sides `place` chooses from.
    pub fn room(&self, gap: f32) -> f32 {
        let screen = self.screen;
        if self.side.lateral() {
            return f32::from(screen.size.height);
        }
        let above = self.edge - screen.origin.y - px(gap);
        let below = screen.origin.y + screen.size.height - self.edge - px(gap);
        f32::from(above.max(below)).max(0.)
    }

    /// Popup of size `popup` aligned on the button, above the edge (or below for lack of room) at
    /// `gap`, on the screen with `margin` along the surface: see [`Self::along`]. Against a side
    /// surface, it opens beside the button, toward the inside of the screen, aligned on its height.
    pub fn place(
        &self,
        align: Align,
        popup: gpui::Size<Pixels>,
        gap: f32,
        margin: f32,
    ) -> Bounds<Pixels> {
        let screen = self.screen;
        let aligned = |extent: Pixels| align.left(self.span.0, self.span.1, extent);
        if self.side.lateral() {
            let top = self.along(
                aligned(popup.height),
                popup.height,
                (screen.origin.y, screen.size.height),
                margin,
            );
            let max_x = screen.origin.x + screen.size.width - popup.width;
            let x = if self.side == Edge::Left {
                self.edge + px(gap)
            } else {
                self.edge - popup.width - px(gap)
            };
            return Bounds::new(point(x.min(max_x).max(screen.origin.x), top), popup);
        }
        let x = self.along(
            aligned(popup.width),
            popup.width,
            (screen.origin.x, screen.size.width),
            margin,
        );
        let above = self.edge - popup.height - px(gap);
        let below = self.edge + px(gap);
        let bottom = screen.origin.y + screen.size.height;
        let y = if self.opens_below() && below + popup.height <= bottom {
            below
        } else if above >= screen.origin.y {
            above
        } else {
            let margin = Self::kept(margin, screen.size.height, popup.height);
            below.min(bottom - popup.height - margin)
        };
        Bounds::new(point(x, y), popup)
    }

    /// A surface of the top edge opens its popups below itself, toward the inside of its screen;
    /// one of the bottom edge above. Told by `side`, or by where the edge is on the screen, so a Bar
    /// of the top edge of a screen with another one above it never opens onto that one.
    fn opens_below(&self) -> bool {
        self.side == Edge::Top || self.edge < self.screen.origin.y + self.screen.size.height / 2.
    }

    /// The margin a popup of `extent` keeps in `room`: too large for it, the popup shares what is
    /// left evenly rather than overflow.
    fn kept(margin: f32, room: Pixels, extent: Pixels) -> Pixels {
        px(margin).min(((room - extent) / 2.).max(px(0.)))
    }

    /// Where the popup aligned at `start` sits along the surface, on a screen given as `(origin,
    /// length)`. It never comes closer to the screen's edge than `margin`. And when its aligned
    /// edge ends closer to the screen's edge than the button is wide, no other Module fits past
    /// the button: the popup sits exactly on the margin, so that the setting decides this distance
    /// rather than the padding of the Bar, and both ends of the screen read the same.
    fn along(
        &self,
        start: Pixels,
        extent: Pixels,
        (origin, length): (Pixels, Pixels),
        margin: f32,
    ) -> Pixels {
        let margin = Self::kept(margin, length, extent);
        let (first, last) = (origin + margin, origin + length - extent - margin);
        let button = self.span.1 - self.span.0;
        if start - origin < button {
            first
        } else if origin + length - (start + extent) < button {
            last
        } else {
            start.min(last).max(first)
        }
    }
}

/// Opens a menu against `anchor` (logical screen coordinates), on the free side of a surface set
/// at edge `side`. An empty menu does not open.
pub fn open_menu(
    cx: &mut App,
    owner: String,
    anchor: Point<Pixels>,
    side: Edge,
    screen: Bounds<Pixels>,
    entries: Vec<MenuEntry>,
    commands: Sender<Command>,
) {
    open_menu_in(cx, false, owner, anchor, side, screen, entries, commands);
}

/// Like [`open_menu`], but over the open popup, which stays open underneath: the menu of an icon of
/// a Flyout. Choosing an action closes the menu and the popup below, whose content no longer
/// reflects the state the action changes.
pub fn open_menu_over(
    cx: &mut App,
    owner: String,
    anchor: Point<Pixels>,
    side: Edge,
    screen: Bounds<Pixels>,
    entries: Vec<MenuEntry>,
    commands: Sender<Command>,
) {
    open_menu_in(cx, true, owner, anchor, side, screen, entries, commands);
}

#[allow(clippy::too_many_arguments)]
fn open_menu_in(
    cx: &mut App,
    over: bool,
    owner: String,
    anchor: Point<Pixels>,
    side: Edge,
    screen: Bounds<Pixels>,
    entries: Vec<MenuEntry>,
    commands: Sender<Command>,
) {
    if entries.is_empty() {
        return;
    }
    let bounds = popup_bounds(
        anchor,
        side,
        size(px(WIDTH), px(menu_height(&entries))),
        screen,
    );
    // Over another popup it is the child of the one open, if there is one.
    let level = if over && is_open() { CHILD } else { PARENT };
    let at = Where {
        owner: owner.clone(),
        level,
        bounds,
        screen,
    };
    let build = move |id, cx: &mut Context<Menu>| Menu::new(id, entries, commands, at, false, cx);
    let kind = crate::popup_theme::Kind::Flyout;
    if over {
        open_child(cx, owner, kind, bounds, Some(anchor), build);
    } else {
        open_popup(cx, owner, kind, bounds, Some(anchor), build);
    }
}

/// A Dock, the menu of one of its icons and the submenu that menu opens, laid out as they would be
/// on screen, for the captures (`crate::theme_captures`). Tests only.
#[cfg(test)]
pub(crate) struct Scene {
    dock: gpui::AnyView,
    dock_at: Bounds<Pixels>,
    menu: gpui::AnyView,
    menu_at: Bounds<Pixels>,
    sub: gpui::AnyView,
    sub_at: Bounds<Pixels>,
    ground: u32,
}

#[cfg(test)]
impl Render for Scene {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let place = |view: &gpui::AnyView, at: Bounds<Pixels>| {
            div()
                .absolute()
                .left(at.origin.x)
                .top(at.origin.y)
                .w(at.size.width)
                .h(at.size.height)
                .child(view.clone())
        };
        div()
            .size_full()
            .relative()
            .bg(gpui::rgb(self.ground))
            .child(place(&self.dock, self.dock_at))
            .child(place(&self.menu, self.menu_at))
            .child(place(&self.sub, self.sub_at))
    }
}

/// The scene of the window `window` wide and tall: `dock` along the bottom, `dock_height` tall, the
/// menu of `entries` above it at `menu_left`, and the submenu of its last `Submenu` row beside it.
/// `keyboard`: the submenu was entered by a key, its focus shown on the tile chosen.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn scene(
    cx: &mut App,
    dock: gpui::AnyView,
    dock_height: f32,
    entries: Vec<MenuEntry>,
    menu_left: f32,
    window: (f32, f32),
    keyboard: bool,
    ground: u32,
) -> Scene {
    let screen = Bounds::new(point(px(0.), px(0.)), size(px(window.0), px(window.1)));
    let (commands, core) = std::sync::mpsc::channel();
    std::mem::forget(core);
    let height = menu_height(&entries);
    let menu_at = Bounds::new(
        point(px(menu_left), px(window.1 - dock_height - 8. - height)),
        size(px(WIDTH), px(height)),
    );
    let row = entries
        .iter()
        .rposition(|entry| matches!(entry, MenuEntry::Submenu { .. }))
        .expect("a submenu row");
    let MenuEntry::Submenu {
        label,
        entries: inner,
        ..
    } = entries[row].clone()
    else {
        unreachable!("a submenu row");
    };
    let sub_at = submenu_bounds(
        menu_at,
        menu_at.top() + px(height_above(&entries, row)),
        size(px(SUBMENU_WIDTH), px(menu_height(&inner))),
        screen,
    );
    let owner = format!("scene:{label}");
    // The row that opened the submenu keeps its hover, as long as the submenu is open.
    OPEN.with_borrow_mut(|open| {
        open[CHILD] = Some(Open {
            id: 2,
            owner: owner.clone(),
            slot: CHILD,
            hwnd: 0,
            exit_ms: 0.,
            pinned: false,
            held: false,
        });
    });
    let at = |level: usize, bounds: Bounds<Pixels>, owner: &str| Where {
        owner: owner.to_owned(),
        level,
        bounds,
        screen,
    };
    let menu_commands = commands.clone();
    let menu = cx.new(|cx| {
        let mut menu = Menu::new(
            1,
            entries,
            menu_commands,
            at(PARENT, menu_at, "scene"),
            false,
            cx,
        );
        menu.sub = Some((row, owner.clone()));
        menu
    });
    let sub = cx.new(|cx| Menu::new(2, inner, commands, at(CHILD, sub_at, &owner), keyboard, cx));
    Scene {
        dock,
        dock_at: Bounds::new(
            point(px(0.), px(window.1 - dock_height)),
            size(px(window.0), px(dock_height)),
        ),
        menu: menu.into(),
        menu_at,
        sub: sub.into(),
        sub_at,
        ground,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The glass shows the content of a popup only from an image of this showing, never from
    /// what it held of an earlier one, and the window keeps its picture until then.
    #[test]
    fn the_glass_takes_the_content_from_the_first_image_of_this_showing() {
        let start = Instant::now();
        let frame = Duration::from_millis(7);
        // 40 images were published by earlier showings; the glass still holds the last one.
        let mut handover = Handover::new(start, 40);
        assert_eq!(handover.step(start, None, u64::MAX), Shows::Window);
        assert_eq!(
            handover.step(start + frame, Some(40), u64::MAX),
            Shows::Window
        );
        assert_eq!(
            handover.step(start + frame * 2, Some(41), u64::MAX),
            Shows::Glass
        );
        // One frame late is still the glass keeping up.
        assert_eq!(
            handover.step(start + frame * 3, Some(41), u64::MAX),
            Shows::Glass
        );
        assert_eq!(
            handover.step(start + frame * 4, Some(43), u64::MAX),
            Shows::Glass
        );
    }

    /// A glass that stays on one image while the popup draws new ones would show the popup
    /// as it was then (a first frame of its entry, almost transparent, with no tint to speak of)
    /// for as long as its body moves. The window takes its content back.
    #[test]
    fn a_glass_that_stays_on_one_image_gives_the_content_back() {
        let start = Instant::now();
        let frame = Duration::from_millis(7);
        let mut handover = Handover::new(start, 0);
        assert_eq!(handover.step(start, Some(1), u64::MAX), Shows::Glass);
        let mut shows = Shows::Glass;
        let mut frames = 0;
        while shows == Shows::Glass {
            frames += 1;
            shows = handover.step(start + frame * frames, Some(1), u64::MAX);
            assert!(frames < 200, "the glass kept an old image for ever");
        }
        assert_eq!(shows, Shows::Nobody);
        // Not before the grace, in time and in frames.
        assert!(frame * frames >= OVER_GRACE, "{frames} frames");
        assert!(frames >= OVER_FRAMES);
    }

    /// A frame that took long (the first popup of a session, a busy machine) is not a glass
    /// that lags: the grace counts the frames of the popup as well as the time.
    #[test]
    fn a_long_frame_is_not_a_glass_that_lags() {
        let start = Instant::now();
        let mut handover = Handover::new(start, 0);
        assert_eq!(handover.step(start, None, u64::MAX), Shows::Window);
        // 730 ms in one frame, as the first popup of a session was measured.
        let late = start + Duration::from_millis(730);
        assert_eq!(handover.step(late, None, u64::MAX), Shows::Window);
        assert_eq!(
            handover.step(late + Duration::from_millis(7), Some(2), u64::MAX),
            Shows::Glass
        );
    }

    /// At rest the window draws nothing new; the glass that shows its last image keeps the
    /// content, however long the popup stays open.
    #[test]
    fn a_glass_at_rest_keeps_the_content() {
        let start = Instant::now();
        let frame = Duration::from_millis(7);
        let mut handover = Handover::new(start, 10);
        assert_eq!(handover.step(start, Some(11), 11), Shows::Glass);
        for frames in 1..400 {
            assert_eq!(
                handover.step(start + frame * frames, Some(11), 11),
                Shows::Glass,
                "frame {frames}"
            );
        }
        // An image of an earlier showing is never one the glass is up to date with.
        let mut stale = Handover::new(start, 10);
        let mut shows = Shows::Window;
        for frames in 0..400 {
            shows = stale.step(start + frame * frames, Some(10), 10);
            if shows != Shows::Window {
                break;
            }
        }
        assert_eq!(shows, Shows::Nobody);
    }

    /// A glass that never draws the content is given up too, as before.
    #[test]
    fn a_glass_that_never_draws_the_content_is_given_up() {
        let start = Instant::now();
        let mut handover = Handover::new(start, 3);
        let mut shows = Shows::Window;
        for frame in 0..100 {
            shows = handover.step(start + Duration::from_millis(7) * frame, None, u64::MAX);
            if shows != Shows::Window {
                break;
            }
        }
        assert_eq!(shows, Shows::Nobody);
    }

    /// From one application to the next, the previews move and resize in one movement,
    /// fast then settling, and land exactly; under reduced motion they are there at once.
    #[test]
    fn a_popup_glides_to_its_next_place_in_one_movement() {
        let from = Bounds::new(point(px(100.), px(500.)), size(px(300.), px(120.)));
        let to = Bounds::new(point(px(400.), px(380.)), size(px(600.), px(240.)));
        let now = Instant::now();
        let glide = Glide::new(from, to, now, false);
        assert_eq!(glide.at(now), (from, false));
        let (half, arrived) = glide.at(now + Glide::DURATION / 2);
        assert!(!arrived);
        // Eased out: past the middle at half the time, never beyond the target.
        assert!(half.origin.x > px(250.) && half.origin.x < px(400.));
        assert!(half.size.width > px(450.) && half.size.width < px(600.));
        assert!(half.origin.y < px(440.) && half.origin.y > px(380.));
        assert_eq!(glide.at(now + Glide::DURATION), (to, true));
        assert_eq!(glide.at(now + Glide::DURATION * 3), (to, true));
        let mut last = 0.;
        for step in 0..=22 {
            let progress = glide.progress(now + Duration::from_millis(step * 10));
            assert!(progress >= last, "the passage never goes back");
            last = progress;
        }
        assert_eq!(Glide::new(from, to, now, true).at(now), (to, true));
    }

    #[test]
    fn reduced_motion_opens_and_closes_popups_without_motion() {
        let motion = Score::DEFAULT;
        assert_eq!(still_if_reduced(motion, false), motion);
        let still = still_if_reduced(motion, true);
        assert_eq!(still, Score::STILL);
        assert!(!still.enter.moves() && !still.exit_act().moves());
        assert_eq!((still.enter_ms, still.exit_ms), (0., 0.));
        assert_eq!(entry_progress(0., still.enter_duration_ms()), 1.);
        assert_eq!(still.exit_duration_ms(), 0.);
        assert!(!still.enters());
    }

    /// The native decoration plays the frames the content is drawn with: the poses of the score,
    /// sampled, played linearly.
    #[test]
    fn the_native_keyframes_are_the_poses_of_the_content() {
        use loof_style::popup_score::{Act, Origin, Span};
        // A zoom from a point that bounces, unfaded, played backwards to leave.
        let genie = Score {
            origin: Origin::Cursor,
            enter_ms: 420.,
            exit_ms: 220.,
            enter: Act {
                zoom: Span::over(0., 0.6, Span::LINEAR),
                zoom_from: 0.,
                bounce: Span::over(0.6, 1., Span::LINEAR),
                bounce_overshoot: 4.,
                ..Act::STILL
            },
            exit: None,
        };
        let entry = entry_motion(&genie, (10., 20.), (0., 0.), 2.);
        assert_eq!(entry.duration_ms, 420.);
        assert_eq!(entry.easing, (0., 0., 1., 1.), "linear: the curve is baked");
        assert_eq!(entry.center, (10., 20.));
        // A fade that is off, and no slide, animate nothing.
        assert!(entry.opacity.is_empty() && entry.offset.is_empty());
        assert_eq!(entry.scale.len(), popup_motion::NATIVE_STEPS + 1);
        // A scale of 0 is played, held off 0 (the native lock divides by it).
        assert_eq!(entry.scale[0], (0., MIN_PAINT_SCALE));
        assert!(
            entry
                .scale
                .iter()
                .all(|(_, scale)| *scale >= MIN_PAINT_SCALE)
        );
        assert_eq!(*entry.scale.last().unwrap(), (1., 1.));
        // The bounce is among the keyframes, and each is the pose of the content at that instant.
        assert!(entry.scale.iter().any(|(_, scale)| *scale > 1.02));
        for (at, scale) in &entry.scale {
            let pose = genie.enter_frame(*at, (0., 0.)).pose;
            assert_eq!(*scale, pose.scale.max(MIN_PAINT_SCALE));
        }
        // The default zoom fades and zooms, from the center, and slides nowhere.
        let zoom = entry_motion(&Score::DEFAULT, (0., 0.), (0., 0.), 1.);
        assert_eq!(zoom.opacity.first(), Some(&(0., 0.)));
        assert_eq!(zoom.opacity.last(), Some(&(1., 1.)));
        assert_eq!(zoom.scale.first(), Some(&(0., 0.92)));
        assert!(zoom.offset.is_empty());
        // A slide, whatever the fade, in physical pixels.
        let slide = Score {
            enter: Act {
                slide: Span::whole(Span::EMPHASIZED),
                ..Act::STILL
            },
            ..Score::DEFAULT
        };
        let entry = entry_motion(&slide, (0., 0.), (0., 32.), 2.);
        assert!(entry.scale.is_empty() && entry.opacity.is_empty());
        assert_eq!(entry.offset.first(), Some(&(0., (0., 64.))));
        assert_eq!(entry.offset.last(), Some(&(1., (0., 0.))));
        // Nothing to move, no animation.
        assert_eq!(
            entry_motion(&Score::STILL, (0., 0.), (0., 0.), 1.).duration_ms,
            0.
        );
        // A mirrored exit goes back to the entrance's start, about its origin, without a fade.
        let exit = exit_motion(&genie, (10., 20.), (0., 16.), 2.);
        assert_eq!(exit.duration_ms, 220.);
        assert_eq!(exit.center, (10., 20.));
        assert!(exit.opacity.is_empty());
        assert_eq!(exit.scale.first(), Some(&(0., 1.)));
        assert_eq!(exit.scale.last(), Some(&(1., MIN_PAINT_SCALE)));
        // The slide of a mirrored exit goes back where it came from.
        let exit = exit_motion(&slide, (0., 0.), (0., 16.), 2.);
        assert_eq!(exit.offset.last(), Some(&(1., (0., 32.))));
        // An exit of its own that fades alone.
        let fade_out = Score {
            exit: Some(Act {
                fade: Span::whole([0.4, 0., 1., 1.]),
                ..Act::STILL
            }),
            ..Score::DEFAULT
        };
        let exit = exit_motion(&fade_out, (5., 5.), (0., 0.), 1.);
        assert!(exit.scale.is_empty() && exit.offset.is_empty());
        assert_eq!(exit.opacity.first(), Some(&(0., 1.)));
        assert_eq!(exit.opacity.last(), Some(&(1., 0.)));
        assert_eq!(exit.duration_ms, 140.);
        // A zoom out shrinks toward its size.
        let zoom_out = Score {
            exit: Some(Act {
                zoom: Span::whole(Span::LINEAR),
                zoom_from: 0.96,
                ..Act::STILL
            }),
            ..Score::DEFAULT
        };
        let exit = exit_motion(&zoom_out, (5., 5.), (0., 0.), 1.);
        assert_eq!(exit.scale.last(), Some(&(1., 0.96)));
    }

    /// Popup motion opens and closes a liquid popup like any other; the liquid is there
    /// unless motion is reduced or its amount leaves it still.
    #[test]
    fn the_liquid_is_kept_unless_motion_is_reduced_or_it_does_not_move() {
        use loof_style::DockLiquid;
        let water = PopupLiquid::preset(DockLiquid::Water, 1.);
        assert_eq!(liquid_if_moving(Some(water), false), Some(water));
        assert_eq!(liquid_if_moving(Some(water), true), None);
        assert_eq!(liquid_if_moving(None, false), None);
        let still = PopupLiquid::preset(DockLiquid::Water, 0.);
        assert_eq!(liquid_if_moving(Some(still), false), None);
    }

    /// The room around a liquid surface is the margin, cut where the screen ends: an Overlay that
    /// fills its screen gets none, and is pinned all round.
    #[test]
    fn a_liquid_window_leaves_room_where_the_screen_does() {
        let screen = Bounds::new(point(px(0.), px(0.)), size(px(1920.), px(1080.)));
        let flyout = Bounds::new(
            point(px(100.), px(1080. - 480. - 3.)),
            size(px(360.), px(480.)),
        );
        assert_eq!(liquid_inset(flyout, Some(screen), 6.), [6., 6., 6., 3.]);
        assert_eq!(liquid_inset(screen, Some(screen), 6.), [0.; 4]);
        assert_eq!(liquid_inset(flyout, None, 6.), [0.; 4]);
        let inset = [6., 6., 6., 3.];
        let window = grown(flyout, inset);
        assert_eq!(window.origin, point(px(94.), px(1080. - 480. - 9.)));
        assert_eq!(window.size, size(px(372.), px(489.)));
        // The material lies on the surface, inside the window.
        let geometry = material_geometry(window.size, 2., 8., inset);
        assert_eq!(
            (geometry.left, geometry.top, geometry.right, geometry.bottom),
            (12., 12., 732., 972.)
        );
        assert_eq!(geometry.radius_top_left, 16.);
    }

    /// A native layer over a liquid popup follows the pose around the surface's pivot, not the
    /// window's.
    #[test]
    fn a_staged_pose_turns_around_the_surface_inside_the_window() {
        let staged = Staged {
            id: 1,
            pose: Pose {
                opacity: 1.,
                scale: 0.5,
                offset: (0., 0.),
            },
            origin: (0., 0.),
            animating: true,
            inset: [10., 20., 0., 0.],
        };
        assert_eq!(staged.place((110., 120.), (10., 20.)), (10., 20.));
        assert_eq!(staged.place((110., 120.), (110., 120.)), (60., 70.));
    }

    use serde_json::json;

    fn action(label: &str) -> MenuEntry {
        MenuEntry::action(label, vec![("dock.pin", json!({}))])
    }

    #[test]
    fn menus_align_on_their_button_like_the_former_settings_popup() {
        let (left, right, width) = (px(100.), px(140.), px(200.));
        assert_eq!(Align::parse(None).left(left, right, width), px(100.));
        assert_eq!(
            Align::parse(Some("center")).left(left, right, width),
            px(20.)
        );
        assert_eq!(Align::parse(Some("end")).left(left, right, width), px(-60.));
        assert_eq!(Align::parse(Some("bogus")), Align::Start);
    }

    #[test]
    fn the_alignment_option_falls_back_on_the_default_of_the_module() {
        let read = |options: serde_json::Value| Align::from_options(&options, Align::End);
        assert_eq!(read(serde_json::Value::Null), Align::End);
        assert_eq!(
            read(serde_json::json!({ "alignment": "bogus" })),
            Align::End
        );
        for align in [Align::Start, Align::Center, Align::End] {
            assert_eq!(
                read(serde_json::json!({ "alignment": align.name() })),
                align
            );
        }
    }

    /// An anchor on a chip at `span` of a top Bar, on a 1000 x 800 screen.
    fn top_bar_anchor(span: (f32, f32)) -> Anchor {
        let screen = Bounds::new(point(px(0.), px(0.)), size(px(1000.), px(800.)));
        Anchor {
            span: (px(span.0), px(span.1)),
            edge: px(40.),
            side: Edge::Top,
            screen,
            work: screen,
        }
    }

    /// A Bar of the top edge of a screen that has another one above it opens its popups below
    /// itself, whether the side says so or not; one of the bottom edge still opens above.
    #[test]
    fn a_bar_of_the_top_edge_opens_below_even_with_a_screen_above() {
        let screen = Bounds::new(point(px(0.), px(1080.)), size(px(1000.), px(800.)));
        let popup = size(px(320.), px(200.));
        for side in [Edge::Top, Edge::Bottom] {
            let top = Anchor {
                span: (px(100.), px(140.)),
                edge: px(1116.),
                side,
                screen,
                work: screen,
            };
            let placed = top.place(Align::Start, popup, 8., 12.);
            assert_eq!(placed.origin.y, px(1124.), "{side:?}");
        }
        let bottom = Anchor {
            span: (px(100.), px(140.)),
            edge: px(1844.),
            side: Edge::Bottom,
            screen,
            work: screen,
        };
        assert_eq!(
            bottom.place(Align::Start, popup, 8., 12.).origin.y,
            px(1636.)
        );
        // The free function of the popups placed at a point does the same.
        let below = popup_bounds(point(px(100.), px(1116.)), Edge::Bottom, popup, screen);
        assert!(below.origin.y > px(1116.));
    }

    #[test]
    fn a_popup_keeps_its_margin_from_the_edges_of_the_screen() {
        let popup = size(px(320.), px(200.));
        // The weather chip at the far left, end-aligned: the Flyout stops at the margin.
        let left = top_bar_anchor((20., 60.));
        assert_eq!(left.place(Align::End, popup, 8., 0.).origin.x, px(0.));
        assert_eq!(left.place(Align::End, popup, 8., 12.).origin.x, px(12.));
        // The same at the far right, start-aligned.
        let right = top_bar_anchor((960., 990.));
        let placed = right.place(Align::Start, popup, 8., 12.);
        assert_eq!(placed.origin.x, px(1000. - 320. - 12.));
        // Well inside the screen, the margin changes nothing, and the gap stays the gap.
        let middle = top_bar_anchor((400., 500.));
        let placed = middle.place(Align::Start, popup, 8., 12.);
        assert_eq!(placed.origin, point(px(400.), px(48.)));
    }

    #[test]
    fn a_popup_on_the_outermost_module_sits_on_the_margin_at_both_ends() {
        let popup = size(px(480.), px(200.));
        // A bell 40 wide, 13 from the right edge of the screen: end-aligned, the margin decides,
        // smaller or larger than the padding of the Bar.
        let bell = top_bar_anchor((947., 987.));
        for margin in [0., 8., 30.] {
            let placed = bell.place(Align::End, popup, 8., margin);
            assert_eq!(placed.origin.x, px(1000. - 480. - margin), "{margin}");
        }
        // The same for the first Module of the Bar, start-aligned.
        let brand = top_bar_anchor((13., 53.));
        for margin in [0., 8., 30.] {
            let placed = brand.place(Align::Start, popup, 8., margin);
            assert_eq!(placed.origin.x, px(margin), "{margin}");
        }
        // A Module further in keeps its alignment: its neighbour fits past it.
        let further = top_bar_anchor((880., 920.));
        let placed = further.place(Align::End, popup, 8., 8.);
        assert_eq!(placed.origin.x, px(920. - 480.));
        // Without a measured button, only the bounds apply.
        let unmeasured = top_bar_anchor((987., 987.));
        let placed = unmeasured.place(Align::End, popup, 8., 8.);
        assert_eq!(placed.origin.x, px(987. - 480.));
    }

    #[test]
    fn a_popup_too_large_for_its_margins_shares_what_is_left() {
        let anchor = top_bar_anchor((20., 60.));
        let placed = anchor.place(Align::Start, size(px(990.), px(200.)), 8., 12.);
        assert_eq!(placed.origin.x, px(5.));
        // Taller than the room under the Bar: it stays on the screen, its margin at the bottom.
        let placed = anchor.place(Align::Start, size(px(320.), px(780.)), 8., 6.);
        assert_eq!(placed.origin.y, px(800. - 780. - 6.));
    }

    #[test]
    fn beside_a_side_surface_the_margin_applies_along_its_height() {
        let anchor = top_bar_anchor((10., 50.)).beside(Edge::Left);
        let placed = anchor.place(Align::End, size(px(320.), px(200.)), 8., 12.);
        assert_eq!(placed.origin, point(px(48.), px(12.)));
    }

    #[test]
    fn height_counts_items_separators_padding_and_confirmation_room() {
        assert_eq!(menu_height(&[]), 12.);
        assert_eq!(
            menu_height(&[action("a"), MenuEntry::Separator, action("b")]),
            12. + 30. + 9. + 30.
        );
        let danger = MenuEntry::Action {
            label: "Shut down".into(),
            commands: Vec::new(),
            confirm: Some("Shut down".into()),
        };
        assert_eq!(menu_height(&[danger]), 12. + 90.);
        // A note is a row like an action, with no action.
        assert_eq!(
            menu_height(&[
                action("a"),
                MenuEntry::Separator,
                MenuEntry::Note("n".into())
            ]),
            12. + 30. + 9. + 30.
        );
    }

    #[test]
    fn popups_open_above_the_anchor_or_below_and_stay_on_screen() {
        let screen = Bounds::new(point(px(0.), px(0.)), size(px(1920.), px(1080.)));
        let popup = size(px(WIDTH), px(100.));
        let above = popup_bounds(point(px(100.), px(1000.)), Edge::Bottom, popup, screen);
        assert_eq!(above.origin, point(px(100.), px(892.)));
        let right_edge = popup_bounds(point(px(1900.), px(1000.)), Edge::Bottom, popup, screen);
        assert_eq!(right_edge.origin.x, px(1920. - WIDTH));
        // Bar at the top: no room above its bottom edge, the popup goes down.
        let below = popup_bounds(point(px(10.), px(44.)), Edge::Top, popup, screen);
        assert_eq!(below.origin.y, px(52.));
    }

    fn tiles_entry(chosen: usize) -> MenuEntry {
        MenuEntry::Tiles(Tiles {
            title: "Contrast".into(),
            tiles: ["Auto", "Inverted", "Original"]
                .into_iter()
                .map(|label| Tile {
                    label: label.into(),
                    commands: vec![("dock.pin", json!({ "label": label }))],
                })
                .collect(),
            chosen,
            ground: loof_style::Rgba::new(0., 0., 0., 1.),
            pictures: None,
        })
    }

    fn submenu(value: Option<&str>) -> MenuEntry {
        MenuEntry::Submenu {
            label: "Icon".into(),
            value: value.map(str::to_owned),
            entries: vec![tiles_entry(0)],
        }
    }

    #[test]
    fn a_submenu_row_is_a_row_and_its_tiles_are_a_titled_row_of_their_own() {
        assert_eq!(menu_height(&[submenu(None)]), 12. + 30.);
        // The submenu of the design: 200 wide, 114 tall.
        assert_eq!(SUBMENU_WIDTH, 200.);
        assert_eq!(menu_height(&[tiles_entry(0)]), 114.);
        assert_eq!(
            menu_height(&[action("a"), MenuEntry::Separator, submenu(None)]),
            12. + 30. + 9. + 30.
        );
        // Rows above a row: what a submenu's top lines up with.
        let entries = [
            action("a"),
            MenuEntry::Separator,
            submenu(None),
            action("b"),
        ];
        assert_eq!(height_above(&entries, 0), 0.);
        assert_eq!(height_above(&entries, 2), 30. + 9.);
        assert_eq!(height_above(&entries, 3), 30. + 9. + 30.);
        assert_eq!(
            height_above(&[tiles_entry(0), action("a")], 1),
            TILES_HEIGHT
        );
    }

    #[test]
    fn the_keyboard_stops_on_actions_submenus_and_tiles_only() {
        let entries = [
            action("a"),
            MenuEntry::Separator,
            MenuEntry::Note("n".into()),
            submenu(None),
            tiles_entry(1),
        ];
        let rows: Vec<bool> = entries.iter().map(takes_focus).collect();
        assert_eq!(rows, [true, false, false, true, true]);
        // The tiles are one stop for Up and Down, whatever they hold.
        let mut nav = nav::Nav::default();
        nav.press(nav::Key::Last, &rows, false);
        assert_eq!(nav.current(), Some(4));
        nav.press(nav::Key::Above, &rows, false);
        assert_eq!(nav.current(), Some(3));
        nav.press(nav::Key::Below, &rows, false);
        nav.press(nav::Key::Below, &rows, false);
        assert_eq!(nav.current(), Some(0), "wraps over the stops");
        // Enter on the stop activates it once; a held key never does.
        nav.press(nav::Key::Last, &rows, false);
        assert_eq!(
            nav.press(nav::Key::Activate, &rows, false),
            nav::Press::Activate(4)
        );
        assert_eq!(
            nav.press(nav::Key::Activate, &rows, true),
            nav::Press::Ignored
        );
    }

    #[test]
    fn left_and_right_walk_the_tiles_and_left_on_the_first_one_leaves() {
        use nav::Key::{Above, Activate, Back, Forward};
        assert_eq!(along_tiles(0, 3, Forward), Some(1));
        assert_eq!(along_tiles(1, 3, Forward), Some(2));
        // The end stays: Right does not wrap, nor leave.
        assert_eq!(along_tiles(2, 3, Forward), Some(2));
        assert_eq!(along_tiles(2, 3, Back), Some(1));
        assert_eq!(along_tiles(1, 3, Back), Some(0));
        // Left on the first tile is not a move: it leaves the submenu.
        assert_eq!(along_tiles(0, 3, Back), None);
        // Up, Down and Enter are the rows' business.
        for key in [Above, nav::Key::Below, Activate] {
            assert_eq!(along_tiles(1, 3, key), None);
        }
        assert_eq!(along_tiles(0, 0, Forward), Some(0));
    }

    #[test]
    fn two_rows_of_tiles_are_equal_when_they_hold_the_same_things() {
        assert_eq!(tiles_entry(1), tiles_entry(1));
        assert_ne!(tiles_entry(1), tiles_entry(2));
        assert_eq!(submenu(Some("Inverted")), submenu(Some("Inverted")));
        assert_ne!(submenu(Some("Inverted")), submenu(None));
        // Pictures are the same when they are the same maker.
        let maker = Pictures::new(|cx, _| cx.background_spawn(async { None }));
        assert_eq!(maker, maker.clone());
        assert_ne!(
            maker,
            Pictures::new(|cx, _| cx.background_spawn(async { None }))
        );
    }

    /// A menu at (100, 100), 248 wide and 200 tall, on a 1000 x 800 screen; its submenu is 200 x 114.
    fn beside_a_menu(row_top: f32, parent_x: f32) -> Bounds<Pixels> {
        let screen = Bounds::new(point(px(0.), px(0.)), size(px(1000.), px(800.)));
        let parent = Bounds::new(point(px(parent_x), px(100.)), size(px(248.), px(200.)));
        submenu_bounds(parent, px(row_top), size(px(200.), px(114.)), screen)
    }

    #[test]
    fn a_submenu_opens_right_of_its_menu_at_4_px_level_with_its_row() {
        let placed = beside_a_menu(140., 100.);
        assert_eq!(placed.origin, point(px(100. + 248. + 4.), px(140.)));
        assert_eq!(placed.size, size(px(200.), px(114.)));
    }

    #[test]
    fn a_submenu_never_goes_lower_than_the_bottom_of_its_menu() {
        // A row near the bottom of the menu: the submenu's bottom stops at the menu's.
        let placed = beside_a_menu(280., 100.);
        assert_eq!(placed.origin.y, px(300. - 114.));
        assert_eq!(placed.bottom(), px(300.));
        // A menu shorter than the submenu: the top then rises over the menu's, to the margin at most.
        let screen = Bounds::new(point(px(0.), px(0.)), size(px(1000.), px(800.)));
        let short = Bounds::new(point(px(100.), px(20.)), size(px(248.), px(60.)));
        let placed = submenu_bounds(short, px(30.), size(px(200.), px(114.)), screen);
        assert_eq!(placed.origin.y, px(SUBMENU_MARGIN));
    }

    #[test]
    fn a_submenu_opens_left_for_lack_of_room_on_the_right_and_stays_on_screen() {
        // 700 + 248 + 4 + 200 does not fit in 1000 - 8: it goes left, at 4 px.
        let placed = beside_a_menu(140., 700.);
        assert_eq!(placed.origin.x, px(700. - 4. - 200.));
        // With no room on either side it keeps to the screen.
        let narrow = Bounds::new(point(px(0.), px(0.)), size(px(300.), px(800.)));
        let parent = Bounds::new(point(px(20.), px(100.)), size(px(248.), px(200.)));
        let placed = submenu_bounds(parent, px(140.), size(px(200.), px(114.)), narrow);
        assert!(placed.left() >= px(SUBMENU_MARGIN) && placed.right() <= px(300. - 8.));
        // Near the bottom of a short screen it comes back up onto it.
        let low = Bounds::new(point(px(100.), px(560.)), size(px(248.), px(200.)));
        let screen = Bounds::new(point(px(0.), px(0.)), size(px(1000.), px(800.)));
        let placed = submenu_bounds(low, px(700.), size(px(200.), px(114.)), screen);
        assert!(placed.bottom() <= px(800. - 8.));
    }

    /// The tests give the window of level `n` the handle `10 * (n + 1)`: its first slot.
    fn slot_of_window(hwnd: isize) -> usize {
        (hwnd / 10 - 1).clamp(0, LEVELS as isize - 1) as usize
    }

    fn open_popup_state(id: u64, hwnd: isize) -> Open {
        Open {
            id,
            owner: format!("owner-{id}"),
            slot: slot_of_window(hwnd),
            hwnd,
            exit_ms: 0.,
            pinned: false,
            held: false,
        }
    }

    /// A popup (id 1, window 10) with a child over it (id 2, window 20), the way an open Flyout
    /// carries the menu of one of its icons.
    fn parent_with_child() {
        OPEN.with_borrow_mut(|open| {
            open[PARENT] = Some(open_popup_state(1, 10));
            open[CHILD] = Some(open_popup_state(2, 20));
        });
    }

    fn requested_closes() -> Vec<u64> {
        CLOSE.with_borrow_mut(std::mem::take)
    }

    #[test]
    fn closing_a_popup_takes_its_child_and_closing_the_child_leaves_the_popup() {
        let mut open = [
            Some(open_popup_state(1, 10)),
            Some(open_popup_state(2, 20)),
            None,
        ];
        let ids = |closing: Vec<(usize, Open)>| -> Vec<(usize, u64)> {
            closing
                .into_iter()
                .map(|(level, open)| (level, open.id))
                .collect()
        };
        assert!(take_closing(&mut open, &[]).is_empty());
        assert!(take_closing(&mut open, &[99]).is_empty());
        // The child alone: the popup stays.
        assert_eq!(ids(take_closing(&mut open, &[2])), [(CHILD, 2)]);
        assert!(open[PARENT].is_some() && open[CHILD].is_none());
        // The popup: its child goes with it.
        let mut open = [
            Some(open_popup_state(1, 10)),
            Some(open_popup_state(2, 20)),
            None,
        ];
        assert_eq!(
            ids(take_closing(&mut open, &[1])),
            [(PARENT, 1), (CHILD, 2)]
        );
        assert!(open.iter().all(Option::is_none));
        // Both asked at once close once each.
        let mut open = [
            Some(open_popup_state(1, 10)),
            Some(open_popup_state(2, 20)),
            None,
        ];
        assert_eq!(take_closing(&mut open, &[2, 1]).len(), 2);
    }

    #[test]
    fn a_click_closes_the_levels_above_the_one_it_is_on_and_all_outside() {
        // Nothing shown: nothing to close.
        assert!(clicks_close([None; LEVELS]).is_empty());
        // A popup alone: closed by a click elsewhere only.
        assert!(clicks_close([Some((1, true)), None, None]).is_empty());
        assert_eq!(clicks_close([Some((1, false)), None, None]), [1]);
        // With a child: a click on it closes nothing, even beyond the edge of the popup.
        assert!(clicks_close([Some((1, false)), Some((2, true)), None]).is_empty());
        assert!(clicks_close([Some((1, true)), Some((2, true)), None]).is_empty());
        // In the popup, off the child: the child goes, the popup stays.
        assert_eq!(clicks_close([Some((1, true)), Some((2, false)), None]), [2]);
        // Anywhere else: both.
        assert_eq!(
            clicks_close([Some((1, false)), Some((2, false)), None]),
            [2, 1]
        );
        // A child not shown yet does not count: the popup decides alone.
        assert!(clicks_close([Some((1, true)), None, None]).is_empty());
    }

    #[test]
    fn with_three_levels_a_click_closes_what_is_above_it_and_the_topmost_goes_first() {
        let all = |a: bool, b: bool, c: bool| [Some((1, a)), Some((2, b)), Some((3, c))];
        // On the submenu: nothing closes, whatever is under the pointer in the others.
        assert!(clicks_close(all(false, false, true)).is_empty());
        assert!(clicks_close(all(true, true, true)).is_empty());
        // On the menu, off the submenu: the submenu goes, the menu and the Flyout stay.
        assert_eq!(clicks_close(all(false, true, false)), [3]);
        assert_eq!(clicks_close(all(true, true, false)), [3]);
        // On the Flyout alone: the menu and its submenu go.
        assert_eq!(clicks_close(all(true, false, false)), [3, 2]);
        // Anywhere else: all three.
        assert_eq!(clicks_close(all(false, false, false)), [3, 2, 1]);
        // A menu and its submenu with no Flyout under them.
        assert_eq!(clicks_close([Some((1, true)), Some((2, false)), None]), [2]);
        assert_eq!(
            clicks_close([Some((1, false)), Some((2, false)), None]),
            [2, 1]
        );
    }

    #[test]
    fn closing_a_level_takes_everything_stacked_on_it() {
        let stack = || {
            [
                Some(open_popup_state(1, 10)),
                Some(open_popup_state(2, 20)),
                Some(open_popup_state(3, 30)),
            ]
        };
        let ids = |closing: Vec<(usize, Open)>| -> Vec<(usize, u64)> {
            closing
                .into_iter()
                .map(|(level, open)| (level, open.id))
                .collect()
        };
        // The submenu alone: the menu and the Flyout stay.
        let mut open = stack();
        assert_eq!(ids(take_closing(&mut open, &[3])), [(2, 3)]);
        assert!(open[0].is_some() && open[1].is_some() && open[2].is_none());
        // The menu takes its submenu with it, and leaves the Flyout.
        let mut open = stack();
        assert_eq!(ids(take_closing(&mut open, &[2])), [(1, 2), (2, 3)]);
        assert!(open[0].is_some());
        // The Flyout takes both.
        let mut open = stack();
        assert_eq!(ids(take_closing(&mut open, &[1])), [(0, 1), (1, 2), (2, 3)]);
        assert!(open.iter().all(Option::is_none));
        // Asked twice, closed once.
        let mut open = stack();
        assert_eq!(take_closing(&mut open, &[3, 1]).len(), 3);
    }

    /// A popup of `owner` in `slot`, with an exit of `exit_ms`.
    fn popup_in(id: u64, owner: &str, slot: usize, exit_ms: f32) -> Open {
        Open {
            id,
            owner: owner.to_owned(),
            slot,
            hwnd: 100 + slot as isize,
            exit_ms,
            pinned: false,
            held: false,
        }
    }

    /// A popup whose place another takes leaves in its own window, with its whole exit,
    /// unless the other comes from the same trigger, it has no exit or it is not on screen yet.
    #[test]
    fn a_popup_replaced_by_another_trigger_plays_its_exit_beside_it() {
        let a = popup_in(1, "bar:clock", PARENT, 600.);
        assert!(
            !replaced_in_place(&a, "bar:volume", 1),
            "beside: A plays its exit"
        );
        assert!(
            replaced_in_place(&a, "bar:clock", 1),
            "the same trigger again"
        );
        assert!(
            replaced_in_place(&a, "bar:volume", 0),
            "A not on screen yet"
        );
        let still = popup_in(1, "bar:clock", PARENT, 0.);
        assert!(
            replaced_in_place(&still, "bar:volume", 1),
            "no exit to play"
        );
        // The exit runs to its end: the window hides after its whole duration, not before.
        let delay = exit_delay(600.).expect("an exit to wait for");
        assert!(delay >= Duration::from_millis(600) && delay < Duration::from_millis(601));
        assert_eq!(exit_delay(0.), None);
    }

    /// The popup that enters beside one that leaves takes another window of its level, and
    /// a third reopening takes a third; past that the oldest exit in the way is cut.
    #[test]
    fn a_popup_entering_beside_one_leaving_takes_another_window_of_its_level() {
        let made = |slots: &[usize]| {
            let slots = slots.to_vec();
            move |slot: usize| slots.contains(&slot)
        };
        let busy = made;
        let second = PARENT + LEVELS;
        let third = PARENT + 2 * LEVELS;
        // Nothing shown: the first window of the level, made or not.
        assert_eq!(
            choose_slot(PARENT, None, busy(&[]), made(&[PARENT])),
            PARENT
        );
        assert_eq!(choose_slot(CHILD, None, busy(&[]), made(&[])), CHILD);
        // A replaced beside: B takes the second window, made or to be made.
        assert_eq!(
            choose_slot(
                PARENT,
                Some(PARENT),
                busy(&[PARENT]),
                made(&[PARENT, second])
            ),
            second
        );
        assert_eq!(
            choose_slot(PARENT, Some(PARENT), busy(&[PARENT]), made(&[PARENT])),
            second
        );
        // A closed by Escape still leaves when B opens: B does not cut it.
        assert_eq!(
            choose_slot(PARENT, None, busy(&[PARENT]), made(&[PARENT, second])),
            second
        );
        // A reopened while it still leaves, B leaving now: a third window.
        assert_eq!(
            choose_slot(
                PARENT,
                Some(second),
                busy(&[PARENT, second]),
                made(&[PARENT, second])
            ),
            third
        );
        // All three busy: the first one in the way is cut, never the one that just started to leave.
        let all = [PARENT, second, third];
        assert_eq!(
            choose_slot(PARENT, Some(third), busy(&all), made(&all)),
            PARENT
        );
        assert_eq!(
            choose_slot(PARENT, Some(PARENT), busy(&all), made(&all)),
            second
        );
        // A level's windows serve that level only.
        assert!(slots_of(CHILD).all(|slot| level_of(slot) == CHILD));
        assert_eq!(
            slots_of(PARENT).collect::<Vec<_>>(),
            [PARENT, second, third]
        );
    }

    /// B takes A's place among the open popups at once, A and what was stacked on it are
    /// handed over to leave with their exits; in place, only what was stacked on A is taken.
    #[test]
    fn a_popup_leaving_beside_its_replacement_no_longer_counts_as_open() {
        let second = PARENT + LEVELS;
        let mut open = [
            Some(popup_in(1, "bar:clock", PARENT, 600.)),
            Some(popup_in(2, "menu", CHILD, 200.)),
            None,
        ];
        let (leaving, orphans) = take_place(
            &mut open,
            PARENT,
            popup_in(3, "bar:volume", second, 200.),
            true,
        );
        let ids = |taken: &Taken| -> Vec<(usize, u64, usize)> {
            taken
                .iter()
                .map(|(level, open)| (*level, open.id, open.slot))
                .collect()
        };
        assert_eq!(ids(&leaving), [(PARENT, 1, PARENT), (CHILD, 2, CHILD)]);
        assert!(orphans.is_empty());
        assert_eq!(leaving[0].1.exit_ms, 600., "A keeps its own exit");
        assert_eq!(
            open[PARENT].as_ref().map(|open| (open.id, open.slot)),
            Some((3, second))
        );
        assert!(open[CHILD].is_none());
        // The trigger of the leaving popup sees nothing open: a click on it is a new entrance.
        OPEN.with_borrow_mut(|state| *state = open);
        assert!(!is_open_from("bar:clock") && is_open_from("bar:volume"));
        assert!(!is_open_id(1) && is_open_id(3));
        // Neither the clicks nor the loss of the activation of its window close anything more.
        request_close_for(100 + PARENT as isize);
        assert!(requested_closes().is_empty());
        // In place, A goes with its window and only its child is taken.
        let mut open = [
            Some(popup_in(1, "bar:clock", PARENT, 600.)),
            Some(popup_in(2, "menu", CHILD, 200.)),
            None,
        ];
        let (leaving, orphans) = take_place(
            &mut open,
            PARENT,
            popup_in(3, "bar:clock", PARENT, 200.),
            false,
        );
        assert!(leaving.is_empty());
        assert_eq!(ids(&orphans), [(CHILD, 2, CHILD)]);
        assert_eq!(open[PARENT].as_ref().map(|open| open.id), Some(3));
        OPEN.with_borrow_mut(|state| *state = [const { None }; LEVELS]);
    }

    /// The window of a popup that leaves is never placed again, which would put it back
    /// over the popup that entered after it (the one shown last is on top).
    #[test]
    fn a_leaving_popup_is_not_placed_again_over_its_replacement() {
        OPEN.with_borrow_mut(|state| *state = [const { None }; LEVELS]);
        set_shown(PARENT, 1);
        set_revealed(PARENT, 1);
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(100.), px(100.)));
        assert!(!resize(1, crate::popup_theme::Kind::Flyout, bounds));
        set_shown(PARENT, 0);
        set_revealed(PARENT, 0);
    }

    #[test]
    fn a_popup_stays_open_while_the_activation_moves_to_any_level_above_it() {
        let windows = [Some(10), Some(20), Some(30)];
        assert!(hands_over_in(&windows, 10, 20));
        assert!(hands_over_in(&windows, 20, 30));
        assert!(hands_over_in(&windows, 10, 30));
        // Giving back, or going elsewhere, is not a hand-over.
        assert!(!hands_over_in(&windows, 30, 20));
        assert!(!hands_over_in(&windows, 20, 10));
        assert!(!hands_over_in(&windows, 10, 99));
        assert!(!hands_over_in(&windows, 99, 10));
        // A level that is not open is no window.
        assert!(!hands_over_in(&[Some(10), None, None], 10, 20));
    }

    #[test]
    fn losing_the_activation_closes_from_the_level_over_the_window_it_went_to() {
        let windows = [Some(10), Some(20), Some(30)];
        let closes = |key, other, pinned| deactivation_closes(&windows, key, other, pinned);
        // The submenu gave the keyboard back to its menu: only the submenu closes.
        assert_eq!(closes(30, 20, false), Some(2));
        // It went to the Flyout: the menu and the submenu close (the level right over the Flyout).
        assert_eq!(closes(30, 10, false), Some(1));
        // The menu went back to the Flyout: itself, and so its submenu.
        assert_eq!(closes(20, 10, false), Some(1));
        // Anywhere else: everything, from the Flyout.
        assert_eq!(closes(30, 99, false), Some(PARENT));
        assert_eq!(closes(20, 99, false), Some(PARENT));
        // Unless the Flyout is kept for Pick: the window closes by itself.
        assert_eq!(closes(30, 99, true), None);
        // The popup at the bottom, and windows that are no level, close by themselves.
        assert_eq!(closes(10, 99, false), None);
        assert_eq!(closes(99, 10, false), None);
    }

    #[test]
    fn the_popup_stays_open_while_the_activation_moves_to_its_child() {
        parent_with_child();
        assert!(hands_over(10, 20));
        assert!(!hands_over(10, 30), "another window is a click elsewhere");
        assert!(
            !hands_over(20, 10),
            "the child giving back is not a hand-over"
        );
        OPEN.with_borrow_mut(|open| open[CHILD] = None);
        assert!(!hands_over(10, 20), "no child, no hand-over");
    }

    #[test]
    fn losing_the_activation_closes_the_window_and_a_child_that_leaves_the_popup_closes_both() {
        parent_with_child();
        // The popup lost it to someone else.
        deactivated(10, 99);
        assert_eq!(requested_closes(), [1]);
        // The child gave it back to its popup: the popup stays.
        deactivated(20, 10);
        assert_eq!(requested_closes(), [2]);
        // The child lost it elsewhere: the popup would never hear of it, both close.
        deactivated(20, 99);
        assert_eq!(requested_closes(), [1]);
        // A popup without a child closes by itself.
        OPEN.with_borrow_mut(|open| open[CHILD] = None);
        deactivated(10, 99);
        assert_eq!(requested_closes(), [1]);
    }

    /// A popup opened from itself takes its own window. Hiding that window takes its activation
    /// away, and the new popup, which owns the window by then, stays.
    #[test]
    fn a_popup_replaced_from_itself_survives_the_activation_its_window_loses_while_hiding() {
        OPEN.with_borrow_mut(|open| {
            open[PARENT] = Some(open_popup_state(2, 10));
            open[CHILD] = None;
        });
        hide_for_replacement(10, || deactivated(10, 99));
        assert_eq!(requested_closes(), Vec::<u64>::new());
        // Only that hiding: another window still closes, and so does this one afterwards.
        OPEN.with_borrow_mut(|open| open[CHILD] = Some(open_popup_state(3, 20)));
        hide_for_replacement(10, || deactivated(20, 99));
        assert_eq!(requested_closes(), [2]);
        OPEN.with_borrow_mut(|open| open[CHILD] = None);
        deactivated(10, 99);
        assert_eq!(requested_closes(), [2]);
    }

    #[test]
    fn the_application_menu_of_a_right_click_holds_the_popup_once_and_briefly() {
        parent_with_child();
        let start = Instant::now();
        // No right click relayed: the loss of the activation closes, as ever.
        assert!(!menu_holds_at(10, start));
        // Another popup's right click does not hold this window.
        MENU.set(Some((7, start)));
        assert!(!menu_holds_at(10, start));
        // The right click on an icon of the popup 1 (window 10): the next loss is the menu's...
        MENU.set(Some((1, start)));
        assert!(!menu_holds_at(20, start), "the window of another popup");
        assert!(menu_holds_at(10, start + Duration::from_millis(900)));
        // ...and only that one: the next one is an ordinary loss.
        assert!(!menu_holds_at(10, start + Duration::from_millis(950)));
        // An application that shows nothing does not hold the popup for ever.
        MENU.set(Some((1, start)));
        assert!(!menu_holds_at(
            10,
            start + MENU_GRACE + Duration::from_millis(1)
        ));
        assert!(!menu_holds_at(10, start), "the stale request is forgotten");
        // A popup that closed has nothing left to hold.
        MENU.set(Some((1, start)));
        OPEN.with_borrow_mut(|open| open[PARENT] = None);
        assert!(!menu_holds_at(10, start));
    }

    #[test]
    fn escape_closes_the_child_first_then_the_popup_unless_a_view_edits() {
        parent_with_child();
        request_escape(20);
        assert_eq!(requested_closes(), [2]);
        // Whichever window has the key.
        request_escape(10);
        assert_eq!(requested_closes(), [2]);
        OPEN.with_borrow_mut(|open| open[CHILD] = None);
        request_escape(10);
        assert_eq!(requested_closes(), [1]);
        // A view that edits a text keeps the key for itself...
        set_editing(1, true);
        request_escape(10);
        assert!(requested_closes().is_empty());
        // ...until it is done.
        set_editing(1, false);
        request_escape(10);
        assert_eq!(requested_closes(), [1]);
        // The edit of another popup does not hold this one.
        set_editing(7, true);
        request_escape(10);
        assert_eq!(requested_closes(), [1]);
    }

    #[test]
    fn escape_closes_the_topmost_of_three_levels_and_the_one_below_takes_the_keyboard_back() {
        OPEN.with_borrow_mut(|open| {
            open[0] = Some(open_popup_state(1, 10));
            open[1] = Some(open_popup_state(2, 20));
            open[2] = Some(open_popup_state(3, 30));
        });
        // Whichever window has the key: the submenu goes first, and its menu is to regain.
        request_escape(10);
        assert_eq!(requested_closes(), [3]);
        assert_eq!(REGAIN.get(), 2);
        OPEN.with_borrow_mut(|open| open[2] = None);
        request_escape(30);
        assert_eq!(requested_closes(), [2]);
        assert_eq!(REGAIN.get(), 1, "the Flyout under the menu");
        OPEN.with_borrow_mut(|open| open[1] = None);
        REGAIN.set(0);
        // The popup alone has nothing under it to give the keyboard back to.
        request_escape(10);
        assert_eq!(requested_closes(), [1]);
        assert_eq!(REGAIN.get(), 0);
    }

    #[test]
    fn a_popup_closed_by_the_pointer_gives_the_keyboard_to_nobody() {
        parent_with_child();
        request_close_for(20);
        assert_eq!(requested_closes(), [2]);
        assert_eq!(REGAIN.get(), 0);
        // By Left, a popup stacked over another does.
        leave_by_key(CHILD, 2);
        assert_eq!(requested_closes(), [2]);
        assert_eq!(REGAIN.get(), 1);
    }

    #[test]
    fn the_open_popup_and_its_child_are_told_apart_by_owner() {
        parent_with_child();
        assert!(is_open() && is_open_from("owner-1") && !is_open_from("owner-2"));
        assert!(is_child_open_from("owner-2") && !is_child_open_from("owner-1"));
        // Closing the popup from outside asks for the popup only; the child follows in `poll`.
        request_close();
        assert_eq!(requested_closes(), [1]);
    }

    #[test]
    fn popups_open_beside_a_lateral_surface_and_stay_on_screen() {
        let screen = Bounds::new(point(px(0.), px(0.)), size(px(1920.), px(1080.)));
        let popup = size(px(WIDTH), px(100.));
        // Left Dock: right of the pointer, its top on it.
        let left = popup_bounds(point(px(60.), px(500.)), Edge::Left, popup, screen);
        assert_eq!(left.origin, point(px(60. + OFFSET), px(500.)));
        // Right Dock: left of the pointer; near the bottom it moves up to stay on screen.
        let right = popup_bounds(point(px(1860.), px(1050.)), Edge::Right, popup, screen);
        assert_eq!(right.origin, point(px(1860. - WIDTH - OFFSET), px(980.)));
        // A button of a left Dock: the popup starts at its inner edge, aligned on its height.
        let anchor = Anchor {
            span: (px(400.), px(448.)),
            edge: px(64.),
            side: Edge::Left,
            screen,
            work: screen,
        };
        assert_eq!(anchor.trigger(), point(px(64.), px(424.)));
        assert_eq!(
            anchor.place(Align::Start, popup, 6., 0.).origin,
            point(px(70.), px(400.))
        );
        assert_eq!(
            anchor.place(Align::End, popup, 6., 0.).origin,
            point(px(70.), px(348.))
        );
        let right = Anchor {
            edge: px(1856.),
            side: Edge::Right,
            ..anchor
        };
        assert_eq!(
            right.place(Align::Center, popup, 6., 0.).origin,
            point(px(1856. - WIDTH - 6.), px(374.))
        );
    }
}

/// Popups with Pick on: the parts they tag, and how long they stay.
#[cfg(test)]
mod pick_tests {
    use super::*;
    use crate::popup_theme::Kind;
    use serde_json::json;

    fn state(id: u64, hwnd: isize, pinned: bool) -> Open {
        Open {
            id,
            owner: format!("owner-{id}"),
            // The tests give the window of level `n` the handle `10 * (n + 1)`: its first slot.
            slot: (hwnd / 10 - 1).clamp(0, LEVELS as isize - 1) as usize,
            hwnd,
            exit_ms: 0.,
            pinned,
            held: false,
        }
    }

    fn closes() -> Vec<u64> {
        CLOSE.with_borrow_mut(std::mem::take)
    }

    /// A popup (1, window 10) opened in Pick, with a menu over it (2, window 20) opened after.
    fn pinned_popup_with_menu(menu_pinned: bool) {
        OPEN.with_borrow_mut(|open| {
            open[PARENT] = Some(state(1, 10, true));
            open[CHILD] = Some(state(2, 20, menu_pinned));
        });
    }

    #[test]
    fn a_popup_opened_in_pick_ignores_the_activation_and_the_clicks_until_pick_ends() {
        pinned_popup_with_menu(false);
        // The editor takes the keyboard: the popup stays.
        deactivated(10, 99);
        assert!(closes().is_empty());
        // The menu over it is an ordinary one: it closes, and takes nothing else with it.
        deactivated(20, 99);
        assert_eq!(closes(), [2]);
        // A click elsewhere is Pick's, not a dismissal.
        OPEN.with_borrow_mut(|open| open[CHILD] = None);
        set_revealed(PARENT, 1);
        close_unless_inside(5, 5);
        assert!(closes().is_empty());
        // Escape is the user's own word: it closes the popup.
        request_escape(10);
        assert_eq!(closes(), [1]);
        // When Pick ends the popup goes, once.
        release_pinned();
        assert_eq!(closes(), [1]);
        release_pinned();
        assert!(closes().is_empty());
        // And it is an ordinary popup from then on.
        deactivated(10, 99);
        assert_eq!(closes(), [1]);
        close_unless_inside(5, 5);
        assert_eq!(closes(), [1]);
    }

    /// A sample held for the editor is not the user's popup: neither a lost activation, nor a
    /// click elsewhere or on a surface, nor the end of Pick close it, and whatever the user opens
    /// takes its place. Only a release (or Escape, the user's own word) does.
    #[test]
    fn a_sample_held_for_the_editor_stays_and_counts_as_no_open_popup() {
        let _ = closes();
        OPEN.with_borrow_mut(|open| {
            open[PARENT] = Some(Open {
                held: true,
                ..state(1, 10, false)
            });
            open[CHILD] = None;
        });
        assert!(!is_open(), "the place is free for the user's popups");
        deactivated(10, 99);
        set_revealed(PARENT, 1);
        close_unless_inside(5, 5);
        request_close();
        release_pinned();
        assert!(closes().is_empty());
        request_escape(10);
        assert_eq!(closes(), [1]);
        OPEN.with_borrow_mut(|open| open[PARENT] = None);
    }

    /// The Launcher's sample is not the Launcher the shortcut toggles: the shortcut (or `Try
    /// it`) opens the real one, which takes the sample's place, and a second press closes it.
    #[test]
    fn the_shortcut_opens_the_real_launcher_over_its_sample() {
        use loof_ipc::launcher::{FullscreenPolicy, LauncherAction, LauncherEvent, Presentation};
        OPEN.with_borrow_mut(|open| {
            open[PARENT] = Some(Open {
                owner: crate::launcher::SAMPLE_OWNER.to_owned(),
                held: true,
                ..state(1, 10, false)
            });
        });
        let toggle = LauncherEvent {
            action: LauncherAction::Toggle,
            presentation: Presentation::Flyout,
            width: 560,
            fullscreen_policy: FullscreenPolicy::Ignore,
        };
        assert!(!crate::launcher::is_open());
        assert_eq!(
            crate::launcher::decide(&toggle, crate::launcher::is_open(), false),
            crate::launcher::Decision::Open
        );
        // The real one in its place: the next press closes it, and only it.
        OPEN.with_borrow_mut(|open| {
            open[PARENT] = Some(Open {
                owner: crate::launcher::OWNER.to_owned(),
                ..state(2, 10, false)
            });
        });
        assert!(crate::launcher::is_open());
        assert_eq!(
            crate::launcher::decide(&toggle, crate::launcher::is_open(), false),
            crate::launcher::Decision::Close
        );
        // A `close` of the core finds no Launcher of its own while only the sample is there.
        OPEN.with_borrow_mut(|open| {
            open[PARENT] = Some(Open {
                owner: crate::launcher::SAMPLE_OWNER.to_owned(),
                held: true,
                ..state(3, 10, false)
            });
        });
        let close = LauncherEvent {
            action: LauncherAction::Close,
            ..toggle
        };
        assert_eq!(
            crate::launcher::decide(&close, crate::launcher::is_open(), false),
            crate::launcher::Decision::Ignore
        );
        assert!(crate::launcher::is_owner(crate::launcher::SAMPLE_OWNER));
        OPEN.with_borrow_mut(|open| open[PARENT] = None);
    }

    #[test]
    fn a_popup_opened_before_pick_is_not_kept() {
        OPEN.with_borrow_mut(|open| open[PARENT] = Some(state(1, 10, false)));
        deactivated(10, 99);
        assert_eq!(closes(), [1]);
        release_pinned();
        assert!(closes().is_empty(), "nothing was kept, nothing to release");
    }

    #[test]
    fn every_kind_names_its_parts_after_its_registry_node() {
        for (kind, name) in [
            (Kind::Flyout, "flyout"),
            (Kind::Panel, "panel"),
            (Kind::Overlay, "overlay"),
        ] {
            let nodes = nodes(kind);
            assert_eq!(nodes.surface, format!("surfaces.{name}"));
            assert_eq!(nodes.frame, format!("surfaces.{name}.frame"));
            assert_eq!(nodes.background, format!("surfaces.{name}.background"));
            assert_eq!(nodes.items, format!("surfaces.{name}.items"));
        }
        assert_eq!(surface_name(0), "popup:0");
        assert_eq!(surface_name(1), "popup:1");
    }

    // -----------------------------------------------------------------------------------------
    // A Flyout in a window, with Pick on
    // -----------------------------------------------------------------------------------------

    /// The real `Stage` of the popup level 0 in a window outside every screen, showing the real
    /// menu of the shell (`Menu`, in a Flyout), with Pick on. Nothing opens on the desktop and no
    /// material or capture is set up: it is the tagging and the overlay that are looked at.
    #[test]
    #[ignore = "opens a GPUI window outside every screen"]
    fn a_flyout_opened_in_pick_tags_its_frame_and_its_items() {
        use gpui::{Application, WindowBackgroundAppearance, WindowBounds, WindowKind};
        let found: std::rc::Rc<RefCell<Vec<crate::pick::Spot>>> = Default::default();
        let chains: std::rc::Rc<RefCell<Vec<Vec<String>>>> = Default::default();
        let (sink, chain_sink) = (found.clone(), chains.clone());
        Application::new().run(move |cx| {
            std::mem::forget(loof_gpui_kit::presentation::register().expect("presentation"));
            let stage = (260., 140.);
            let handle = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            point(px(0.), px(0.)),
                            size(px(stage.0), px(stage.1)),
                        ))),
                        titlebar: None,
                        focus: false,
                        show: false,
                        kind: WindowKind::PopUp,
                        is_movable: false,
                        is_resizable: false,
                        window_background: WindowBackgroundAppearance::Transparent,
                        ..Default::default()
                    },
                    |_, cx| cx.new(|_| Stage::new(PARENT)),
                )
                .expect("window");
            let hwnd = handle
                .update(cx, |_, window, _| crate::native::hwnd_of(window))
                .ok()
                .flatten()
                .expect("a window");
            set_host(
                PARENT,
                Host {
                    window: handle,
                    hwnd,
                },
            );
            let (commands, _core) = std::sync::mpsc::channel();
            std::mem::forget(_core);
            let _ = handle.update(cx, |stage, _, cx| {
                let menu = cx.new(|cx| {
                    Menu::new(
                        1,
                        vec![
                            MenuEntry::action("Customize Dock", vec![("dock.pin", json!({}))]),
                            MenuEntry::Separator,
                            MenuEntry::action("Unpin", vec![("dock.pin", json!({}))]),
                        ],
                        commands,
                        Where {
                            owner: "test".into(),
                            level: PARENT,
                            bounds: Bounds::new(point(px(0.), px(0.)), size(px(260.), px(140.))),
                            screen: Bounds::new(point(px(0.), px(0.)), size(px(1920.), px(1080.))),
                        },
                        false,
                        cx,
                    )
                });
                stage.show(
                    1,
                    Kind::Flyout,
                    menu.into(),
                    Placement {
                        origin: (0.5, 0.5),
                        shift: (0., 0.),
                        exit_shift: (0., 0.),
                        motion: Score::STILL,
                        liquid: None,
                        inset: [0.; 4],
                        surface: *crate::popup_theme::current().surface(Kind::Flyout),
                        funnel: None,
                    },
                );
            });
            set_revealed(PARENT, 1);
            crate::pick::apply(loof_ipc::pick::PickEvent::Start { accent: None });
            cx.spawn(async move |cx| {
                for _ in 0..3 {
                    let _ = handle.update(cx, |_, window, _| {
                        crate::module_flyout::capture::park(window, stage);
                        window.refresh();
                    });
                    cx.background_executor()
                        .timer(Duration::from_millis(300))
                        .await;
                }
                let spots = crate::pick::spots(&surface_name(PARENT));
                let at_item = spots
                    .iter()
                    .find(|spot| spot.node.ends_with(".items"))
                    .map(|spot| spot.bounds.center());
                let at_frame = spots
                    .iter()
                    .find(|spot| spot.frame.is_some())
                    .map(|spot| point(spot.bounds.left() + px(1.), spot.bounds.center().y));
                let origin = point(px(0.), px(0.));
                let nodes = |at: Option<Point<Pixels>>| -> Vec<String> {
                    at.map(|at| {
                        crate::pick::hit(&spots, at, origin)
                            .into_iter()
                            .map(|link| link.node)
                            .collect()
                    })
                    .unwrap_or_default()
                };
                chain_sink.borrow_mut().push(nodes(at_item));
                chain_sink.borrow_mut().push(nodes(at_frame));
                *sink.borrow_mut() = spots;
                // Pick ends: the popups it kept go with it.
                crate::pick::apply(loof_ipc::pick::PickEvent::End);
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });
        let spots = found.borrow();
        let items: Vec<_> = spots
            .iter()
            .filter(|spot| spot.node == "surfaces.flyout.items")
            .collect();
        assert_eq!(
            items.len(),
            2,
            "one item a row, not the separator: {spots:?}"
        );
        let frames: Vec<_> = spots
            .iter()
            .filter(|spot| spot.node == "surfaces.flyout")
            .collect();
        assert_eq!(frames.len(), 1, "{spots:?}");
        assert_eq!(
            frames[0].frame.map(|(node, _)| node),
            Some("surfaces.flyout.frame")
        );
        assert_eq!(frames[0].background, Some("surfaces.flyout.background"));
        assert!(frames[0].instance.is_none(), "popups have no instance");
        // The frame is the widest box, the items sit inside it.
        assert!(
            items
                .iter()
                .all(|item| frames[0].bounds.contains(&item.bounds.center()))
        );
        let chains = chains.borrow();
        assert_eq!(
            chains[0],
            ["surfaces.flyout.items", "surfaces.flyout"],
            "{chains:?}"
        );
        assert_eq!(
            chains[1],
            ["surfaces.flyout.frame", "surfaces.flyout"],
            "{chains:?}"
        );
    }
}

#[cfg(test)]
#[path = "popup_liquid_proof.rs"]
mod liquid_proof;
