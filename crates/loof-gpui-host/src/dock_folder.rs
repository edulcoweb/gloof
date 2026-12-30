//! Pinned folders and files on the Dock: their glyphs, and the Flyout of a
//! folder.
//!
//! A pinned file or folder is a Dock item like an application, but it never runs. Without an
//! icon it shows a glyph drawn with simple shapes. A click on a folder opens a Flyout above its
//! tile with the content of the folder, read by the core when the Flyout opens (`dock.folder`):
//! the tokens of the answer are one-shot and last 30 s, so nothing is kept from one opening to
//! the next and the Flyout never watches the folder.
//!
//! Each row shows the shell icon of its entry: the icons the core already has come
//! with the listing, the others with `dock.folder.icons` a moment later, and a row keeps its glyph
//! until then, or for good when the shell has none.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

use gpui::{
    App, AsyncApp, Context, FocusHandle, FontWeight, KeyDownEvent, MouseMoveEvent, ScrollHandle,
    SharedString, Timer, WeakEntity, Window, div, img, prelude::*, px,
};
use loof_ipc::dock::{FolderIcons, FolderListing, method};
use loof_style::Rgba;

use crate::core_link::{Command, Reply};
use crate::dock::EntryKind;
use crate::dock_theme;
use crate::popup::nav::{Key, Nav, Press};
use crate::popup::{self, Align, Anchor, Commands};
use crate::popup_theme::{self, Kind};

pub const OPEN_IN_EXPLORER: &str = "Open in Explorer";
pub const EMPTY: &str = "Empty folder";
pub const MORE: &str = "More items in the Explorer";
pub const LOADING: &str = "Loading…";
pub const UNREADABLE: &str = "Cannot read this folder";

/// Owner of the popups opened for a folder tile: a second click on the tile closes them.
pub fn owner(surface: &str, key: &str) -> String {
    format!("dock-folder:{surface}:{key}")
}

/// The glyph of a pinned folder or file, `side` px wide, in `color`; none for an application.
/// A folder is a tab over a body, a file a page with lines of text.
pub fn glyph(kind: EntryKind, side: f32, color: Rgba) -> Option<gpui::Div> {
    let fade = |alpha: f32| {
        dock_theme::color(Rgba {
            a: color.a * alpha,
            ..color
        })
    };
    // A box placed in the glyph, in fractions of its side.
    let at = |x: f32, y: f32, width: f32, height: f32| {
        div()
            .absolute()
            .left(px(x * side))
            .top(px(y * side))
            .w(px(width * side))
            .h(px(height * side))
    };
    let root = div().relative().flex_none().size(px(side));
    match kind {
        EntryKind::Folder => Some(
            root.child(
                at(0.08, 0.18, 0.4, 0.12)
                    .rounded(px(side * 0.05))
                    .bg(fade(0.7)),
            )
            .child(
                at(0.08, 0.3, 0.84, 0.52)
                    .rounded(px(side * 0.08))
                    .bg(fade(0.9)),
            ),
        ),
        EntryKind::File => Some(
            root.child(
                at(0.2, 0.08, 0.6, 0.84)
                    .rounded(px(side * 0.08))
                    .border(px((side * 0.07).max(1.)))
                    .border_color(fade(0.9)),
            )
            .children([0.34, 0.5, 0.66].map(|y| {
                at(0.32, y, 0.36, 0.06)
                    .rounded(px(side * 0.03))
                    .bg(fade(0.7))
            })),
        ),
        EntryKind::Application => None,
    }
}

/// One row of the Flyout: an entry of the folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub label: String,
    /// `Folder` or `File`: the glyph of the row.
    pub kind: EntryKind,
    /// What a click sends.
    pub commands: Commands,
    /// The token of the entry, which also names it to `dock.folder.icons`.
    pub token: String,
    /// URL of the shell icon of the entry, in place of the glyph once known.
    pub icon: Option<String>,
}

/// The line under the rows, when there is something to say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Note {
    /// The core has not answered yet.
    Loading,
    /// The core could not read the folder.
    Unreadable,
    /// The folder holds nothing to list.
    Empty,
    /// The listing was cut: the rest is in the Explorer.
    More,
}

