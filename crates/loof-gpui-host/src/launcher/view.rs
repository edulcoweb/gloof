//! The view of the Launcher: a field with the Theme's surface around it, and under it the tiles of
//! the empty state, the results, or the question of a command that asks first.
//!
//! The field keeps the keyboard. Up, Down, Enter, Escape and Ctrl+D reach the view as keys; Left
//! and Right are the field's own (the caret), except while a tile is selected, which a capturing
//! action settles before the field sees them. The kit's global bindings of Tab, Enter and Escape
//! are not bound: nothing here captures a key of another popup, and Enter arrives with its
//! "held" flag, which a held key must not turn into a second launch.
//!
//! Every answer of the core comes back on a channel that a short poll empties, and only while a
//! request is in flight (the same patience as `module_flyout::ask`).

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::time::Duration;

use gpui::{
    App, Bounds, Context, Entity, FontWeight, Image, KeyDownEvent, Pixels, Point, ScrollDelta,
    ScrollWheelEvent, SharedString, Subscription, Timer, Window, div, img, prelude::*, px,
};
use loof_gpui_kit::text_input::{self, BareLook, TextInput, TextInputEvent};
use loof_ipc::launcher::{
    ActivateParams, ActivateResult, FavoriteParams, Home, IconsParams, IconsResult, Item, ItemKind,
    QueryParams, QueryResult, method,
};
use loof_style::Rgba;
use serde_json::{Value, json};

use super::glyph;
use super::layout::{self, *};
use super::model::{
    Answer, Body, Footer, Key, Model, Navigate, Outcome, Selection, Typed, icon_requests,
};
use crate::core_link::{Command, Reply};
use crate::popup_theme::Kind;
use crate::popup_theme::launcher::Look;

/// Key context of the view, for the bindings that belong to it alone.
pub const CONTEXT: &str = "GloofLauncher";
/// How often the answers of the core are looked for while a request is in flight.
const POLL: Duration = Duration::from_millis(8);
/// The longest text the core reads.
const MAX_QUERY_CHARS: usize = loof_ipc::launcher::MAX_QUERY_CHARS;

/// Where the card of the Flyout is, and the height its window was last asked to have.
#[derive(Clone, Copy, Debug)]
pub struct Card {
    pub origin: Point<Pixels>,
    pub height: f32,
}

/// What opens the view.
pub struct Setup {
    pub kind: Kind,
    /// Width of the card (Flyout) or of the content (Fullscreen).
    pub width: f32,
    pub card: Option<Card>,
    pub model: Model,
    pub commands: Sender<Command>,
    /// The answer of `launcher.home` that was not in time to open the window: its token.
    pub late_home: Option<(u64, Receiver<Reply>)>,
    /// A sample for the Launcher's page of the editor: its field never takes the keyboard and
    /// its clicks do nothing.
    pub sample: bool,
}

/// What a request in flight is for.
enum Wait {
    Home(u64),
    Query(u64),
    Icons(Vec<String>),
    Activate { item: Item },
    Favorite { refresh: bool },
}

struct Pending {
    wait: Wait,
    reply: Receiver<Reply>,
}

/// The icons of the applications on screen, resolved to pixels once.
struct Icons {
    dir: Option<PathBuf>,
    /// The URL of the cache the core gave an entry of the last answer.
    urls: HashMap<String, String>,
    /// The URL by label: the icon an entry had in an answer a moment ago stands in for it until the
    /// core says which one it is, so the list does not blink at each keystroke.
    by_label: HashMap<String, String>,
    images: HashMap<(String, u32), Option<Arc<Image>>>,
}

impl Icons {
    fn new() -> Self {
        Self {
            dir: loof_profile::Profile::current()
                .ok()
                .and_then(loof_profile::Profile::icon_cache_dir),
            urls: HashMap::new(),
            by_label: HashMap::new(),
            images: HashMap::new(),
        }
    }

    fn learn(&mut self, labels: &HashMap<String, String>, icons: IconsResult) {
        for (id, url) in icons.icons {
            if let Some(label) = labels.get(&id) {
                self.by_label.insert(label.clone(), url.clone());
            }
            self.urls.insert(id, url);
        }
    }

    /// The icon of an application at `side` physical pixels; `None` leaves the tile blank.
    fn image(&mut self, item: &Item, side: u32) -> Option<Arc<Image>> {
        let url = self
            .urls
            .get(&item.id)
            .or_else(|| self.by_label.get(&item.label))?
            .clone();
        let dir = self.dir.clone()?;
        self.images
            .entry((url.clone(), side))
            .or_insert_with(|| crate::dock::load_icon(&dir, &url, side, None))
            .clone()
    }
}

