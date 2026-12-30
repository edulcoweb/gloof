//! What the Launcher shows and how its keys move through it, without a window.
//!
//! The field always keeps the keyboard focus: the arrows only move a *selection* (a tile of the
//! empty state, a row of the results), they never take the focus away from the text.
//! The state is pure so that every key, every stale answer and every request for icons is tested
//! without GPUI.

use std::collections::HashSet;
use std::ops::Range;

use loof_ipc::launcher::{Home, Item, ItemKind, MAX_ICON_REQUEST, QueryResult};

/// Results visible at once; the rest scrolls.
pub const VISIBLE_ROWS: usize = 6;

/// A key the Launcher acts on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Enter,
    Escape,
    /// Ctrl+D: pins the selected entry, or unpins it.
    TogglePin,
}

impl Key {
    /// `key` is the name GPUI gives a keystroke (`up`, `enter`, `d`...). A shortcut is not for the
    /// Launcher, except Ctrl+D.
    pub fn parse(key: &str, modifiers: &gpui::Modifiers) -> Option<Self> {
        if modifiers.control && !modifiers.alt && !modifiers.platform && !modifiers.shift {
            return (key == "d").then_some(Self::TogglePin);
        }
        if modifiers.control || modifiers.alt || modifiers.platform {
            return None;
        }
        Some(match key {
            "up" => Self::Up,
            "down" => Self::Down,
            "left" => Self::Left,
            "right" => Self::Right,
            "enter" => Self::Enter,
            "escape" => Self::Escape,
            _ => return None,
        })
    }
}

/// The selection: nothing (the field alone), a tile of the empty state, or a result.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Selection {
    #[default]
    None,
    /// `row` counts the rows that are shown (a row with no entry is not).
    Tile {
        row: usize,
        col: usize,
    },
    Row(usize),
}

/// What the area under the field holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Body {
    /// The field alone: the empty state has nothing to list yet.
    Nothing,
    /// The rows of tiles, `Recent` then `Favorites`.
    Tiles,
    /// The results.
    List,
    /// A search that found nothing.
    NoResults,
    /// The question of a command that asks first.
    Confirm,
}

/// A row of tiles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Strip {
    Recent,
    Favorites,
}

impl Strip {
    pub fn caption(self) -> &'static str {
        match self {
            Self::Recent => "Recent",
            Self::Favorites => "Favorites",
        }
    }
}

/// What the keys of the footer say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Footer {
    pub navigate: Option<Navigate>,
    /// `Open`, `Run` or `Confirm`.
    pub enter: &'static str,
    /// `Clear`, `Close` or `Cancel`.
    pub escape: &'static str,
}

/// The arrows the footer shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Navigate {
    /// Up and down, through the results.
    List,
    /// All four, through the tiles.
    Grid,
}

/// What a key did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Not for the Launcher: the key goes on its way (the caret moves, a letter is typed).
    Ignored,
    /// The state changed, or the key was used up with no effect: draw again.
    Handled,
    /// Launch this entry.
    Activate(Item),
    /// The question was answered yes: launch this entry, confirmed.
    Confirm(Item),
    /// Pin (`true`) or unpin the entry. `refresh` when the rows of the empty state must be asked
    /// again, because they moved.
    Pin {
        item: Item,
        pinned: bool,
        refresh: bool,
    },
    /// Empty the field.
    Clear,
    /// Close the Launcher.
    Close,
}

/// What a keystroke in the field asks of the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Typed {
    /// The text did not change.
    Unchanged,
    /// Ask `launcher.query` for the text, under this sequence number.
    Query { seq: u64, text: String },
    /// The field is empty: ask `launcher.home` again, under this token.
    Home { token: u64 },
}

/// What an answer to a query led to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Not the answer of the last query: dropped.
    Ignored,
    /// The results are shown.
    Shown,
    /// The results are shown, and the Enter pressed while waiting for them launches this one.
    Activate(Item),
}

#[derive(Debug, Default)]
pub struct Model {
    /// The text of the field.
    query: String,
    home: Home,
    results: Vec<Item>,
    /// Whether the results (and not the tiles) are what is shown.
    listing: bool,
    selection: Selection,
    /// The first result that is visible.
    top: usize,
    /// Sequence number of the last query sent.
    seq: u64,
    /// The sequence number the results answer.
    answered: Option<u64>,
    /// Token of the last request of the empty state.
    home_token: u64,
    /// Enter was pressed before the answer of the last query: it launches the first result.
    deferred: bool,
    confirming: Option<Item>,
}

impl Model {
    pub fn new() -> Self {
        Self::default()
    }