impl Note {
    pub fn text(self) -> &'static str {
        match self {
            Self::Loading => LOADING,
            Self::Unreadable => UNREADABLE,
            Self::Empty => EMPTY,
            Self::More => MORE,
        }
    }
}

/// What the Flyout of a folder shows: "Open in Explorer", the rows, and a closing note.
#[derive(Clone, Debug, PartialEq)]
pub struct Content {
    /// What "Open in Explorer" sends.
    pub open: Commands,
    pub rows: Vec<Row>,
    pub note: Option<Note>,
    /// The core is extracting icons some rows lack.
    pub icons_pending: bool,
}

impl Content {
    /// Without a token (nothing listed yet, or nothing readable), the folder still opens in the
    /// Explorer through its own key, which is what `app.launch` does for a pinned folder.
    fn without_listing(key: &str, note: Note) -> Self {
        Self {
            open: vec![(method::LAUNCH, serde_json::json!({ "app_key": key }))],
            rows: Vec::new(),
            note: Some(note),
            icons_pending: false,
        }
    }

    /// The core has not answered yet.
    pub fn loading(key: &str) -> Self {
        Self::without_listing(key, Note::Loading)
    }

    /// The core could not read the folder.
    pub fn unreadable(key: &str) -> Self {
        Self::without_listing(key, Note::Unreadable)
    }

    /// The answer of `dock.folder`: sub-folders then files, as the core sorted them. Every
    /// click, and "Open in Explorer", spends the one-shot token of its entry.
    pub fn from_listing(listing: &FolderListing) -> Self {
        let open_token = |action_id: &str| {
            vec![(
                method::FOLDER_OPEN,
                serde_json::json!({ "action_id": action_id }),
            )]
        };
        let rows: Vec<Row> = listing
            .entries
            .iter()
            .map(|entry| Row {
                label: entry.label.clone(),
                kind: if entry.folder {
                    EntryKind::Folder
                } else {
                    EntryKind::File
                },
                commands: open_token(&entry.action_id),
                token: entry.action_id.clone(),
                icon: entry.icon.clone(),
            })
            .collect();
        let note = if listing.truncated {
            Some(Note::More)
        } else if rows.is_empty() {
            Some(Note::Empty)
        } else {
            None
        };
        Self {
            open: open_token(&listing.open_action_id),
            rows,
            note,
            icons_pending: listing.icons_pending,
        }
    }

    /// The tokens of the rows still without an icon, what `dock.folder.icons` is asked for.
    pub fn missing_icons(&self) -> Vec<String> {
        self.rows
            .iter()
            .filter(|row| row.icon.is_none())
            .map(|row| row.token.clone())
            .collect()
    }

    /// Gives the rows the icons of an answer of `dock.folder.icons`; `true` if one changed.
    pub fn apply_icons(&mut self, icons: &BTreeMap<String, String>) -> bool {
        let mut changed = false;
        for row in &mut self.rows {
            if let Some(url) = icons.get(&row.token)
                && row.icon.as_ref() != Some(url)
            {
                row.icon = Some(url.clone());
                changed = true;
            }
        }
        changed
    }

    /// The reply to `dock.folder` for the folder `key`: an error, or an answer this host cannot
    /// read, leaves the folder unreadable.
    pub fn from_reply(reply: Reply, key: &str) -> Self {
        reply
            .ok()
            .and_then(|value| serde_json::from_value::<FolderListing>(value).ok())
            .map_or_else(
                || Self::unreadable(key),
                |listing| Self::from_listing(&listing),
            )
    }
}

const WIDTH: f32 = 280.;
const PAD: f32 = 6.;
/// Border of the popup frame on each side.
const BORDER: f32 = 1.;
const ROW: f32 = 28.;
const SEPARATOR: f32 = 9.;
const NOTE: f32 = 26.;
const GLYPH: f32 = 16.;
/// Rows seen at once; a longer list scrolls inside the Flyout.
pub const MAX_VISIBLE_ROWS: usize = 12;

/// Size of the popup of a folder: a popup window is sized once, when it opens, so the list is
/// capped at [`MAX_VISIBLE_ROWS`] and scrolls beyond it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub width: f32,
    pub height: f32,
}