/// The colors of this frame, all from the Theme (the surface adds none of its own), and the look
/// of the Launcher that the Theme sets: what the view draws is read from here and nowhere else.
#[derive(Clone, Copy)]
struct Ink {
    look: Look,
    strong: gpui::Rgba,
    text: gpui::Rgba,
    muted: gpui::Rgba,
    muted_glyph: Rgba,
    rule: gpui::Rgba,
    raised: gpui::Rgba,
    primary: gpui::Rgba,
    accent_glyph: Rgba,
    transparent: gpui::Rgba,
}

impl Ink {
    fn new(theme: &crate::popup_theme::Theme) -> Self {
        let color = crate::dock_theme::color;
        let faded = crate::dock_theme::faded;
        Self {
            look: theme.launcher,
            strong: color(theme.strong),
            text: color(faded(theme.text, 0.86)),
            muted: color(theme.muted),
            muted_glyph: theme.muted,
            rule: color(faded(theme.text, 0.1)),
            raised: color(theme.raised),
            primary: color(theme.primary_strong),
            accent_glyph: theme.primary_soft,
            transparent: color(Rgba::TRANSPARENT),
        }
    }
}

pub struct Launcher {
    id: u64,
    kind: Kind,
    width: f32,
    card: Option<Card>,
    model: Model,
    input: Entity<TextInput>,
    commands: Sender<Command>,
    pending: Vec<Pending>,
    /// A task is emptying `pending`.
    polling: bool,
    icons: Icons,
    /// Ids whose icon was asked for.
    asked: HashSet<String>,
    /// The input took the keyboard (once, at the first frame).
    claimed: bool,
    /// A launch is in flight: Enter does not launch twice.
    busy: bool,
    /// A sample for the editor: shown at rest, never used.
    sample: bool,
    /// Where the rows were painted at the last frame: the keyboard stirs the liquid there.
    rows_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    _typing: Subscription,
}