    fn searching(&self) -> bool {
        !self.query.trim().is_empty()
    }

    /// The last query has no answer yet.
    pub fn pending(&self) -> bool {
        self.searching() && self.answered != Some(self.seq)
    }

    pub fn home(&self) -> &Home {
        &self.home
    }

    pub fn results(&self) -> &[Item] {
        &self.results
    }

    pub fn selection(&self) -> Selection {
        self.selection
    }

    pub fn confirming(&self) -> Option<&Item> {
        self.confirming.as_ref()
    }

    /// Asks for the empty state again: the token to ask under.
    pub fn begin_home(&mut self) -> u64 {
        self.home_token += 1;
        self.home_token
    }

    /// The text of the field changed to `text`.
    pub fn typed(&mut self, text: &str) -> Typed {
        if text == self.query {
            return Typed::Unchanged;
        }
        self.query = text.to_owned();
        self.deferred = false;
        self.confirming = None;
        // Whatever was in flight answers a text that is gone.
        self.seq += 1;
        if !self.searching() {
            self.listing = false;
            self.results.clear();
            self.answered = None;
            self.selection = Selection::None;
            self.top = 0;
            return Typed::Home {
                token: self.begin_home(),
            };
        }
        if !self.listing {
            self.selection = Selection::None;
        }
        Typed::Query {
            seq: self.seq,
            text: self.query.clone(),
        }
    }

    /// The ids on screen are no good any more (a launch was refused, a pin failed): asks again for
    /// the same text, or for the empty state, under a new sequence number.
    pub fn refresh(&mut self) -> Typed {
        if !self.searching() {
            return Typed::Home {
                token: self.begin_home(),
            };
        }
        self.seq += 1;
        Typed::Query {
            seq: self.seq,
            text: self.query.clone(),
        }
    }

    /// The answer of `launcher.home`. Dropped when it is not the last, or when the text is back.
    pub fn accept_home(&mut self, token: u64, home: Home) -> bool {
        if token != self.home_token || self.searching() {
            return false;
        }
        self.home = home;
        // A tile stays selected where it was, or on the nearest one that is left.
        let strips = self.strips();
        self.selection = match (self.selection, strips.len().checked_sub(1)) {
            (Selection::Tile { row, col }, Some(last)) => {
                let row = row.min(last);
                Selection::Tile {
                    row,
                    col: col.min(strips[row].1.len() - 1),
                }
            }
            _ => Selection::None,
        };
        true
    }

    /// The answer of `launcher.query`. Only the answer of the last query counts: an older one, or
    /// one the core gave up on (`superseded`), is dropped.
    pub fn accept_query(&mut self, result: QueryResult) -> Answer {
        if result.superseded || result.seq != self.seq || !self.searching() {
            return Answer::Ignored;
        }
        self.answered = Some(result.seq);
        self.results = result.results;
        self.listing = true;
        self.top = 0;
        self.selection = if self.results.is_empty() {
            Selection::None
        } else {
            Selection::Row(0)
        };
        if std::mem::take(&mut self.deferred)
            && let Some(first) = self.results.first()
        {
            return Answer::Activate(first.clone());
        }
        Answer::Shown
    }

    /// The rows of tiles that have something in them.
    pub fn strips(&self) -> Vec<(Strip, Vec<Item>)> {
        [
            (Strip::Recent, &self.home.recent),
            (Strip::Favorites, &self.home.favorites),
        ]
        .into_iter()
        .filter(|(_, items)| !items.is_empty())
        .map(|(strip, items)| (strip, items.clone()))
        .collect()
    }

    pub fn body(&self) -> Body {
        if self.confirming.is_some() {
            Body::Confirm
        } else if self.listing {
            if self.results.is_empty() {
                Body::NoResults
            } else {
                Body::List
            }
        } else if self.home.recent.is_empty() && self.home.favorites.is_empty() {
            Body::Nothing
        } else {
            Body::Tiles
        }
    }

    /// The entry the selection is on.
    pub fn selected(&self) -> Option<Item> {
        match self.selection {
            Selection::None => None,
            Selection::Row(row) if self.listing => self.results.get(row).cloned(),
            Selection::Row(_) => None,
            Selection::Tile { row, col } if !self.listing => self
                .strips()
                .get(row)
                .and_then(|(_, items)| items.get(col).cloned()),
            Selection::Tile { .. } => None,
        }
    }