impl Layout {
    pub fn new(content: &Content) -> Self {
        let visible_rows = content.rows.len().min(MAX_VISIBLE_ROWS);
        let note = if content.note.is_some() { NOTE } else { 0. };
        Self {
            width: WIDTH,
            height: 2. * (PAD + BORDER) + ROW + SEPARATOR + visible_rows as f32 * ROW + note,
        }
    }
}

/// What identifies the Flyout of a folder.
pub struct FolderSpec {
    /// The `app_key` of the pinned folder, what `dock.folder` is asked for.
    pub key: String,
    pub owner: String,
    /// The Flyout opens over the Flyout of the group that holds the folder, which stays open under
    /// it, instead of replacing the popup that is open.
    pub over: bool,
}

/// How long the core gets to answer before the Flyout opens with a "Loading…" line.
const ANSWER_WAIT: Duration = Duration::from_millis(500);
/// How long the "Loading…" Flyout waits for the late answer before it gives up.
const LATE_WAIT: Duration = Duration::from_secs(4);
/// How long one answer of `dock.folder.icons` may take; the core itself waits less.
const ICONS_WAIT: Duration = Duration::from_secs(2);
/// How long an open Flyout keeps asking for the icons still being extracted.
const ICONS_DEADLINE: Duration = Duration::from_secs(10);

/// Waits for the reply of the core, polling the channel every `tick` for at most `wait`.
async fn wait_for(reply: &Receiver<Reply>, wait: Duration, tick: Duration) -> Option<Reply> {
    let deadline = Instant::now() + wait;
    loop {
        match reply.try_recv() {
            Ok(answer) => return Some(answer),
            Err(TryRecvError::Empty) if Instant::now() < deadline => {
                Timer::after(tick).await;
            }
            Err(_) => return None,
        }
    }
}

/// Opens the Flyout of a folder against `anchor`, which sits on top of its tile. The core reads
/// the folder now (`dock.folder`); the Flyout opens with the answer, or after a short wait with a
/// "Loading…" line that the answer replaces if the Flyout is still open when it comes.
pub fn open(cx: &mut App, anchor: Anchor, spec: FolderSpec, commands: Sender<Command>) {
    let (request, reply) =
        Command::request(method::FOLDER, serde_json::json!({ "app_key": spec.key }));
    let _ = commands.send(request);
    cx.spawn(async move |cx| {
        let tick = Duration::from_millis(16);
        if let Some(answer) = wait_for(&reply, ANSWER_WAIT, tick).await {
            let content = Content::from_reply(answer, &spec.key);
            let pending = content.icons_pending;
            let Ok(view) = cx.update(|cx| show(cx, anchor, &spec, content, &commands)) else {
                return;
            };
            if pending {
                fetch_icons(cx, view, &commands).await;
            }
            return;
        }
        let waiting = Content::loading(&spec.key);
        let _ = cx.update(|cx| show(cx, anchor, &spec, waiting, &commands));
        let late = wait_for(&reply, LATE_WAIT, Duration::from_millis(50)).await;
        let content = match late {
            Some(answer) => Content::from_reply(answer, &spec.key),
            None => Content::unreadable(&spec.key),
        };
        let pending = content.icons_pending;
        // Closed, or replaced by another popup, in the meantime: leave it be.
        let view = cx
            .update(|cx| {
                spec.is_open()
                    .then(|| show(cx, anchor, &spec, content, &commands))
            })
            .ok()
            .flatten();
        if let Some(view) = view
            && pending
        {
            fetch_icons(cx, view, &commands).await;
        }
    })
    .detach();
}

/// The view of an open Flyout, once its window has built it.
type View = Rc<RefCell<Option<WeakEntity<FolderFlyout>>>>;