impl Launcher {
    pub fn new(id: u64, setup: Setup, cx: &mut Context<Self>) -> Self {
        // Escape is the view's: it clears the text, then closes. A sample has no keyboard.
        if !setup.sample {
            crate::popup::set_editing(id, true);
        }
        let field = crate::popup_theme::launcher_look().field;
        let color = crate::dock_theme::color;
        let input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("Search applications and commands")
                .with_max_chars(MAX_QUERY_CHARS)
                .with_insets(0., 0.)
                .with_bare_look(BareLook {
                    height: field.height,
                    font_size: field.text_size,
                    text: color(field.text).into(),
                    placeholder: color(field.placeholder).into(),
                    caret: color(field.caret).into(),
                    selection: color(field.selection).into(),
                })
        });
        let typing = cx.subscribe(&input, |launcher, input, event: &TextInputEvent, cx| {
            if *event == TextInputEvent::Changed {
                let text = input.read(cx).value().to_owned();
                launcher.typed(text, cx);
            }
        });
        let mut launcher = Self {
            id,
            kind: setup.kind,
            width: setup.width,
            card: setup.card,
            model: setup.model,
            input,
            commands: setup.commands,
            pending: Vec::new(),
            polling: false,
            icons: Icons::new(),
            asked: HashSet::new(),
            // A sample never takes the keyboard: its field is not focused.
            claimed: setup.sample,
            busy: false,
            sample: setup.sample,
            rows_bounds: Rc::default(),
            _typing: typing,
        };
        if let Some((token, reply)) = setup.late_home {
            launcher.pending.push(Pending {
                wait: Wait::Home(token),
                reply,
            });
            launcher.ensure_polling(cx);
        }
        launcher.want_icons(cx);
        launcher
    }

    // --- Talking to the core -----------------------------------------------------------------

    fn request(&mut self, method: &'static str, params: Value, wait: Wait, cx: &mut Context<Self>) {
        let (command, reply) = Command::request(method, params);
        if self.commands.send(command).is_err() {
            // The connection is gone: nothing will answer.
            if matches!(wait, Wait::Activate { .. }) {
                self.busy = false;
            }
            return;
        }
        self.pending.push(Pending { wait, reply });
        self.ensure_polling(cx);
    }

    /// Looks for the answers every few milliseconds, as long as one is awaited.
    fn ensure_polling(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.polling, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                Timer::after(POLL).await;
                match this.update(cx, |launcher, cx| launcher.drain(cx)) {
                    Ok(true) => {}
                    _ => return,
                }
            }
        })
        .detach();
    }

    /// Takes the answers that came. Returns whether some are still awaited.
    fn drain(&mut self, cx: &mut Context<Self>) -> bool {
        let mut changed = false;
        let mut index = 0;
        while index < self.pending.len() {
            let reply = match self.pending[index].reply.try_recv() {
                Err(TryRecvError::Empty) => {
                    index += 1;
                    continue;
                }
                Ok(reply) => Some(reply),
                Err(TryRecvError::Disconnected) => None,
            };
            let Pending { wait, .. } = self.pending.remove(index);
            changed |= self.answered(wait, reply, cx);
        }
        self.polling = !self.pending.is_empty();
        if changed {
            cx.notify();
        }
        self.polling
    }

    /// An answer came (`None`: the connection closed without one). Returns whether the view changed.
    fn answered(&mut self, wait: Wait, reply: Option<Reply>, cx: &mut Context<Self>) -> bool {
        match wait {
            Wait::Home(token) => {
                let Some(home) = reply.and_then(parse::<Home>) else {
                    return false;
                };
                let taken = self.model.accept_home(token, home);
                if taken {
                    self.asked.clear();
                    self.want_icons(cx);
                }
                taken
            }
            Wait::Query(seq) => {
                // An error leaves no results rather than a list that never comes.
                let result = reply.and_then(parse::<QueryResult>).unwrap_or(QueryResult {
                    seq,
                    results: Vec::new(),
                    superseded: false,
                });
                match self.model.accept_query(result) {
                    Answer::Ignored => false,
                    Answer::Shown => {
                        self.asked.clear();
                        self.want_icons(cx);
                        true
                    }
                    Answer::Activate(item) => {
                        self.asked.clear();
                        self.want_icons(cx);
                        self.activate(item, false, cx);
                        true
                    }
                }
            }
            Wait::Icons(ids) => {
                let Some(icons) = reply.and_then(parse::<IconsResult>) else {
                    return false;
                };
                let labels: HashMap<String, String> = self
                    .model
                    .results()
                    .iter()
                    .chain(&self.model.home().recent)
                    .chain(&self.model.home().favorites)
                    .filter(|item| ids.contains(&item.id))
                    .map(|item| (item.id.clone(), item.label.clone()))
                    .collect();
                let any = !icons.icons.is_empty();
                self.icons.learn(&labels, icons);
                any
            }
            Wait::Activate { item } => {
                self.busy = false;
                match reply {
                    Some(Ok(value)) => {
                        let result =
                            serde_json::from_value::<ActivateResult>(value).unwrap_or_default();
                        if result.needs_confirmation {
                            self.model.ask(item);
                            true
                        } else {
                            crate::popup::close_later(self.id);
                            false
                        }
                    }
                    Some(Err(message)) => {
                        eprintln!(
                            "[loof-gpui-host] launcher: {} not launched ({message})",
                            item.label
                        );
                        // The ids on screen may be stale: ask again for what is typed.
                        self.refresh(cx);
                        false
                    }
                    None => false,
                }
            }
            Wait::Favorite { refresh } => {
                match reply {
                    Some(Ok(_)) if refresh => self.refresh(cx),
                    Some(Ok(_)) => {}
                    _ => self.refresh(cx),
                }
                false
            }
        }
    }

    /// Asks the core again for what is on screen.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let typed = self.model.refresh();
        self.send(typed, cx);
    }

    fn send(&mut self, typed: Typed, cx: &mut Context<Self>) {
        match typed {
            Typed::Unchanged => {}
            Typed::Query { seq, text } => self.request(
                method::QUERY,
                json!(QueryParams { query: text, seq }),
                Wait::Query(seq),
                cx,
            ),
            Typed::Home { token } => self.request(method::HOME, json!({}), Wait::Home(token), cx),
        }
    }

    /// The text of the field changed.
    fn typed(&mut self, text: String, cx: &mut Context<Self>) {
        let typed = self.model.typed(&text);
        self.send(typed, cx);
        cx.notify();
    }

    /// Asks for the icons of the applications on screen, `MAX_ICON_REQUEST` at a time.
    fn want_icons(&mut self, cx: &mut Context<Self>) {
        let wanted = self.model.visible_applications();
        for ids in icon_requests(&wanted, &mut self.asked) {
            self.request(
                method::ICONS,
                json!(IconsParams { ids: ids.clone() }),
                Wait::Icons(ids),
                cx,
            );
        }
    }

    /// Launches an entry. The core is allowed the foreground first: the launched program takes it
    /// from the Launcher, which closes once the launch went through.
    fn activate(&mut self, item: Item, confirmed: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        crate::native::allow_core_foreground();
        let params = json!(ActivateParams {
            id: item.id.clone(),
            confirmed
        });
        self.request(method::ACTIVATE, params, Wait::Activate { item }, cx);
    }

    fn pin(&mut self, item: Item, pinned: bool, refresh: bool, cx: &mut Context<Self>) {
        let params = json!(FavoriteParams {
            id: item.id,
            pinned
        });
        self.request(method::FAVORITE, params, Wait::Favorite { refresh }, cx);
    }

    // --- Keys and pointer --------------------------------------------------------------------

    /// A key reached the model. Returns whether it was used.
    fn press(&mut self, key: Key, held: bool, cx: &mut Context<Self>) -> bool {
        match self.model.press(key, held) {
            Outcome::Ignored => return false,
            Outcome::Handled => {}
            Outcome::Activate(item) => self.activate(item, false, cx),
            Outcome::Confirm(item) => self.activate(item, true, cx),
            Outcome::Pin {
                item,
                pinned,
                refresh,
            } => self.pin(item, pinned, refresh, cx),
            Outcome::Clear => {
                self.input.update(cx, |input, cx| input.set_value("", cx));
                self.typed(String::new(), cx);
            }
            Outcome::Close => crate::popup::close_later(self.id),
        }
        // The selection or the window on the results may have moved.
        self.want_icons(cx);
        cx.notify();
        true
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &Window, cx: &mut Context<Self>) {
        // Tab has nowhere to go (the field is the only stop) and would type a space into it.
        if event.keystroke.key == "tab" {
            cx.stop_propagation();
            return;
        }
        let Some(key) = Key::parse(&event.keystroke.key, &event.keystroke.modifiers) else {
            return;
        };
        let top = self.model.visible().start;
        if self.press(key, event.is_held, cx) {
            // The list slides when the selection walks past its edge, as under the wheel.
            if let Some(at) = self.selected_row_center() {
                self.stir(top, at, window, cx);
            }
            cx.stop_propagation();
        }
    }

    /// The center of the selected row, as the rows were painted at the last frame.
    fn selected_row_center(&self) -> Option<Point<Pixels>> {
        let Selection::Row(index) = self.model.selection() else {
            return None;
        };
        let bounds = self.rows_bounds.get()?;
        let visible = self.model.visible();
        let rows = visible.len().max(1) as f32;
        let offset = index
            .saturating_sub(visible.start)
            .min(visible.len().saturating_sub(1));
        let height = bounds.size.height / rows;
        Some(gpui::point(
            bounds.center().x,
            bounds.origin.y + height * (offset as f32 + 0.5),
        ))
    }

    /// The rows slid since the list's first visible row was `top`: the liquid under them, around
    /// `at`, goes with them.
    fn stir(&self, top: usize, at: Point<Pixels>, window: &Window, cx: &mut App) {
        let moved = self.model.visible().start as f32 - top as f32;
        if moved == 0. {
            return;
        }
        let row = crate::popup_theme::launcher_look().items.height.max(1.);
        // The rows slide up as the list goes down.
        crate::popup::content_moved(window, cx, at, (0., -moved * row), self.width);
    }

    /// A click elsewhere than in the field does not take the keyboard from it.
    fn refocus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.read(cx).focus(window);
    }

    fn click_row(&mut self, index: usize, cx: &mut Context<Self>) {
        self.model.select_row(index);
        self.chosen(cx);
    }

    fn click_tile(&mut self, row: usize, col: usize, cx: &mut Context<Self>) {
        self.model.select_tile(row, col);
        self.chosen(cx);
    }

    /// The pointer chose what the selection is on.
    fn chosen(&mut self, cx: &mut Context<Self>) {
        match self.model.selected() {
            Some(item) if !self.model.pending() => self.activate(item, false, cx),
            _ => {}
        }
        cx.notify();
    }

    fn click_star(&mut self, cx: &mut Context<Self>) {
        self.press(Key::TogglePin, false, cx);
    }

    fn scrolled(&mut self, event: &ScrollWheelEvent, window: &Window, cx: &mut Context<Self>) {
        let row = crate::popup_theme::launcher_look().items.height.max(1.);
        // GPUI counts a wheel notch toward the top as positive.
        let pixels = match event.delta {
            ScrollDelta::Lines(lines) => lines.y * row,
            ScrollDelta::Pixels(pixels) => f32::from(pixels.y),
        };
        let rows = (-pixels / row).round() as isize;
        let rows = if rows == 0 && pixels != 0. {
            if pixels < 0. { 1 } else { -1 }
        } else {
            rows
        };
        if rows != 0 {
            let top = self.model.visible().start;
            self.model.scroll(rows);
            self.stir(top, event.position, window, cx);
            self.want_icons(cx);
            cx.notify();
        }
        cx.stop_propagation();
    }

    // --- Drawing -----------------------------------------------------------------------------

    /// The window of the Flyout is its card: it follows the height of what the card holds.
    fn fit(&mut self, look: &Look, border: f32, cx: &mut Context<Self>) {
        let Some(card) = &mut self.card else {
            return;
        };
        let wanted = layout::flyout_height(&self.model, look, border);
        if (wanted - card.height).abs() < 0.5 {
            return;
        }
        card.height = wanted;
        let bounds = layout::card_bounds(card.origin, self.width, wanted);
        let (id, kind) = (self.id, self.kind);
        cx.spawn(async move |this, cx| {
            if crate::popup::resize(id, kind, bounds) {
                return;
            }
            // Not shown yet: ask again at the next frame.
            Timer::after(Duration::from_millis(30)).await;
            let _ = this.update(cx, |launcher, cx| {
                if let Some(card) = &mut launcher.card {
                    card.height = -1.;
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn field(&self, ink: &Ink, scale: f32) -> gpui::Div {
        let field = &ink.look.field;
        div()
            .flex_none()
            .h(px(field.height))
            .px(px(field.padding))
            .flex()
            .items_center()
            .gap(px(field.gap))
            .child(
                img(glyph::magnifier(field.icon, field.icon_size, scale))
                    .flex_none()
                    .size(px(field.icon_size)),
            )
            .child(div().flex_1().min_w_0().child(self.input.clone()))
    }

    /// The icon of an entry: its own, a pictogram for a command, or a blank tile.
    fn tile(
        &mut self,
        item: &Item,
        side: f32,
        radius: f32,
        selected: bool,
        ink: &Ink,
        scale: f32,
    ) -> gpui::Div {
        let physical = (side * scale).round().max(1.) as u32;
        let tile = div().flex_none().size(px(side)).rounded(px(radius));
        match item.kind {
            ItemKind::Application => match self.icons.image(item, physical) {
                Some(image) => tile.child(img(image).size(px(side))),
                // Neither a letter nor a guess: a quiet tile that waits for its icon.
                None => tile.bg(ink.rule),
            },
            ItemKind::Command => {
                let inner = (side * 0.58).round();
                let color = if selected {
                    ink.look.items.title
                } else {
                    ink.muted_glyph
                };
                tile.flex()
                    .items_center()
                    .justify_center()
                    .border_1()
                    .border_color(ink.rule)
                    .child(
                        img(glyph::command(
                            item.icon.as_deref().unwrap_or_default(),
                            color,
                            inner,
                            scale,
                        ))
                        .size(px(inner)),
                    )
            }
        }
    }

    fn strips(&mut self, ink: &Ink, scale: f32, cx: &mut Context<Self>) -> gpui::Div {
        let selection = self.model.selection();
        let look = ink.look;
        let color = crate::dock_theme::color;
        let mut body = div().flex_none().flex().flex_col();
        for (row, (strip, items)) in self.model.strips().into_iter().enumerate() {
            let mut tiles = div()
                .flex_none()
                .flex()
                .gap(px(look.tiles.gap))
                .pb(px(look.tiles.gap));
            let count = items.len();
            for (col, item) in items.into_iter().enumerate() {
                let selected = selection == Selection::Tile { row, col };
                let label = SharedString::from(item.label.clone());
                let icon = self.tile(&item, look.tiles.icon_size, 8., selected, ink, scale);
                let tile = div()
                    .id(("launcher-tile", row * 16 + col))
                    .flex_1()
                    .min_w_0()
                    .h(px(look.tiles.height))
                    .px(px(look.tiles.padding))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(look.tiles.icon_gap))
                    .rounded(px(look.items.radius))
                    .border(px(look.items.border_width))
                    .text_size(px(look.tiles.text_size))
                    .cursor_pointer()
                    .child(icon)
                    .child(div().max_w_full().truncate().child(label));
                let tile = if selected {
                    tile.bg(color(look.items.selected_background))
                        .border_color(color(look.items.selected_border))
                        .text_color(color(look.items.selected_title))
                } else {
                    let hover = color(look.items.hover);
                    tile.bg(color(look.items.background))
                        .border_color(ink.transparent)
                        .text_color(color(look.items.title))
                        .hover(move |style| style.bg(hover))
                };
                tiles = tiles.child(tile.on_click(cx.listener(move |launcher, _, window, cx| {
                    launcher.refocus(window, cx);
                    launcher.click_tile(row, col, cx)
                })));
            }
            // A short row keeps the width of a tile of a full one.
            for _ in count..loof_ipc::launcher::HOME_ROW {
                tiles = tiles.child(div().flex_1().min_w_0());
            }
            body = body
                .child(
                    div()
                        .flex_none()
                        .h(px(look.sections.height))
                        .px(px(look.sections.padding))
                        .pb(px(look.sections.gap))
                        .flex()
                        .items_end()
                        .text_size(px(look.sections.text_size))
                        .font_weight(FontWeight::BOLD)
                        .text_color(color(look.sections.text))
                        .child(strip.caption().to_uppercase()),
                )
                .child(tiles);
        }
        body
    }

    fn rows(&mut self, ink: &Ink, scale: f32, cx: &mut Context<Self>) -> gpui::Div {
        let look = ink.look;
        let color = crate::dock_theme::color;
        let selection = self.model.selection();
        let visible = self.model.visible();
        let items: Vec<(usize, Item)> = self.model.results()[visible.clone()]
            .iter()
            .cloned()
            .enumerate()
            .map(|(offset, item)| (visible.start + offset, item))
            .collect();
        let rows_bounds = self.rows_bounds.clone();
        let probe = gpui::canvas(
            move |painted, _, _| rows_bounds.set(Some(painted)),
            |_, (), _, _| {},
        )
        .absolute()
        .left_0()
        .top_0()
        .size_full();
        let mut list = div()
            .flex_none()
            .relative()
            .flex()
            .flex_col()
            .child(probe)
            .on_scroll_wheel(
                cx.listener(|launcher, event: &ScrollWheelEvent, window, cx| {
                    launcher.scrolled(event, window, cx)
                }),
            );
        for (index, item) in items {
            let selected = selection == Selection::Row(index);
            let icon = self.tile(&item, look.items.icon_size, 6., selected, ink, scale);
            let row = div()
                .id(("launcher-row", index))
                .flex_none()
                .h(px(look.items.height))
                .px(px(look.items.padding))
                .flex()
                .items_center()
                .gap(px(look.items.gap))
                .rounded(px(look.items.radius))
                .border(px(look.items.border_width))
                .text_size(px(look.items.text_size))
                .cursor_pointer()
                .child(icon)
                // The core does not say which letters matched: the label is drawn as it is.
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(SharedString::from(item.label.clone())),
                );
            let row = if selected {
                let kind = match item.kind {
                    ItemKind::Application => "Application",
                    ItemKind::Command => "Command",
                };
                let star = div()
                    .id(("launcher-star", index))
                    .flex_none()
                    .size(px(20.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .child(
                        img(glyph::star(
                            if item.favorite {
                                ink.accent_glyph
                            } else {
                                ink.muted_glyph
                            },
                            item.favorite,
                            14.,
                            scale,
                        ))
                        .size(px(14.)),
                    )
                    .on_click(cx.listener(|launcher, _, window, cx| {
                        cx.stop_propagation();
                        launcher.refocus(window, cx);
                        launcher.click_star(cx);
                    }));
                row.bg(color(look.items.selected_background))
                    .border_color(color(look.items.selected_border))
                    .text_color(color(look.items.selected_title))
                    // The type is written on the selected line only.
                    .child(star)
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(look.items.detail_size))
                            .text_color(color(look.items.detail))
                            .child(kind),
                    )
            } else {
                let hover = color(look.items.hover);
                row.bg(color(look.items.background))
                    .border_color(ink.transparent)
                    .text_color(color(look.items.title))
                    .hover(move |style| style.bg(hover))
            };
            list = list.child(row.on_click(cx.listener(move |launcher, _, window, cx| {
                launcher.refocus(window, cx);
                launcher.click_row(index, cx)
            })));
        }
        list
    }

    fn question(
        &mut self,
        item: &Item,
        ink: &Ink,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let theme = crate::popup_theme::current();
        let button = |id: &'static str, label: SharedString| {
            div()
                .id(id)
                .min_w(px(96.))
                .px(px(16.))
                .py(px(8.))
                .flex()
                .justify_center()
                .rounded(px(theme.radius))
                .cursor_pointer()
                .child(label)
        };
        let cancel = button("launcher-cancel", "Cancel".into())
            .bg(ink.rule)
            .text_color(ink.text)
            .on_click(cx.listener(|launcher, _, window, cx| {
                launcher.refocus(window, cx);
                launcher.press(Key::Escape, false, cx);
            }));
        let accept = button("launcher-confirm", SharedString::from(item.label.clone()))
            // The answer to the question is the primary action: red is for a deletion.
            .bg(ink.primary)
            .text_color(ink.strong)
            .on_click(cx.listener(|launcher, _, window, cx| {
                launcher.refocus(window, cx);
                launcher.press(Key::Enter, false, cx);
            }));
        div()
            .flex_none()
            .h(px(CONFIRM))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .child(self.tile(item, ink.look.tiles.icon_size, 8., false, ink, scale))
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ink.strong)
                    .child(SharedString::from(format!("{}?", item.label))),
            )
            .child(div().flex().gap(px(8.)).child(cancel).child(accept))
    }

    fn footer(&self, footer: Footer, ink: &Ink) -> gpui::Div {
        let key = |name: &'static str| {
            div()
                .h(px(16.))
                .px(px(4.))
                .flex()
                .items_center()
                .rounded(px(4.))
                .border_1()
                .border_color(ink.rule)
                .bg(ink.raised)
                .text_size(px(11.))
                .text_color(ink.text)
                .child(name)
        };
        let hint = |keys: Vec<gpui::Div>, label: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .children(keys)
                .child(label)
        };
        let mut bar = div()
            .flex_none()
            .mt(px(FOOTER_GAP))
            .h(px(FOOTER))
            .px(px(ROW_PAD))
            .flex()
            .items_center()
            .gap(px(16.))
            .border_t_1()
            .border_color(ink.rule)
            .text_size(px(11.))
            .text_color(ink.muted);
        match footer.navigate {
            Some(Navigate::List) => {
                bar = bar.child(hint(vec![key("↑"), key("↓")], "Navigate"));
            }
            Some(Navigate::Grid) => {
                bar = bar.child(hint(
                    vec![key("←"), key("→"), key("↑"), key("↓")],
                    "Navigate",
                ));
            }
            None => {}
        }
        bar.child(hint(vec![key("Enter")], footer.enter))
            .child(hint(vec![key("Esc")], footer.escape))
    }
}