    /// The footer: there as soon as something is selected, or a question is asked.
    pub fn footer(&self) -> Option<Footer> {
        if self.confirming.is_some() {
            return Some(Footer {
                navigate: None,
                enter: "Confirm",
                escape: "Cancel",
            });
        }
        let item = self.selected()?;
        let (navigate, escape) = match self.selection {
            Selection::Tile { .. } => (Navigate::Grid, "Close"),
            _ => (Navigate::List, "Clear"),
        };
        Some(Footer {
            navigate: Some(navigate),
            enter: match item.kind {
                ItemKind::Application => "Open",
                ItemKind::Command => "Run",
            },
            escape: if self.query.is_empty() {
                "Close"
            } else {
                escape
            },
        })
    }

    /// A command asked for a confirmation: the question replaces the list.
    pub fn ask(&mut self, item: Item) {
        self.confirming = Some(item);
    }

    /// A key pressed in the field. `held`: the key repeats.
    pub fn press(&mut self, key: Key, held: bool) -> Outcome {
        if let Some(item) = self.confirming.clone() {
            return match key {
                Key::Enter if held => Outcome::Handled,
                Key::Enter => {
                    self.confirming = None;
                    Outcome::Confirm(item)
                }
                Key::Escape => {
                    self.confirming = None;
                    Outcome::Handled
                }
                // The question is the only thing to answer.
                Key::Up | Key::Down | Key::TogglePin => Outcome::Handled,
                Key::Left | Key::Right => Outcome::Ignored,
            };
        }
        match key {
            Key::Escape => {
                if self.query.is_empty() {
                    Outcome::Close
                } else {
                    Outcome::Clear
                }
            }
            Key::Enter => self.enter(held),
            Key::Down => self.vertical(true),
            Key::Up => self.vertical(false),
            Key::Left => self.horizontal(false),
            Key::Right => self.horizontal(true),
            Key::TogglePin => match self.selected() {
                Some(item) => {
                    let pinned = !item.favorite;
                    let refresh = matches!(self.selection, Selection::Tile { .. });
                    self.set_favorite(&item.id, pinned);
                    Outcome::Pin {
                        item: Item {
                            favorite: pinned,
                            ..item
                        },
                        pinned,
                        refresh,
                    }
                }
                None => Outcome::Ignored,
            },
        }
    }

    fn enter(&mut self, held: bool) -> Outcome {
        // A held key does not launch twice.
        if held {
            return Outcome::Handled;
        }
        if self.pending() {
            // The list on screen answers an older text: wait for the right one.
            self.deferred = true;
            return Outcome::Handled;
        }
        // Enter on an empty field, or on a search that found nothing, does nothing.
        match self.selected() {
            Some(item) => Outcome::Activate(item),
            None => Outcome::Handled,
        }
    }

    fn vertical(&mut self, down: bool) -> Outcome {
        if self.listing || self.searching() {
            let Selection::Row(row) = self.selection else {
                return Outcome::Ignored;
            };
            let last = self.results.len().saturating_sub(1);
            let next = if down {
                (row + 1).min(last)
            } else {
                row.saturating_sub(1)
            };
            self.selection = Selection::Row(next);
            self.ensure_visible();
            return Outcome::Handled;
        }
        let strips = self.strips();
        let width = |row: usize| strips.get(row).map_or(0, |(_, items)| items.len());
        match (self.selection, down) {
            (Selection::None, true) if !strips.is_empty() => {
                self.selection = Selection::Tile { row: 0, col: 0 };
                Outcome::Handled
            }
            (Selection::Tile { row, col }, true) if row + 1 < strips.len() => {
                self.selection = Selection::Tile {
                    row: row + 1,
                    col: col.min(width(row + 1) - 1),
                };
                Outcome::Handled
            }
            // The last row: the arrow stays where it is, and does not move the caret either.
            (Selection::Tile { .. }, true) => Outcome::Handled,
            (Selection::Tile { row: 0, .. }, false) => {
                self.selection = Selection::None;
                Outcome::Handled
            }
            (Selection::Tile { row, col }, false) => {
                self.selection = Selection::Tile {
                    row: row - 1,
                    col: col.min(width(row - 1) - 1),
                };
                Outcome::Handled
            }
            // Up from the field recalls nothing.
            _ => Outcome::Ignored,
        }
    }

    fn horizontal(&mut self, forward: bool) -> Outcome {
        let Selection::Tile { row, col } = self.selection else {
            return Outcome::Ignored;
        };
        if self.listing {
            return Outcome::Ignored;
        }
        let strips = self.strips();
        let Some((_, items)) = strips.get(row) else {
            return Outcome::Ignored;
        };
        let col = if forward {
            (col + 1).min(items.len() - 1)
        } else {
            col.saturating_sub(1)
        };
        self.selection = Selection::Tile { row, col };
        Outcome::Handled
    }