/// Asks the core for the icons the rows of the Flyout `view` lack, again while it says more are
/// coming, until the Flyout closes or [`ICONS_DEADLINE`]. The core holds each answer a moment
/// while it extracts, so this does not spin.
async fn fetch_icons(cx: &mut AsyncApp, view: View, commands: &Sender<Command>) {
    let deadline = Instant::now() + ICONS_DEADLINE;
    while Instant::now() < deadline {
        let Some(flyout) = view.borrow().clone() else {
            // The window has not built the view yet.
            Timer::after(Duration::from_millis(16)).await;
            continue;
        };
        let Ok(missing) = flyout.read_with(cx, |flyout, _| flyout.content.missing_icons()) else {
            return;
        };
        if missing.is_empty() {
            return;
        }
        let (request, reply) = Command::request(
            method::FOLDER_ICONS,
            serde_json::json!({ "action_ids": missing }),
        );
        if commands.send(request).is_err() {
            return;
        }
        let Some(Ok(answer)) = wait_for(&reply, ICONS_WAIT, Duration::from_millis(16)).await else {
            return;
        };
        let Ok(answer) = serde_json::from_value::<FolderIcons>(answer) else {
            return;
        };
        let alive = flyout.update(cx, |flyout, cx| {
            if flyout.content.apply_icons(&answer.icons) {
                cx.notify();
            }
        });
        if alive.is_err() || !answer.pending {
            return;
        }
    }
}

impl FolderSpec {
    /// Is the popup this Flyout replaces, or the child it opens, still open? Over a group, the
    /// Flyout only shows while the group's own is.
    fn is_open(&self) -> bool {
        if self.over {
            popup::is_child_open_from(&self.owner)
        } else {
            popup::is_open_from(&self.owner)
        }
    }
}

fn show(
    cx: &mut App,
    anchor: Anchor,
    spec: &FolderSpec,
    content: Content,
    commands: &Sender<Command>,
) -> View {
    let view = View::default();
    let over = spec.over;
    // Over a group, the first answer needs the Flyout of the group still open: the click that
    // closed it meanwhile also meant to drop this folder.
    if over && !popup::is_open_from(&spec.owner) {
        return view;
    }
    let layout = Layout::new(&content);
    let bounds = anchor.place(
        Align::Center,
        gpui::size(px(layout.width), px(layout.height)),
        popup_theme::current().flyout_anchor_gap,
        popup_theme::current().flyout_screen_margin,
    );
    let commands = commands.clone();
    let owner = spec.owner.clone();
    let built = view.clone();
    let build = move |id, cx: &mut Context<FolderFlyout>| {
        *built.borrow_mut() = Some(cx.entity().downgrade());
        FolderFlyout {
            id,
            content,
            commands,
            over,
            focus: cx.focus_handle(),
            claimed: false,
            nav: Nav::default(),
            scroll: ScrollHandle::new(),
            scrolled: 0.,
            icons: Icons::new(),
        }
    };
    if over {
        popup::open_child(
            cx,
            owner,
            Kind::Flyout,
            bounds,
            Some(anchor.trigger()),
            build,
        );
    } else {
        popup::open_popup(
            cx,
            owner,
            Kind::Flyout,
            bounds,
            Some(anchor.trigger()),
            build,
        );
    }
    view
}

/// The images of the icons of the rows, read from the icon cache once per URL and size.
struct Icons {
    dir: Option<PathBuf>,
    images: HashMap<(String, u32), Option<Arc<gpui::Image>>>,
}

impl Icons {
    fn new() -> Self {
        Self {
            dir: loof_profile::Profile::current()
                .ok()
                .and_then(loof_profile::Profile::icon_cache_dir),
            images: HashMap::new(),
        }
    }

    /// The image of `url` at `side` device pixels; `None` if the file cannot be read.
    fn image(&mut self, url: &str, side: u32) -> Option<Arc<gpui::Image>> {
        let dir = self.dir.as_deref()?;
        self.images
            .entry((url.to_owned(), side))
            .or_insert_with(|| crate::dock::load_icon(dir, url, side, None))
            .clone()
    }
}

struct FolderFlyout {
    id: u64,
    content: Content,
    commands: Sender<Command>,
    /// Open over the Flyout of a group: what a row does closes that one too.
    over: bool,
    focus: FocusHandle,
    /// The view took the window's focus (once, at its first frame).
    claimed: bool,
    /// Keyboard focus: 0 is "Open in Explorer", then the rows of the list.
    nav: Nav,
    /// The list scrolls: the focused row is brought into view.
    scroll: ScrollHandle,
    /// Where the list stood at the last frame, px: a scroll drags the liquid of the Flyout.
    scrolled: f32,
    icons: Icons,
}

impl FolderFlyout {
    /// Sends what a row stands for, then the Flyout closes.
    fn run(&self, commands: &Commands) {
        for (name, params) in commands {
            let _ = self.commands.send(Command::notify(name, params.clone()));
        }
        if self.over {
            popup::request_close();
        }
        popup::close_later(self.id);
    }