/// The value of an answer, when there is one of the shape asked for.
fn parse<T: serde::de::DeserializeOwned>(reply: Reply) -> Option<T> {
    serde_json::from_value(reply.ok()?).ok()
}

impl Render for Launcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !std::mem::replace(&mut self.claimed, true) {
            self.input.read(cx).focus(window);
        }
        let theme = crate::popup_theme::current();
        let surface = theme.launcher_surface(self.kind);
        self.fit(&theme.launcher, surface.border_vertical(), cx);
        let ink = Ink::new(&theme);
        let scale = window.scale_factor();
        let overlay = self.kind == Kind::Overlay;

        let mut column = div().flex_none().w_full().flex().flex_col();
        column = column.child(self.field(&ink, scale));
        let body = self.model.body();
        if body != Body::Nothing {
            column = column.child(
                div()
                    .flex_none()
                    .h(px(ink.look.divider.size))
                    .mx(px(ink.look.divider.inset))
                    .mb(px(ink.look.divider.gap))
                    .bg(crate::dock_theme::color(ink.look.divider.color)),
            );
        }
        column = match body {
            Body::Nothing => column,
            Body::Tiles => column.child(self.strips(&ink, scale, cx)),
            Body::List => column.child(self.rows(&ink, scale, cx)),
            Body::NoResults => column.child(
                div()
                    .flex_none()
                    .h(px(MESSAGE))
                    .px(px(ROW_PAD))
                    .flex()
                    .items_center()
                    .text_color(ink.muted)
                    .child("No results"),
            ),
            Body::Confirm => match self.model.confirming().cloned() {
                Some(item) => column.child(self.question(&item, &ink, scale, cx)),
                None => column,
            },
        };
        if let Some(footer) = self.model.footer() {
            column = column.child(self.footer(footer, &ink));
        }

        let frame = crate::popup::plain_frame_on(surface)
            .id("launcher")
            .key_context(CONTEXT)
            .font_weight(FontWeight::MEDIUM)
            .on_key_down(cx.listener(|launcher, event: &KeyDownEvent, window, cx| {
                launcher.on_key(event, window, cx)
            }))
            // While a tile is selected the arrows walk the row; otherwise they are the caret's.
            .capture_action(cx.listener(|launcher, _: &text_input::Left, _, cx| {
                if launcher.press(Key::Left, false, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|launcher, _: &text_input::Right, _, cx| {
                if launcher.press(Key::Right, false, cx) {
                    cx.stop_propagation();
                }
            }));
        if overlay {
            let top = layout::overlay_top(f32::from(window.viewport_size().height));
            let screen = f32::from(window.viewport_size().width);
            let width = layout::overlay_width(
                self.width,
                screen,
                theme.overlay_inset,
                theme.overlay_content_max_width,
            );
            frame
                .items_center()
                .px(px(theme.overlay_inset))
                .pt(px(top))
                // A click on the backdrop closes, like the System menu's.
                .on_click(cx.listener(|launcher, _, _, _| crate::popup::close_later(launcher.id)))
                .child(
                    column
                        .w(px(width))
                        .id("launcher-content")
                        .on_click(|_, _, cx| cx.stop_propagation()),
                )
        } else {
            frame
                .pt(px(ink.look.frame.padding[0]))
                .pr(px(ink.look.frame.padding[1]))
                .pb(px(ink.look.frame.padding[2]))
                .pl(px(ink.look.frame.padding[3]))
                .child(column)
                // A sample is seen, not used: a pane over it takes the pointer, and nothing
                // under it is hovered or clicked.
                .when(self.sample, |frame| {
                    frame.relative().child(
                        div()
                            .id("launcher-sample")
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .occlude(),
                    )
                })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_read_in_the_shape_of_the_contract_and_an_error_is_not_one() {
        let result = parse::<QueryResult>(Ok(json!({
            "seq": 3,
            "results": [{ "id": "7.0", "label": "Terminal", "kind": "application" }],
        })))
        .expect("a result");
        assert!(!result.superseded);
        assert_eq!(result.results[0].label, "Terminal");
        let given_up = parse::<QueryResult>(Ok(json!({
            "seq": 4, "results": [], "superseded": true,
        })))
        .expect("a result");
        assert!(given_up.superseded);
        assert!(parse::<QueryResult>(Err("no launcher".into())).is_none());
        assert!(parse::<QueryResult>(Ok(json!({ "nope": 1 }))).is_none());
        let home = parse::<Home>(Ok(json!({ "recent": [], "favorites": [] }))).expect("a home");
        assert!(home.recent.is_empty() && home.favorites.is_empty());
        // A refusal to launch has no `needs_confirmation`, and none means none.
        let none = serde_json::from_value::<ActivateResult>(json!({})).unwrap_or_default();
        assert!(!none.needs_confirmation);
    }

    /// What a Theme sets for the Launcher reaches what the view draws with: its `Ink` holds the
    /// look, and the colors it derives for the other parts stay the popup's.
    #[test]
    fn the_view_reads_what_the_theme_sets_for_the_launcher() {
        use loof_style::{Declaration, Layer, Origin, popup, resolve};
        let style = resolve(
            popup::tokens(),
            &[
                loof_style::derive::registry_layer(popup::tokens()),
                Layer {
                    origin: Origin::Theme,
                    declarations: vec![Declaration {
                        name: "launcher.items.selected-background".to_owned(),
                        raw: "#102030".to_owned(),
                    }],
                },
            ],
        );
        let theme = crate::popup_theme::Theme::from_style(&style);
        let ink = Ink::new(&theme);
        assert_eq!(ink.look.items.selected_background.r, 16. / 255.);
        assert_eq!(ink.look.items.height, 40.);
        // The legacy colors of the question and the footer are the popup's.
        let plain = Ink::new(&crate::popup_theme::Theme::default());
        assert_eq!(ink.rule, plain.rule);
        assert_eq!(ink.strong, plain.strong);
        // A taller field makes a taller card: the window follows the look, not a constant.
        let mut taller = ink.look;
        taller.field.height += 10.;
        let model = Model::new();
        assert_eq!(
            layout::content_height(&model, &taller),
            layout::content_height(&model, &ink.look) + 10.
        );
    }

    #[test]
    fn an_icon_is_known_by_its_id_and_stands_in_for_the_label_in_the_next_answer() {
        let mut icons = Icons::new();
        let labels = HashMap::from([("1.0".to_owned(), "Firefox".to_owned())]);
        icons.learn(
            &labels,
            IconsResult {
                icons: [("1.0".to_owned(), "https://loof.icons/a.png".to_owned())].into(),
            },
        );
        assert_eq!(icons.urls["1.0"], "https://loof.icons/a.png");
        assert_eq!(icons.by_label["Firefox"], "https://loof.icons/a.png");
        // An id the core did not answer for stays unknown.
        assert!(!icons.urls.contains_key("1.1"));
    }
}

#[cfg(test)]
mod capture;