    /// The pointer chose a result.
    pub fn select_row(&mut self, row: usize) {
        if self.listing && row < self.results.len() {
            self.selection = Selection::Row(row);
            self.ensure_visible();
        }
    }

    /// The pointer chose a tile.
    pub fn select_tile(&mut self, row: usize, col: usize) {
        if !self.listing
            && self
                .strips()
                .get(row)
                .is_some_and(|(_, items)| col < items.len())
        {
            self.selection = Selection::Tile { row, col };
        }
    }

    /// Records the new state of a pin on the entry `id`, wherever it is listed.
    pub fn set_favorite(&mut self, id: &str, pinned: bool) {
        let rows = self
            .results
            .iter_mut()
            .chain(&mut self.home.recent)
            .chain(&mut self.home.favorites);
        for item in rows.filter(|item| item.id == id) {
            item.favorite = pinned;
        }
    }

    // --- The window on the results -----------------------------------------------------------

    /// The results that are visible.
    pub fn visible(&self) -> Range<usize> {
        if !self.listing {
            return 0..0;
        }
        let end = (self.top + VISIBLE_ROWS).min(self.results.len());
        self.top.min(end)..end
    }

    fn ensure_visible(&mut self) {
        let Selection::Row(row) = self.selection else {
            return;
        };
        if row < self.top {
            self.top = row;
        } else if row >= self.top + VISIBLE_ROWS {
            self.top = row + 1 - VISIBLE_ROWS;
        }
    }

    /// The wheel scrolled by `rows` (positive: toward the end). The selection stays where it is.
    pub fn scroll(&mut self, rows: isize) {
        let furthest = self.results.len().saturating_sub(VISIBLE_ROWS);
        self.top = self.top.saturating_add_signed(rows).min(furthest);
    }

    // --- Icons -------------------------------------------------------------------------------

    /// The applications that are on screen, whose icon the core is asked for.
    pub fn visible_applications(&self) -> Vec<String> {
        let shown: Vec<&Item> = if self.listing {
            self.results[self.visible()].iter().collect()
        } else {
            self.home
                .recent
                .iter()
                .chain(&self.home.favorites)
                .collect()
        };
        shown
            .into_iter()
            .filter(|item| item.kind == ItemKind::Application)
            .map(|item| item.id.clone())
            .collect()
    }
}