    /// The list moved since the last frame (wheel, keyboard): the liquid under it goes with it.
    fn stir_on_scroll(&mut self, window: &Window, cx: &mut App) {
        let offset = f32::from(self.scroll.offset().y);
        let moved = offset - std::mem::replace(&mut self.scrolled, offset);
        if moved != 0. {
            let list = self.scroll.bounds();
            popup::content_moved(
                window,
                cx,
                list.center(),
                (0., moved),
                f32::from(list.size.width),
            );
        }
    }

    /// The commands of the line `at` of the keyboard focus: "Open in Explorer", then the rows.
    fn commands_at(&self, at: usize) -> Option<Commands> {
        match at.checked_sub(1) {
            None => Some(self.content.open.clone()),
            Some(index) => self.content.rows.get(index).map(|row| row.commands.clone()),
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Some(key) = Key::from_stroke(&event.keystroke) else {
            return;
        };
        // Left leaves the Flyout stacked over the one of its group, which gets the keyboard back.
        if self.over && key == Key::Back {
            popup::close_later(self.id);
            cx.stop_propagation();
            return;
        }
        let focusable = vec![true; 1 + self.content.rows.len()];
        match self.nav.press(key, &focusable, event.is_held) {
            Press::Ignored => return,
            Press::Moved => {
                // The list scrolls: bring the row into view ("Open in Explorer" sits above it).
                if let Some(index) = self.nav.current().and_then(|at| at.checked_sub(1)) {
                    self.scroll.scroll_to_item(index);
                }
            }
            // As a click on the row; the core may bring the opened file forward.
            Press::Activate(at) => {
                if let Some(commands) = self.commands_at(at) {
                    crate::native::allow_core_foreground();
                    self.run(&commands);
                }
            }
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for FolderFlyout {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        popup::claim_focus(window, &self.focus, &mut self.claimed);
        popup_theme::draw_on(popup_theme::Kind::Flyout);
        self.stir_on_scroll(window, cx);
        let theme = popup_theme::current();
        let color = dock_theme::color;
        let hover = popup::row_hover();
        let radius = theme.radius.min(10.);
        // Hover and keyboard focus share one highlight and one ring.
        let row = |id: (&'static str, usize), at: usize| {
            popup::highlight(
                div()
                    .id(id)
                    .flex_none()
                    .h(px(ROW))
                    .px_2()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(radius)),
                self.nav.look(at),
                hover,
                radius,
            )
        };
        let open = self.content.open.clone();
        let side = (GLYPH * window.scale_factor()).round().max(1.) as u32;
        let icons = &mut self.icons;
        let rows = self.content.rows.iter().enumerate().map(|(index, entry)| {
            let commands = entry.commands.clone();
            let icon = entry
                .icon
                .as_deref()
                .and_then(|url| icons.image(url, side))
                .map(|image| img(image).flex_none().size(px(GLYPH)).into_any_element());
            let mark = icon.or_else(|| {
                glyph(entry.kind, GLYPH, theme.text).map(IntoElement::into_any_element)
            });
            row(("folder-row", index), index + 1)
                .children(mark)
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .child(SharedString::from(entry.label.clone())),
                )
                .on_click(cx.listener(move |flyout, _, _, _| flyout.run(&commands)))
        });
        let note = self.content.note.map(|note| {
            div()
                .flex_none()
                .h(px(NOTE))
                .px_2()
                .flex()
                .items_center()
                .text_size(px(12.))
                .text_color(color(theme.muted))
                .child(note.text())
        });
        popup::frame(Kind::Flyout)
            .id("folder-flyout")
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
            .p(px(PAD))
            .font_weight(FontWeight::MEDIUM)
            .child(
                row(("folder-open", 0), 0)
                    .child(OPEN_IN_EXPLORER)
                    .on_click(cx.listener(move |flyout, _, _, _| flyout.run(&open))),
            )
            .child(
                div()
                    .h(px(SEPARATOR))
                    .flex_none()
                    .flex()
                    .items_center()
                    .child(div().h(px(1.)).w_full().bg(color(Rgba {
                        a: 0.16,
                        ..theme.text
                    }))),
            )
            .child(
                div()
                    .id("folder-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .flex()
                    .flex_col()
                    .children(rows),
            )
            .children(note)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use loof_ipc::dock::FolderEntry;

    fn entry(label: &str, folder: bool, token: &str) -> FolderEntry {
        FolderEntry {
            label: label.into(),
            folder,
            action_id: token.into(),
            icon: None,
        }
    }

    fn listing(entries: Vec<FolderEntry>, truncated: bool) -> FolderListing {
        FolderListing {
            entries,
            truncated,
            open_action_id: "open-1".into(),
            icons_pending: false,
        }
    }

    fn token(action_id: &str) -> Commands {
        vec![(
            "dock.folder.open",
            serde_json::json!({ "action_id": action_id }),
        )]
    }

    #[test]
    fn a_listing_becomes_one_row_per_entry_after_open_in_explorer() {
        let content = Content::from_listing(&listing(
            vec![
                entry("Docs", true, "t1"),
                entry("a.txt", false, "t2"),
                entry("b.png", false, "t3"),
            ],
            false,
        ));
        assert_eq!(content.open, token("open-1"));
        let rows: Vec<(&str, EntryKind)> = content
            .rows
            .iter()
            .map(|row| (row.label.as_str(), row.kind))
            .collect();
        assert_eq!(
            rows,
            [
                ("Docs", EntryKind::Folder),
                ("a.txt", EntryKind::File),
                ("b.png", EntryKind::File)
            ],
            "the order of the core: sub-folders first"
        );
        assert_eq!(content.note, None);
    }

    #[test]
    fn each_row_sends_its_own_one_shot_token() {
        let content = Content::from_listing(&listing(
            vec![entry("Docs", true, "t1"), entry("a.txt", false, "t2")],
            false,
        ));
        assert_eq!(content.rows[0].commands, token("t1"));
        assert_eq!(content.rows[1].commands, token("t2"));
        assert_ne!(content.rows[0].commands, content.open);
    }

    #[test]
    fn a_truncated_listing_ends_with_the_line_pointing_to_the_explorer() {
        let content = Content::from_listing(&listing(vec![entry("a", false, "t")], true));
        assert_eq!(content.note, Some(Note::More));
        assert_eq!(Note::More.text(), "More items in the Explorer");
        assert_eq!(content.rows.len(), 1);
    }

    #[test]
    fn an_empty_folder_says_so_and_still_opens_in_the_explorer() {
        let content = Content::from_listing(&listing(Vec::new(), false));
        assert!(content.rows.is_empty());
        assert_eq!(content.note, Some(Note::Empty));
        assert_eq!(Note::Empty.text(), "Empty folder");
        assert_eq!(content.open, token("open-1"));
    }

    #[test]
    fn without_a_listing_the_folder_opens_through_its_own_key() {
        let launch = vec![("app.launch", serde_json::json!({ "app_key": "C:\\Docs" }))];
        let loading = Content::loading("C:\\Docs");
        assert_eq!(loading.note, Some(Note::Loading));
        assert_eq!(loading.open, launch);
        assert!(loading.rows.is_empty());
        let failed = Content::from_reply(Err("-32000".into()), "C:\\Docs");
        assert_eq!(failed.note, Some(Note::Unreadable));
        assert_eq!(failed.open, launch);
        // An answer this host cannot read is no better.
        let odd = Content::from_reply(Ok(serde_json::json!({ "entries": 3 })), "C:\\Docs");
        assert_eq!(odd.note, Some(Note::Unreadable));
        assert_eq!(Note::Loading.text(), "Loading…");
    }

    #[test]
    fn the_reply_of_the_core_is_read_as_a_listing() {
        let reply = serde_json::json!({
            "entries": [{ "label": "Docs", "folder": true, "action_id": "t1" }],
            "truncated": false,
            "open_action_id": "open-9"
        });
        let content = Content::from_reply(Ok(reply), "k");
        assert_eq!(content.open, token("open-9"));
        assert_eq!(content.rows.len(), 1);
        assert_eq!(content.rows[0].kind, EntryKind::Folder);
    }

    #[test]
    fn a_long_list_is_capped_in_height_and_scrolls() {
        let rows = |count: usize| {
            Content::from_listing(&listing(
                (0..count)
                    .map(|index| entry(&format!("f{index}"), false, "t"))
                    .collect(),
                false,
            ))
        };
        let short = Layout::new(&rows(3));
        let full = Layout::new(&rows(MAX_VISIBLE_ROWS));
        let long = Layout::new(&rows(200));
        assert_eq!(long.height, full.height, "no taller than a full page");
        assert_eq!(
            short.height + 9. * ROW,
            full.height,
            "a row each up to the cap"
        );
        // The "more" line takes a row of its own under the list.
        let more = Layout::new(&Content::from_listing(&listing(
            vec![entry("a", false, "t")],
            true,
        )));
        let plain = Layout::new(&rows(1));
        assert_eq!(more.height - plain.height, NOTE);
    }

    /// The icons that came with the listing show at once, the others are asked by
    /// token and fill their rows when they come.
    #[test]
    fn rows_take_their_icons_from_the_listing_then_from_the_late_answer() {
        let mut with_icon = entry("a.txt", false, "t1");
        with_icon.icon = Some("https://loof.icons/txt.png".into());
        let mut listed = listing(
            vec![
                with_icon,
                entry("Tool.lnk", false, "t2"),
                entry("Docs", true, "t3"),
            ],
            false,
        );
        listed.icons_pending = true;
        let mut content = Content::from_listing(&listed);
        assert!(content.icons_pending);
        assert_eq!(
            content.rows[0].icon.as_deref(),
            Some("https://loof.icons/txt.png")
        );
        assert_eq!(content.missing_icons(), ["t2", "t3"]);
        let late: BTreeMap<String, String> =
            [("t2".to_owned(), "https://loof.icons/tool.png".to_owned())].into();
        assert!(content.apply_icons(&late));
        assert!(!content.apply_icons(&late), "the same icon changes nothing");
        assert_eq!(
            content.rows[1].icon.as_deref(),
            Some("https://loof.icons/tool.png")
        );
        // A row the shell has no icon for keeps its glyph.
        assert_eq!(content.missing_icons(), ["t3"]);
    }

    #[test]
    fn a_folder_and_a_file_have_a_glyph_an_application_has_none() {
        let color = Rgba::new(1., 1., 1., 1.);
        assert!(glyph(EntryKind::Folder, 32., color).is_some());
        assert!(glyph(EntryKind::File, 32., color).is_some());
        assert!(glyph(EntryKind::Application, 32., color).is_none());
    }

    #[test]
    fn popups_of_a_folder_share_one_owner_per_dock_and_folder() {
        assert_eq!(owner("dock", "C:\\Docs"), "dock-folder:dock:C:\\Docs");
        assert_ne!(owner("dock", "C:\\Docs"), owner("dock", "C:\\Music"));
        assert_ne!(owner("dock", "C:\\Docs"), owner("other", "C:\\Docs"));
    }
}

/// The Flyout of a folder under a shipped Theme, drawn off screen and captured in-process (see
/// `crate::theme_captures`), with its rows showing shell icons. The icons are PNGs of
/// `LOOF_FOLDER_CAPTURE_ICONS`, named after the label of their row (spaces as `_`); without it,
/// the coloured tiles of the Theme captures stand in for them.
///
/// ```powershell
/// $env:LOOF_THEME_CAPTURE_ONLY = 'gloof'; cargo test theme_captures_of_a_folder_flyout -- --ignored
/// ```
#[cfg(test)]
mod captures {
    use gpui::{AppContext, Application, Bounds, WindowBackgroundAppearance, WindowBounds};
    use gpui::{WindowKind, WindowOptions};
    use loof_ipc::dock::FolderEntry;

    use super::*;
    use crate::module_flyout::capture;

    /// The entries, in the order of the core: sub-folders, then files by name, shortcuts without
    /// their extension.
    const ENTRIES: &[(&str, bool)] = &[
        ("Invoices 2026", true),
        ("Projects", true),
        ("archive.zip", false),
        ("backup.ps1", false),
        ("Budget.xlsx", false),
        ("Calculator", false),
        ("charmap.exe", false),
        ("Contract.pdf", false),
        ("Example site", false),
        ("Notepad", false),
        ("notes.txt", false),
        ("photo.png", false),
        ("Quarterly report.docx", false),
        ("README.md", false),
        ("Slides.pptx", false),
        ("Windows folder", false),
    ];

    /// The URL of the icon of a row, from its index and label.
    type Url = Box<dyn Fn(usize, &str) -> String>;

    /// The folder of the icons, and the URL of the icon of a row.
    fn icons() -> (PathBuf, Url) {
        match std::env::var("LOOF_FOLDER_CAPTURE_ICONS") {
            Ok(dir) => (
                PathBuf::from(dir),
                Box::new(|_, label: &str| {
                    format!("https://loof.icons/{}.png", label.replace(' ', "_"))
                }),
            ),
            Err(_) => (
                crate::theme_captures::icons(),
                Box::new(|index, _: &str| {
                    crate::theme_captures::icon(["blue", "orange", "green"][index % 3])
                }),
            ),
        }
    }

    /// The scenes: every icon in, and the moment the late ones have not come yet.
    fn scenes(url: &dyn Fn(usize, &str) -> String) -> Vec<(&'static str, Content)> {
        let listing = |known: usize| FolderListing {
            entries: ENTRIES
                .iter()
                .enumerate()
                .map(|(index, (label, folder))| FolderEntry {
                    label: (*label).into(),
                    folder: *folder,
                    action_id: format!("t{index}"),
                    icon: (index < known).then(|| url(index, label)),
                })
                .collect(),
            truncated: false,
            open_action_id: "open".into(),
            icons_pending: known < ENTRIES.len(),
        };
        vec![
            ("icons", Content::from_listing(&listing(ENTRIES.len()))),
            ("pending", Content::from_listing(&listing(5))),
        ]
    }

    #[test]
    #[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
    fn theme_captures_of_a_folder_flyout() {
        let themes = crate::theme_captures::themes();
        assert_eq!(
            themes.len(),
            1,
            "one Theme per run: LOOF_THEME_CAPTURE_ONLY=<id>"
        );
        let (theme, values) = themes.into_iter().next().expect("a Theme");
        crate::popup_theme::set_style(&crate::theme_captures::style(
            loof_style::popup::tokens(),
            &values,
        ));
        let out = crate::theme_captures::out_dir(theme);
        let (dir, url) = icons();
        let scenes = scenes(&*url);
        let expected = scenes.len();
        let written = Rc::new(RefCell::new(Vec::new()));
        let done = written.clone();
        Application::new().run(move |cx| {
            let registration = loof_gpui_kit::presentation::register().expect("presentation");
            std::mem::forget(registration);
            let mut windows = Vec::new();
            for (index, (name, content)) in scenes.into_iter().enumerate() {
                let (commands, core) = std::sync::mpsc::channel();
                std::mem::forget(core);
                let layout = Layout::new(&content);
                let dir = dir.clone();
                let handle = cx
                    .open_window(
                        WindowOptions {
                            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                                gpui::point(px(0.), px(0.)),
                                gpui::size(px(1.), px(1.)),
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
                        |_, cx| {
                            let flyout = cx.new(|cx| FolderFlyout {
                                id: 1 + index as u64,
                                content,
                                commands,
                                over: false,
                                focus: cx.focus_handle(),
                                claimed: true,
                                nav: Nav::default(),
                                scroll: ScrollHandle::new(),
                                scrolled: 0.,
                                icons: Icons {
                                    dir: Some(dir),
                                    images: HashMap::new(),
                                },
                            });
                            cx.new(|_| capture::Hosted(flyout.into()))
                        },
                    )
                    .expect("window");
                windows.push((
                    handle,
                    (layout.width, layout.height),
                    out.join(format!("folder-flyout-{name}.png")),
                ));
            }
            cx.spawn(async move |cx| {
                for _ in 0..2 {
                    for (handle, size, _) in &windows {
                        let _ = handle.update(cx, |_, window, _| capture::park(window, *size));
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(400))
                        .await;
                }
                for (handle, _, path) in &windows {
                    match loof_gpui_kit::capture::capture_to(*handle, cx, path).await {
                        Ok(()) => done.borrow_mut().push(path.clone()),
                        Err(error) => eprintln!("[capture] {}: {error}", path.display()),
                    }
                }
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });
        for path in written.borrow().iter() {
            eprintln!("[capture] {}", path.display());
        }
        assert_eq!(written.borrow().len(), expected, "a capture failed");
    }
}