/// The requests for icons still to make for the `wanted` ids: those never asked for before, in
/// requests of at most [`MAX_ICON_REQUEST`]. They are recorded as asked.
pub fn icon_requests(wanted: &[String], asked: &mut HashSet<String>) -> Vec<Vec<String>> {
    let fresh: Vec<String> = wanted
        .iter()
        .filter(|id| asked.insert((*id).clone()))
        .cloned()
        .collect();
    fresh
        .chunks(MAX_ICON_REQUEST)
        .map(<[String]>::to_vec)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(n: usize, kind: ItemKind) -> Item {
        Item {
            id: format!("1.{n}"),
            label: format!("Item {n}"),
            kind,
            icon: None,
            confirm: false,
            favorite: false,
        }
    }

    fn app(n: usize) -> Item {
        item(n, ItemKind::Application)
    }

    fn home(recent: usize, favorites: usize) -> Home {
        Home {
            recent: (0..recent).map(app).collect(),
            favorites: (100..100 + favorites).map(app).collect(),
        }
    }

    /// A model showing the empty state.
    fn at_home(recent: usize, favorites: usize) -> Model {
        let mut model = Model::new();
        let token = model.begin_home();
        assert!(model.accept_home(token, home(recent, favorites)));
        model
    }

    /// A model with `count` results for `text`.
    fn found(text: &str, count: usize) -> Model {
        let mut model = at_home(3, 2);
        let Typed::Query { seq, .. } = model.typed(text) else {
            panic!("a query");
        };
        let answer = model.accept_query(QueryResult {
            seq,
            results: (0..count).map(app).collect(),
            superseded: false,
        });
        assert_eq!(answer, Answer::Shown);
        model
    }

    fn press(model: &mut Model, key: Key) -> Outcome {
        model.press(key, false)
    }

    #[test]
    fn keys_are_parsed_and_shortcuts_are_not_for_the_launcher() {
        let plain = gpui::Modifiers::default();
        let control = gpui::Modifiers {
            control: true,
            ..Default::default()
        };
        let alt = gpui::Modifiers {
            alt: true,
            ..Default::default()
        };
        assert_eq!(Key::parse("down", &plain), Some(Key::Down));
        assert_eq!(Key::parse("escape", &plain), Some(Key::Escape));
        assert_eq!(Key::parse("enter", &plain), Some(Key::Enter));
        assert_eq!(Key::parse("a", &plain), None);
        assert_eq!(Key::parse("tab", &plain), None);
        assert_eq!(Key::parse("d", &control), Some(Key::TogglePin));
        assert_eq!(Key::parse("down", &control), None);
        assert_eq!(Key::parse("enter", &alt), None);
    }

    #[test]
    fn nothing_is_selected_at_first_and_enter_on_an_empty_field_does_nothing() {
        let mut model = at_home(5, 5);
        assert_eq!(model.selection(), Selection::None);
        assert_eq!(model.body(), Body::Tiles);
        assert_eq!(model.footer(), None);
        // Enter is used up with no effect, and up recalls nothing: the key goes on.
        assert_eq!(press(&mut model, Key::Enter), Outcome::Handled);
        assert_eq!(press(&mut model, Key::Up), Outcome::Ignored);
        assert_eq!(model.selection(), Selection::None);
    }

    #[test]
    fn the_arrows_walk_the_tiles_without_wrapping_and_up_comes_back_to_the_field() {
        let mut model = at_home(5, 3);
        press(&mut model, Key::Down);
        assert_eq!(model.selection(), Selection::Tile { row: 0, col: 0 });
        press(&mut model, Key::Right);
        press(&mut model, Key::Right);
        assert_eq!(model.selection(), Selection::Tile { row: 0, col: 2 });
        // Left and right stop at the ends of the row.
        press(&mut model, Key::Left);
        press(&mut model, Key::Left);
        press(&mut model, Key::Left);
        assert_eq!(model.selection(), Selection::Tile { row: 0, col: 0 });
        for _ in 0..9 {
            press(&mut model, Key::Right);
        }
        assert_eq!(model.selection(), Selection::Tile { row: 0, col: 4 });
        // Down goes to Favorites, which holds three: the column is cut short.
        press(&mut model, Key::Down);
        assert_eq!(model.selection(), Selection::Tile { row: 1, col: 2 });
        // The last row: down stays, and the caret does not move.
        assert_eq!(press(&mut model, Key::Down), Outcome::Handled);
        assert_eq!(model.selection(), Selection::Tile { row: 1, col: 2 });
        press(&mut model, Key::Up);
        assert_eq!(model.selection(), Selection::Tile { row: 0, col: 2 });
        press(&mut model, Key::Up);
        assert_eq!(model.selection(), Selection::None);
        // Left and right belong to the caret again.
        assert_eq!(press(&mut model, Key::Left), Outcome::Ignored);
    }

    #[test]
    fn a_row_with_nothing_in_it_is_not_shown_and_not_walked() {
        let mut model = at_home(0, 2);
        assert_eq!(model.strips().len(), 1);
        press(&mut model, Key::Down);
        // The only row shown is Favorites, which is the row 0 of the selection.
        assert_eq!(model.selection(), Selection::Tile { row: 0, col: 0 });
        assert_eq!(model.selected().unwrap().id, "1.100");
        assert_eq!(press(&mut model, Key::Down), Outcome::Handled);
        assert_eq!(model.selection(), Selection::Tile { row: 0, col: 0 });
        // No row at all: the field alone, and the arrows are the caret's.
        let mut model = at_home(0, 0);
        assert_eq!(model.body(), Body::Nothing);
        assert_eq!(press(&mut model, Key::Down), Outcome::Ignored);
    }

    #[test]
    fn enter_launches_the_selected_tile_and_the_footer_follows_the_selection() {
        let mut model = at_home(5, 5);
        press(&mut model, Key::Down);
        let footer = model.footer().expect("a footer with a selection");
        assert_eq!(
            footer,
            Footer {
                navigate: Some(Navigate::Grid),
                enter: "Open",
                escape: "Close"
            }
        );
        assert_eq!(press(&mut model, Key::Enter), Outcome::Activate(app(0)));
        // A held Enter launches nothing more.
        assert_eq!(model.press(Key::Enter, true), Outcome::Handled);
    }

    #[test]
    fn a_command_runs_and_an_application_opens() {
        let mut model = at_home(0, 0);
        let token = model.begin_home();
        model.accept_home(
            token,
            Home {
                recent: vec![item(1, ItemKind::Command)],
                favorites: Vec::new(),
            },
        );
        press(&mut model, Key::Down);
        assert_eq!(model.footer().unwrap().enter, "Run");
    }

    #[test]
    fn the_first_keystroke_asks_and_the_first_result_is_selected_when_the_answer_comes() {
        let mut model = at_home(5, 5);
        press(&mut model, Key::Down);
        let Typed::Query { seq, text } = model.typed("te") else {
            panic!("a query");
        };
        assert_eq!(text, "te");
        // The tile selection does not outlive the keystroke; the tiles stay until the answer.
        assert_eq!(model.selection(), Selection::None);
        assert_eq!(model.body(), Body::Tiles);
        assert!(model.pending());
        let answer = model.accept_query(QueryResult {
            seq,
            results: (0..4).map(app).collect(),
            superseded: false,
        });
        assert_eq!(answer, Answer::Shown);
        assert_eq!(model.body(), Body::List);
        assert_eq!(model.selection(), Selection::Row(0));
        assert!(!model.pending());
        assert_eq!(
            model.footer(),
            Some(Footer {
                navigate: Some(Navigate::List),
                enter: "Open",
                escape: "Clear"
            })
        );
    }

    #[test]
    fn only_the_answer_of_the_last_query_counts() {
        let mut model = at_home(1, 1);
        let Typed::Query { seq: first, .. } = model.typed("f") else {
            panic!("a query");
        };
        let Typed::Query { seq: second, .. } = model.typed("fi") else {
            panic!("a query");
        };
        assert!(second > first);
        let late = QueryResult {
            seq: first,
            results: vec![app(7)],
            superseded: false,
        };
        assert_eq!(model.accept_query(late), Answer::Ignored);
        assert!(model.results().is_empty() && model.pending());
        // The core gave up on the second: it says so, and the host keeps waiting.
        let given_up = QueryResult {
            seq: second,
            results: Vec::new(),
            superseded: true,
        };
        assert_eq!(model.accept_query(given_up), Answer::Ignored);
        assert!(model.pending());
        let right = QueryResult {
            seq: second,
            results: vec![app(1), app(2)],
            superseded: false,
        };
        assert_eq!(model.accept_query(right), Answer::Shown);
        assert_eq!(model.results().len(), 2);
        // An answer of the past never replaces the right one.
        let stale = QueryResult {
            seq: first,
            results: vec![app(9)],
            superseded: false,
        };
        assert_eq!(model.accept_query(stale), Answer::Ignored);
        assert_eq!(model.results().len(), 2);
    }

    #[test]
    fn an_answer_that_comes_after_the_field_was_emptied_is_dropped() {
        let mut model = at_home(2, 0);
        let Typed::Query { seq, .. } = model.typed("a") else {
            panic!("a query");
        };
        assert!(matches!(model.typed(""), Typed::Home { .. }));
        let answer = QueryResult {
            seq,
            results: vec![app(1)],
            superseded: false,
        };
        assert_eq!(model.accept_query(answer), Answer::Ignored);
        assert_eq!(model.body(), Body::Tiles);
        // A text of spaces is an empty field.
        assert!(matches!(model.typed("  "), Typed::Home { .. }));
        assert_eq!(model.body(), Body::Tiles);
    }

    #[test]
    fn the_empty_state_is_asked_again_and_only_the_last_answer_is_taken() {
        let mut model = at_home(2, 2);
        model.typed("a");
        let Typed::Home { token } = model.typed("") else {
            panic!("the empty state");
        };
        let Typed::Home { .. } = model.typed(" ") else {
            panic!("the empty state");
        };
        // The answer to the first request of the empty state is stale.
        assert!(!model.accept_home(token, home(1, 1)));
        let fresh = model.begin_home();
        // While some text is typed, the empty state does not come back under it.
        model.typed("b");
        assert!(!model.accept_home(fresh, home(1, 1)));
    }

    #[test]
    fn the_arrows_move_through_the_results_without_wrapping_and_scroll_after_six() {
        let mut model = found("a", 10);
        assert_eq!(model.visible(), 0..6);
        press(&mut model, Key::Up);
        assert_eq!(model.selection(), Selection::Row(0));
        for _ in 0..5 {
            press(&mut model, Key::Down);
        }
        assert_eq!(model.selection(), Selection::Row(5));
        assert_eq!(model.visible(), 0..6);
        press(&mut model, Key::Down);
        assert_eq!(model.selection(), Selection::Row(6));
        assert_eq!(model.visible(), 1..7);
        for _ in 0..20 {
            press(&mut model, Key::Down);
        }
        assert_eq!(model.selection(), Selection::Row(9));
        assert_eq!(model.visible(), 4..10);
        for _ in 0..20 {
            press(&mut model, Key::Up);
        }
        assert_eq!(model.selection(), Selection::Row(0));
        assert_eq!(model.visible(), 0..6);
        // Left and right move the caret in the field.
        assert_eq!(press(&mut model, Key::Left), Outcome::Ignored);
    }

    #[test]
    fn the_wheel_scrolls_the_window_and_not_the_selection() {
        let mut model = found("a", 10);
        model.scroll(3);
        assert_eq!(model.visible(), 3..9);
        assert_eq!(model.selection(), Selection::Row(0));
        model.scroll(9);
        assert_eq!(model.visible(), 4..10);
        model.scroll(-20);
        assert_eq!(model.visible(), 0..6);
        // Fewer results than the window: nothing to scroll.
        let mut few = found("a", 3);
        few.scroll(2);
        assert_eq!(few.visible(), 0..3);
    }

    #[test]
    fn a_click_selects_without_moving_the_window_more_than_needed() {
        let mut model = found("a", 10);
        model.select_row(4);
        assert_eq!(model.selection(), Selection::Row(4));
        assert_eq!(model.visible(), 0..6);
        model.select_row(99);
        assert_eq!(model.selection(), Selection::Row(4));
        let mut tiles = at_home(3, 3);
        tiles.select_tile(1, 2);
        assert_eq!(tiles.selection(), Selection::Tile { row: 1, col: 2 });
        tiles.select_tile(1, 3);
        assert_eq!(tiles.selection(), Selection::Tile { row: 1, col: 2 });
    }

    #[test]
    fn enter_activates_the_selected_result() {
        let mut model = found("a", 3);
        press(&mut model, Key::Down);
        assert_eq!(press(&mut model, Key::Enter), Outcome::Activate(app(1)));
    }

    #[test]
    fn no_results_shows_no_footer_and_enter_does_nothing() {
        let mut model = found("zq", 0);
        assert_eq!(model.body(), Body::NoResults);
        assert_eq!(model.footer(), None);
        assert_eq!(press(&mut model, Key::Enter), Outcome::Handled);
        assert_eq!(press(&mut model, Key::Down), Outcome::Ignored);
        // Escape still clears, then closes.
        assert_eq!(press(&mut model, Key::Escape), Outcome::Clear);
    }

    #[test]
    fn escape_clears_the_field_first_then_closes() {
        let mut model = found("te", 3);
        assert_eq!(press(&mut model, Key::Escape), Outcome::Clear);
        assert!(matches!(model.typed(""), Typed::Home { .. }));
        assert_eq!(press(&mut model, Key::Escape), Outcome::Close);
        // A selected tile does not change it: Escape closes.
        press(&mut model, Key::Down);
        assert_eq!(press(&mut model, Key::Escape), Outcome::Close);
    }

    #[test]
    fn enter_before_the_answer_waits_for_it_and_launches_its_first_result() {
        let mut model = found("f", 3);
        let Typed::Query { seq, .. } = model.typed("fi") else {
            panic!("a query");
        };
        // The list on screen answers "f": Enter does not launch from it.
        assert_eq!(press(&mut model, Key::Enter), Outcome::Handled);
        let answer = QueryResult {
            seq,
            results: vec![app(40), app(41)],
            superseded: false,
        };
        assert_eq!(model.accept_query(answer), Answer::Activate(app(40)));
        // Once.
        let seq = match model.typed("fir") {
            Typed::Query { seq, .. } => seq,
            other => panic!("a query, not {other:?}"),
        };
        let answer = QueryResult {
            seq,
            results: vec![app(50)],
            superseded: false,
        };
        assert_eq!(model.accept_query(answer), Answer::Shown);
    }

    #[test]
    fn typing_after_enter_cancels_the_wait() {
        let mut model = found("f", 3);
        model.typed("fi");
        press(&mut model, Key::Enter);
        let Typed::Query { seq, .. } = model.typed("fir") else {
            panic!("a query");
        };
        let answer = QueryResult {
            seq,
            results: vec![app(1)],
            superseded: false,
        };
        assert_eq!(model.accept_query(answer), Answer::Shown);
    }

    fn asking(label_kind: ItemKind) -> Model {
        let mut model = found("lo", 2);
        let mut command = item(9, label_kind);
        command.confirm = true;
        model.ask(command);
        model
    }

    #[test]
    fn a_confirmation_is_answered_by_enter_and_cancelled_by_escape() {
        let mut model = asking(ItemKind::Command);
        assert_eq!(model.body(), Body::Confirm);
        assert_eq!(
            model.footer(),
            Some(Footer {
                navigate: None,
                enter: "Confirm",
                escape: "Cancel"
            })
        );
        // Escape answers no, and the list is back with its selection.
        assert_eq!(press(&mut model, Key::Escape), Outcome::Handled);
        assert_eq!(model.body(), Body::List);
        assert_eq!(model.selection(), Selection::Row(0));
        let mut model = asking(ItemKind::Command);
        assert_eq!(model.press(Key::Enter, true), Outcome::Handled);
        assert_eq!(model.body(), Body::Confirm);
        let confirmed = press(&mut model, Key::Enter);
        assert!(matches!(confirmed, Outcome::Confirm(ref item) if item.id == "1.9"));
        assert_eq!(model.body(), Body::List);
    }

    #[test]
    fn nothing_else_moves_while_a_question_is_asked() {
        let mut model = asking(ItemKind::Command);
        assert_eq!(press(&mut model, Key::Down), Outcome::Handled);
        assert_eq!(press(&mut model, Key::TogglePin), Outcome::Handled);
        assert_eq!(model.selection(), Selection::Row(0));
        // Typing drops the question.
        model.typed("lock");
        assert_eq!(model.body(), Body::List);
    }

    #[test]
    fn pinning_flips_the_entry_where_it_is_listed() {
        let mut model = found("a", 3);
        press(&mut model, Key::Down);
        let outcome = press(&mut model, Key::TogglePin);
        match outcome {
            Outcome::Pin {
                item,
                pinned,
                refresh,
            } => {
                assert_eq!(item.id, "1.1");
                assert!(pinned && item.favorite && !refresh);
            }
            other => panic!("a pin, not {other:?}"),
        }
        assert!(model.results()[1].favorite);
        // Again: unpinned.
        let Outcome::Pin { pinned, .. } = press(&mut model, Key::TogglePin) else {
            panic!("a pin");
        };
        assert!(!pinned);
        assert!(!model.results()[1].favorite);
    }

    #[test]
    fn pinning_a_tile_asks_for_the_rows_again() {
        let mut model = at_home(2, 2);
        // Nothing selected: Ctrl+D is not ours.
        assert_eq!(press(&mut model, Key::TogglePin), Outcome::Ignored);
        press(&mut model, Key::Down);
        let Outcome::Pin { refresh, .. } = press(&mut model, Key::TogglePin) else {
            panic!("a pin");
        };
        assert!(refresh);
    }

    #[test]
    fn a_new_empty_state_keeps_the_selection_near_where_it_was() {
        let mut model = at_home(3, 3);
        press(&mut model, Key::Down);
        press(&mut model, Key::Down);
        press(&mut model, Key::Right);
        press(&mut model, Key::Right);
        assert_eq!(model.selection(), Selection::Tile { row: 1, col: 2 });
        // Favorites lost an entry and Recent all of them: the single row left holds two.
        let token = model.begin_home();
        model.accept_home(token, home(0, 2));
        assert_eq!(model.selection(), Selection::Tile { row: 0, col: 1 });
        let token = model.begin_home();
        model.accept_home(token, home(0, 0));
        assert_eq!(model.selection(), Selection::None);
    }

    #[test]
    fn only_the_applications_on_screen_ask_for_an_icon() {
        let mut model = Model::new();
        let token = model.begin_home();
        model.accept_home(
            token,
            Home {
                recent: vec![app(1), item(2, ItemKind::Command), app(3)],
                favorites: vec![app(4)],
            },
        );
        assert_eq!(model.visible_applications(), ["1.1", "1.3", "1.4"]);
        let mut model = found("a", 10);
        assert_eq!(model.visible_applications().len(), 6);
        model.scroll(4);
        assert_eq!(
            model.visible_applications(),
            ["1.4", "1.5", "1.6", "1.7", "1.8", "1.9"]
        );
    }

    #[test]
    fn icons_are_asked_for_once_and_in_requests_the_core_accepts() {
        let wanted: Vec<String> = (0..70).map(|n| format!("2.{n}")).collect();
        let mut asked = HashSet::new();
        let requests = icon_requests(&wanted, &mut asked);
        assert_eq!(
            requests.iter().map(Vec::len).collect::<Vec<_>>(),
            [32, 32, 6]
        );
        assert!(requests.iter().all(|ids| ids.len() <= MAX_ICON_REQUEST));
        // Asked for already: nothing more, until a new id shows up.
        assert!(icon_requests(&wanted, &mut asked).is_empty());
        let mut more = wanted.clone();
        more.push("2.70".into());
        assert_eq!(icon_requests(&more, &mut asked), [vec!["2.70".to_owned()]]);
        // The same id twice in one request is asked once.
        let mut asked = HashSet::new();
        let twice = vec!["3.1".to_owned(), "3.1".to_owned()];
        assert_eq!(icon_requests(&twice, &mut asked), [vec!["3.1".to_owned()]]);
    }
}
