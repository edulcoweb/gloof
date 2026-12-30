//! The icon modal, module purpose: the icon of one
//! module, chosen among the pack of Foundations, a pack of its own, or any icon of any pack.
//!
//! ```text
//! ┌────────────────────────────┬──────────────────────┐
//! │ Icons for Network          │ On the bar           │
//! │ [ Find an icon by name…  ] │ [disk][NET][vol]     │
//! │ [All|gloof|Lucide|Fluent…] │ Wi-Fi · Phosphor     │
//! │ ✓ Foundations     Lucide   │ In every state       │
//! │ Suggested for Network      │ [▣][▣][▣][▣][▣]      │
//! │   ▣▣▣ Lucide               │ One icon for every   │
//! │ [▣][▣][▣][▣][▣][▣]  …      │ state: …             │
//! ├────────────────────────────┴──────────────────────┤
//! │ [▣|▣]  Every Network · Icons        [ OK ][Cancel] │
//! └───────────────────────────────────────────────────┘
//! ```
//!
//! Three purposes share the view. The **module** purpose above, which also serves the System
//! menu's button and Start (the application builds their rows and their right column). The
//! **action** purpose, for one action of a menu: the title carries a [`ModuleIconModal::subtitle`]
//! (`in the System menu`), the list has no pack rows, and the right column is the menu itself
//! ([`ModuleRight::menu`]) with the edited action raised, in place of the module on the bar
//! ([`ModuleRight::chips`]). What differs is data (the titles of the column, the glyph rows under
//! the choice), never another component.
//!
//! The modal is a view: the application hands it the rows, the lines of the list (titles, pack rows,
//! lines of icon cells), the right column and the footer, already drawn in the colors it wants, and
//! hears of the gestures through its handlers. The cells are drawn on the fly by `cell_art` for the
//! lines that are on screen (GPUI's `uniform_list`): 6,700 icons cost nothing at rest.
//!
//! # Keyboard
//!
//! Tab goes from the search to the filter, to the list (one stop), to `OK` and `Cancel`. In the list
//! the arrows walk the cells in two dimensions: left and right in order, up and down to the nearest
//! cell of the line above or below. Up from the first line returns to the search; Down from the
//! search goes to the chosen item. Space chooses (the desktop previews it), Enter chooses and
//! confirms, Escape cancels. The items of the list are not Tab stops of their own: the list is one
//! element that holds the focus and draws it on the active item, so no key of an item can be
//! clicked by GPUI's key-up.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Corner, ElementId, Entity, FocusHandle, Focusable, FontWeight,
    IntoElement, ParentElement, Pixels, RenderOnce, ScrollStrategy, SharedString,
    UniformListScrollHandle, Window, anchored, deferred, div, point, prelude::*, px, uniform_list,
};

use crate::button::Button;
use crate::choice_cards::Choice;
use crate::ellipsis::Ellipsis;
use crate::focus::{Cancel, FocusNext, FocusPrev};
use crate::icon_modal::{IconArt, ModalRow, StateCell};
use crate::icons::{Icon, icon};
use crate::interaction::Axis;
use crate::interaction::{is_key, key};
use crate::roving;
use crate::text_input::TextInput;
use crate::tokens::{Tokens, tokens};

/// A line of the list under the pinned row.
#[derive(Clone, Debug, PartialEq)]
pub enum ModalLine {
    /// A group title, with the count of what it holds.
    Title { text: String, count: Option<String> },
    /// A chooseable row: a pack with its states.
    Row(ModalRow),
    /// Up to [`CELLS_PER_LINE`] icon cells, by id (`icon:lucide:wifi`).
    Cells(Vec<String>),
}

/// How many icon cells a line holds.
pub const CELLS_PER_LINE: usize = 6;

/// One thing the arrows can land on: the pinned row, a pack row or an icon cell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GridItem {
    pub id: String,
    /// The line it is on; `None` for the pinned row, above the list.
    pub line: Option<usize>,
    pub col: usize,
    /// A cell of a line of cells (narrow), not a row of the width of the list.
    pub cell: bool,
}

/// The items of the list in the order of the keyboard: the pinned row, then each line's.
pub fn grid_items(pinned: &ModalRow, lines: &[ModalLine]) -> Vec<GridItem> {
    let mut items = vec![GridItem {
        id: pinned.id.clone(),
        line: None,
        col: 0,
        cell: false,
    }];
    for (line, entry) in lines.iter().enumerate() {
        match entry {
            ModalLine::Title { .. } => {}
            ModalLine::Row(row) => items.push(GridItem {
                id: row.id.clone(),
                line: Some(line),
                col: 0,
                cell: false,
            }),
            ModalLine::Cells(ids) => {
                items.extend(ids.iter().enumerate().map(|(col, id)| GridItem {
                    id: id.clone(),
                    line: Some(line),
                    col,
                    cell: true,
                }))
            }
        }
    }
    items
}

/// Where a key sends the focus of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    /// To this item.
    To(usize),
    /// Up from the first line: back to the search.
    Search,
    /// The key moves nothing.
    Stay,
}

/// Horizontal position of an item in its line, 0 to 1: what Up and Down keep.
fn center(item: &GridItem) -> f32 {
    if item.cell {
        (item.col as f32 + 0.5) / CELLS_PER_LINE as f32
    } else {
        0.5
    }
}

fn line_rank(item: &GridItem) -> isize {
    item.line.map_or(-1, |line| line as isize)
}

/// What an arrow does from `from`: left and right walk the items in order, Home and End go to the
/// ends, up and down go to the nearest item of the line above or below.
pub fn navigate(items: &[GridItem], from: usize, pressed: &str) -> Move {
    let Some(current) = items.get(from) else {
        return Move::Stay;
    };
    match pressed {
        key::LEFT => Move::To(from.saturating_sub(1)),
        key::RIGHT => Move::To((from + 1).min(items.len() - 1)),
        key::HOME => Move::To(0),
        key::END => Move::To(items.len() - 1),
        key::UP | key::DOWN => {
            let down = pressed == key::DOWN;
            let here = line_rank(current);
            let target = items
                .iter()
                .map(line_rank)
                .filter(|rank| if down { *rank > here } else { *rank < here })
                .reduce(|a, b| if down { a.min(b) } else { a.max(b) });
            let Some(target) = target else {
                return if down { Move::Stay } else { Move::Search };
            };
            let x = center(current);
            items
                .iter()
                .enumerate()
                .filter(|(_, item)| line_rank(item) == target)
                .min_by(|(_, a), (_, b)| {
                    (center(a) - x)
                        .abs()
                        .partial_cmp(&(center(b) - x).abs())
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .map_or(Move::Stay, |(index, _)| Move::To(index))
        }
        _ => Move::Stay,
    }
}

/// A module on the bar or in the Dock, between its neighbours.
#[derive(Clone, Debug, PartialEq)]
pub struct ChipArt {
    pub art: IconArt,
    /// The module being edited; its neighbours are muted.
    pub focus: bool,
}

/// What the item shown is: its name, where it comes from, its tags.
#[derive(Clone, Debug, PartialEq)]
pub struct Who {
    pub name: String,
    pub source: String,
    pub detail: String,
}

/// A line of the menu an action's modal shows: the action's glyph and name.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuItem {
    pub art: IconArt,
    pub label: String,
    /// The action being edited; the others are as they are.
    pub focus: bool,
}

/// The right column: the module's chip in context and the icon in each state.
#[derive(Clone, Debug, PartialEq)]
pub struct ModuleRight {
    /// The title of the column: `On the bar`, `In the Dock`, or `In the menu` for an action.
    pub title: String,
    /// The module is shown where it is placed: in a Dock, on its tile, rather than on the bar.
    pub dock: bool,
    /// The module on the bar (or in the Dock) between its neighbours; none for an action, which is in
    /// a menu.
    pub chips: Vec<ChipArt>,
    /// The actions of a menu, as a list with the edited one raised; empty for a module.
    pub menu: Vec<MenuItem>,
    pub who: Who,
    /// What the glyphs under [`ModuleRight::states`] are: `In every state`, or `In the menu`.
    pub states_title: String,
    /// The title and the states, drawn as a row of glyphs; `None` for a module with one.
    pub states: Option<Vec<StateCell>>,
    /// Said under the states: a free icon replaces them all.
    pub says: Option<String>,
    /// A state drawn by gloof, circled in dots.
    pub legend: Option<String>,
}

/// The footer: the name and the value, and whether the value is a sentence (the price of leaving
/// Foundations) rather than a value in mono. No before and now: the right column shows the result.
#[derive(Clone, Debug, PartialEq)]
pub struct ModuleFooter {
    pub name: String,
    pub value: String,
    pub sentence: bool,
}

type PickHandler = Rc<dyn Fn(&str, &mut Window, &mut App)>;
type HoverHandler = Rc<dyn Fn(&str, bool, &mut Window, &mut App)>;
type DoneHandler = Rc<dyn Fn(&mut Window, &mut App)>;
type CellArt = Rc<dyn Fn(&str) -> Option<IconArt>>;

/// What the list keeps from one frame to the next.
struct ListState {
    panel: FocusHandle,
    end: FocusHandle,
    /// The list: one Tab stop for the pinned row and every line.
    list: FocusHandle,
    scroll: UniformListScrollHandle,
    /// The item the arrows are on (an index of [`grid_items`]).
    active: Cell<Option<usize>>,
    entered: Cell<bool>,
}

/// The modal: veil, panel, trapped focus.
#[derive(IntoElement)]
pub struct ModuleIconModal {
    id: ElementId,
    title: String,
    subtitle: Option<String>,
    search: Entity<TextInput>,
    filters: Vec<Choice>,
    filter: String,
    pinned: ModalRow,
    lines: Rc<Vec<ModalLine>>,
    empty: Option<String>,
    selected: String,
    right: ModuleRight,
    footer: ModuleFooter,
    cell_art: CellArt,
    on_pick: Option<PickHandler>,
    on_hover: Option<HoverHandler>,
    on_filter: Option<PickHandler>,
    on_clear: Option<DoneHandler>,
    on_ok: Option<DoneHandler>,
    on_cancel: Option<DoneHandler>,
    trigger: Option<Bounds<Pixels>>,
}

const WIDTH: f32 = 476.;
const LIST_WIDTH: f32 = 244.;
const BODY_HEIGHT: f32 = 336.;
const ROW_HEIGHT: f32 = 28.;
/// The height of every line of the list: GPUI's uniform list wants one.
const LINE_HEIGHT: f32 = 30.;
const CELL: f32 = 30.;
const CELL_GLYPH: f32 = 16.;
const ROW_GLYPH: f32 = 12.;
const STATE_GLYPH: f32 = 15.;
/// A tile of the Dock in the right column, and the space between two.
const DOCK_TILE: f32 = 28.;
const DOCK_TILE_GAP: f32 = 4.;
const FOOTER_HEIGHT: f32 = 1. + 10. + 28. + 10.;
const GAP: f32 = 4.;

impl ModuleIconModal {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: impl Into<ElementId>,
        title: impl Into<String>,
        search: Entity<TextInput>,
        pinned: ModalRow,
        lines: Rc<Vec<ModalLine>>,
        selected: impl Into<String>,
        right: ModuleRight,
        footer: ModuleFooter,
        cell_art: impl Fn(&str) -> Option<IconArt> + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            subtitle: None,
            search,
            filters: Vec::new(),
            filter: String::new(),
            pinned,
            lines,
            empty: None,
            selected: selected.into(),
            right,
            footer,
            cell_art: Rc::new(cell_art),
            on_pick: None,
            on_hover: None,
            on_filter: None,
            on_clear: None,
            on_ok: None,
            on_cancel: None,
            trigger: None,
        }
    }

    /// A word after the title, small: `in the System menu` for an action.
    pub fn subtitle(mut self, subtitle: Option<String>) -> Self {
        self.subtitle = subtitle;
        self
    }

    pub fn anchored_to(mut self, trigger: Bounds<Pixels>) -> Self {
        self.trigger = (trigger.size.width > px(0.)).then_some(trigger);
        self
    }

    /// The pack filter: `(id, label)` and the id chosen.
    pub fn filters(mut self, filters: Vec<(String, String)>, chosen: impl Into<String>) -> Self {
        self.filters = filters
            .into_iter()
            .map(|(id, label)| Choice::new(id, label))
            .collect();
        self.filter = chosen.into();
        self
    }

    /// What the list says when it holds nothing.
    pub fn empty(mut self, message: Option<String>) -> Self {
        self.empty = message;
        self
    }

    pub fn on_pick(mut self, handler: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_pick = Some(Rc::new(handler));
        self
    }

    /// The pointer enters (`true`) or leaves (`false`) the row or cell `id`; see `IconSession::hover`.
    pub fn on_hover(
        mut self,
        handler: impl Fn(&str, bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_hover = Some(Rc::new(handler));
        self
    }

    pub fn on_filter(mut self, handler: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_filter = Some(Rc::new(handler));
        self
    }

    pub fn on_clear(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_clear = Some(Rc::new(handler));
        self
    }

    pub fn on_ok(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_ok = Some(Rc::new(handler));
        self
    }

    pub fn on_cancel(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_cancel = Some(Rc::new(handler));
        self
    }
}

fn run(handler: &Option<DoneHandler>, window: &mut Window, cx: &mut App) {
    if let Some(handler) = handler {
        handler(window, cx);
    }
}

impl RenderOnce for ModuleIconModal {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let scale = window.scale_factor();
        let id = self.id.clone();
        let state =
            window.use_keyed_state::<ListState>((id.clone(), "state"), cx, |_, cx| ListState {
                panel: cx.focus_handle().tab_index(0).tab_stop(false),
                end: cx.focus_handle().tab_index(0).tab_stop(false),
                list: cx.focus_handle().tab_index(0).tab_stop(true),
                scroll: UniformListScrollHandle::new(),
                active: Cell::new(None),
                entered: Cell::new(false),
            });
        let (panel_focus, end_focus, list_focus, scroll) = {
            let s = state.read(cx);
            (
                s.panel.clone(),
                s.end.clone(),
                s.list.clone(),
                s.scroll.clone(),
            )
        };
        let items = Rc::new(grid_items(&self.pinned, &self.lines));
        let selected_at = items.iter().position(|item| item.id == self.selected);
        let first_time = !state.read(cx).entered.replace(true);
        if first_time {
            // First display: the arrows start on the chosen item, and the focus goes to the list.
            state.read(cx).active.set(selected_at.or(Some(0)));
            let target = list_focus.clone();
            window.on_next_frame(move |window, _| window.focus(&target));
        }
        let active = state.read(cx).active.get();
        let list_focused = list_focus.contains_focused(window, cx);
        let search_focus = self.search.read(cx).focus_handle(cx);
        let search_focused = search_focus.contains_focused(window, cx);

        let (pick, hover, filter_handler) = (
            self.on_pick.clone(),
            self.on_hover.clone(),
            self.on_filter.clone(),
        );
        let (ok, cancel, clear) = (
            self.on_ok.clone(),
            self.on_cancel.clone(),
            self.on_clear.clone(),
        );
        let selected = self.selected.clone();

        // ── The list: the pinned row, then the lines, under one focus ───────────────────────────
        let wiring = Wiring {
            state: state.clone(),
            list_focus: list_focus.clone(),
            pick: pick.clone(),
            hover: hover.clone(),
        };
        let pinned_row = item_row(
            (id.clone(), "pinned").into(),
            &self.pinned,
            selected == self.pinned.id,
            active == Some(0) && list_focused,
            0,
            &wiring,
            scale,
            &t,
        );
        let lines = self.lines.clone();
        let index_of: Rc<std::collections::HashMap<String, usize>> = Rc::new(
            items
                .iter()
                .enumerate()
                .map(|(index, item)| (item.id.clone(), index))
                .collect(),
        );
        let list_items = {
            let (t, wiring, selected, cell_art) = (
                t.clone(),
                wiring.clone(),
                selected.clone(),
                self.cell_art.clone(),
            );
            let state = state.clone();
            let index_of = index_of.clone();
            uniform_list(
                (id.clone(), "lines"),
                lines.len(),
                move |range, window, cx| {
                    let active = state.read(cx).active.get();
                    let focused = wiring.list_focus.contains_focused(window, cx);
                    range
                        .map(|line| match &lines[line] {
                            ModalLine::Title { text, count } => {
                                title_line(line, text, count.as_deref(), &t)
                            }
                            ModalLine::Row(row) => {
                                let at = index_of.get(&row.id).copied().unwrap_or_default();
                                item_row(
                                    ("module-icon-row", line).into(),
                                    row,
                                    selected == row.id,
                                    active == Some(at) && focused,
                                    at,
                                    &wiring,
                                    window.scale_factor(),
                                    &t,
                                )
                            }
                            ModalLine::Cells(ids) => cells_line(
                                line,
                                ids,
                                &selected,
                                active.filter(|_| focused),
                                &index_of,
                                &cell_art,
                                &wiring,
                                window.scale_factor(),
                                &t,
                            ),
                        })
                        .collect::<Vec<_>>()
                },
            )
            .track_scroll(scroll.clone())
            .flex_1()
            .min_h_0()
            .w_full()
        };
        let list_body = match &self.empty {
            Some(message) => {
                let clear = clear.clone();
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .py(px(10.))
                    .text_color(t.colors.text_muted)
                    .child(SharedString::from(message.clone()))
                    .child(
                        div().flex().child(
                            Button::new((id.clone(), "clear"), "Clear the search")
                                .small()
                                .on_click(move |window, cx| run(&clear, window, cx)),
                        ),
                    )
                    .into_any_element()
            }
            None => list_items.into_any_element(),
        };

        // Arrows, Space, Enter, Escape on the list.
        let (key_items, key_state, key_scroll) = (items.clone(), state.clone(), scroll.clone());
        let (key_pick, key_ok, key_cancel) = (pick.clone(), ok.clone(), cancel.clone());
        let key_search = search_focus.clone();
        let list_holder = div()
            .id((id.clone(), "list"))
            .track_focus(&list_focus)
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .on_key_down(move |event, window, cx| {
                let stroke = &event.keystroke;
                let current = key_state.read(cx).active.get().unwrap_or(0);
                if is_key(stroke, key::ESCAPE) {
                    run(&key_cancel, window, cx);
                } else if is_key(stroke, key::ENTER) {
                    if let (Some(pick), Some(item)) = (&key_pick, key_items.get(current)) {
                        pick(&item.id, window, cx);
                    }
                    run(&key_ok, window, cx);
                } else if is_key(stroke, key::SPACE) {
                    if let (Some(pick), Some(item)) = (&key_pick, key_items.get(current)) {
                        pick(&item.id, window, cx);
                    }
                } else {
                    let pressed = stroke.key.as_str();
                    match navigate(&key_items, current, pressed) {
                        Move::To(to) => {
                            key_state.read(cx).active.set(Some(to));
                            // The pinned row is above the list, which is not scrolled for it.
                            if let Some(line) = key_items.get(to).and_then(|item| item.line) {
                                ensure_visible(&key_scroll, line);
                            }
                            window.refresh();
                        }
                        Move::Search => window.focus(&key_search),
                        Move::Stay => return,
                    }
                }
                cx.stop_propagation();
            })
            .child(pinned_row)
            .child(list_body);

        let left = div()
            .flex_none()
            .w(px(LIST_WIDTH))
            .h_full()
            .flex()
            .flex_col()
            .gap(px(6.))
            .p(px(12.))
            .child(column_title(&self.title, self.subtitle.as_deref(), &t))
            .child({
                // Down from the search goes to the chosen item; Enter to the first result.
                let (down_state, down_focus) = (state.clone(), list_focus.clone());
                div()
                    .flex_none()
                    .h(px(28.))
                    .on_key_down(move |event, window, cx| {
                        if is_key(&event.keystroke, key::DOWN) {
                            down_state.read(cx).active.set(selected_at.or(Some(0)));
                            window.focus(&down_focus);
                            window.refresh();
                            cx.stop_propagation();
                        }
                    })
                    .child(self.search.clone())
            })
            .child(filter_row(
                &id,
                &self.filters,
                &self.filter,
                filter_handler,
                &t,
                window,
                cx,
            ))
            .child(list_holder);

        let right = right_column(&self.right, scale, &t);
        let footer = footer_row(&id, &self.footer, &ok, &cancel, &t);

        // ── The panel, trapped focus, Escape and Enter ──────────────────────────────────────────
        let (outside, escape) = (cancel.clone(), cancel.clone());
        let enter = ok.clone();
        let (next_start, prev_start, trap_end) =
            (panel_focus.clone(), panel_focus.clone(), end_focus.clone());
        let search_for_escape = search_focus.clone();
        let panel = div()
            .id((id.clone(), "panel"))
            .track_focus(&panel_focus)
            .occlude()
            .flex()
            .flex_col()
            .w(px(WIDTH))
            .max_w_full()
            .border_1()
            .border_color(t.colors.border)
            .rounded(px(t.radii.md))
            .bg(t.colors.overlay)
            .shadow(vec![t.shadows.overlay.clone()])
            .text_size(px(t.typography.small))
            .text_color(t.colors.text)
            .on_mouse_down_out(move |_, window, cx| run(&outside, window, cx))
            .on_action(move |_: &Cancel, window, cx| {
                // In the search, Escape clears it first: the application hears of it from the field.
                if !search_for_escape.contains_focused(window, cx) {
                    run(&escape, window, cx);
                }
                cx.stop_propagation();
            })
            .on_key_down(move |event, window, cx| {
                // Enter confirms, except in the search (where it chooses the first result) and
                // where someone has taken it: the list and the buttons.
                if is_key(&event.keystroke, key::ENTER) && !search_focused {
                    run(&enter, window, cx);
                    cx.stop_propagation();
                }
            })
            .on_action(move |_: &FocusNext, window, cx| {
                window.focus_next();
                if !next_start.contains_focused(window, cx) {
                    window.focus(&next_start);
                    window.focus_next();
                }
                cx.stop_propagation();
            })
            .on_action(move |_: &FocusPrev, window, cx| {
                window.focus_prev();
                if !prev_start.contains_focused(window, cx) {
                    window.focus(&trap_end);
                    window.focus_prev();
                }
                cx.stop_propagation();
            })
            .child(div().flex().h(px(BODY_HEIGHT)).child(left).child(right))
            .child(footer)
            .child(
                div()
                    .id((id.clone(), "end"))
                    .track_focus(&end_focus)
                    .size(px(0.)),
            );

        let veil = div()
            .id(id)
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(t.colors.scrim)
            .occlude();
        let veil = match self.trigger {
            Some(trigger) => {
                let height = BODY_HEIGHT + FOOTER_HEIGHT + 2.;
                let viewport = f32::from(window.viewport_size().height);
                let below = f32::from(trigger.bottom()) + GAP;
                let (corner, at) = if below + height + 8. <= viewport
                    || f32::from(trigger.top()) - GAP - 8. < height
                {
                    (
                        Corner::TopRight,
                        point(trigger.right(), trigger.bottom() + px(GAP)),
                    )
                } else {
                    (
                        Corner::BottomRight,
                        point(trigger.right(), trigger.top() - px(GAP)),
                    )
                };
                veil.child(
                    anchored()
                        .anchor(corner)
                        .position(at)
                        .snap_to_window_with_margin(px(8.))
                        .child(panel),
                )
            }
            None => veil
                .flex()
                .items_center()
                .justify_center()
                .p(px(t.spacing.xl))
                .child(panel),
        };
        deferred(veil)
    }
}

/// The pack filter: a radio group of small segments that fits the column. One Tab stop (the chosen
/// segment), left and right choose the neighbour, Enter and Space choose the focused one.
fn filter_row(
    id: &ElementId,
    filters: &[Choice],
    chosen: &str,
    handler: Option<PickHandler>,
    t: &Tokens,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let at = filters
        .iter()
        .position(|choice| choice.id.as_ref() == chosen);
    let handles = Rc::new(roving::handles(
        (id.clone(), "filter"),
        filters.len(),
        at,
        window,
        cx,
    ));
    let enabled = Rc::new(vec![true; filters.len()]);
    let ids: Rc<Vec<String>> = Rc::new(filters.iter().map(|c| c.id.to_string()).collect());
    let last = filters.len().saturating_sub(1);
    div()
        .flex_none()
        .flex()
        .h(px(26.))
        .children(filters.iter().enumerate().map(|(index, choice)| {
            let on = index == at.unwrap_or(usize::MAX);
            let (click, key, nav) = (handler.clone(), handler.clone(), handler.clone());
            let (click_id, key_id) = (ids[index].clone(), ids[index].clone());
            let (nav_ids, nav_handles, nav_enabled) =
                (ids.clone(), handles.clone(), enabled.clone());
            let (bg, border, text) = if on {
                (
                    t.colors.control_bg_selected,
                    t.colors.control_border_selected,
                    t.colors.text_strong,
                )
            } else {
                (
                    t.colors.control_bg,
                    t.colors.control_border_rest,
                    t.colors.text_muted,
                )
            };
            let (hover_bg, ring) = (t.colors.control_bg_hover, t.colors.primary_400);
            div()
                .id((id.clone(), format!("flt-{}", choice.id)))
                .track_focus(&handles[index])
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .px(px(4.))
                .border_1()
                .border_color(border)
                .bg(bg)
                .text_color(text)
                .text_size(px(t.typography.caption))
                .whitespace_nowrap()
                .cursor_pointer()
                .when(index == 0, |s| s.rounded_l(px(t.radii.control)))
                .when(index == last, |s| s.rounded_r(px(t.radii.control)))
                .when(index > 0, |s| s.ml(px(-1.)))
                .when(!on, |s| s.hover(move |s| s.bg(hover_bg)))
                .focus(move |s| s.border_color(ring))
                .child(SharedString::from(choice.label.to_string()))
                .on_click(move |event, window, cx| {
                    // The key-up of Enter or Space clicks the focused segment.
                    if event.is_keyboard() {
                        return;
                    }
                    if let Some(handler) = &click {
                        handler(&click_id, window, cx);
                    }
                })
                .on_key_down(move |event, window, cx| {
                    let stroke = &event.keystroke;
                    if is_key(stroke, key::ENTER) || is_key(stroke, key::SPACE) {
                        if let Some(handler) = &key {
                            handler(&key_id, window, cx);
                        }
                        cx.stop_propagation();
                    } else if let Some(to) = roving::navigate(
                        event,
                        Axis::Horizontal,
                        Some(index),
                        &nav_enabled,
                        &nav_handles,
                        window,
                    ) {
                        if let (Some(handler), Some(id)) = (&nav, nav_ids.get(to)) {
                            handler(id, window, cx);
                        }
                        cx.stop_propagation();
                    }
                })
        }))
        .into_any_element()
}

/// Scrolls the list the least that shows `line`: nothing when it is on screen.
fn ensure_visible(scroll: &UniformListScrollHandle, line: usize) {
    let (offset, viewport) = {
        let state = scroll.0.borrow();
        let viewport = state
            .last_item_size
            .map_or(0., |size| f32::from(size.item.height));
        (-f32::from(state.base_handle.offset().y), viewport)
    };
    let top = line as f32 * LINE_HEIGHT;
    let bottom = top + LINE_HEIGHT;
    if top < offset {
        scroll.scroll_to_item(line, ScrollStrategy::Top);
    } else if viewport > 0. && bottom > offset + viewport {
        let visible = (viewport / LINE_HEIGHT).floor().max(1.) as usize;
        scroll.scroll_to_item((line + 1).saturating_sub(visible), ScrollStrategy::Top);
    }
}

/// What an item needs of the list: the shared state, and the handlers.
#[derive(Clone)]
struct Wiring {
    state: Entity<ListState>,
    list_focus: FocusHandle,
    pick: Option<PickHandler>,
    hover: Option<HoverHandler>,
}

/// A chooseable row: check mark, glyphs, name, hint.
#[allow(clippy::too_many_arguments)]
fn item_row(
    id: ElementId,
    row: &ModalRow,
    selected: bool,
    active: bool,
    at: usize,
    wiring: &Wiring,
    scale: f32,
    t: &Tokens,
) -> AnyElement {
    let (click_id, hover_id) = (row.id.clone(), row.id.clone());
    let (pick, hover, state, list_focus) = (
        wiring.pick.clone(),
        wiring.hover.clone(),
        wiring.state.clone(),
        wiring.list_focus.clone(),
    );
    let (raised, text_strong, focus_border) =
        (t.colors.raised, t.colors.text_strong, t.colors.primary_400);
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(8.))
        .flex_none()
        .w_full()
        .h(px(ROW_HEIGHT))
        .pl(px(8.))
        .pr(px(14.))
        .border_1()
        .border_color(if active {
            focus_border
        } else {
            gpui::transparent_black()
        })
        .rounded(px(t.radii.control))
        .text_size(px(t.typography.body))
        .text_color(if selected {
            t.colors.text_strong
        } else {
            t.colors.text
        })
        .cursor_pointer()
        .when(selected, |row| row.bg(raised))
        .hover(move |row| row.bg(raised).text_color(text_strong))
        .child(if selected {
            icon(Icon::Check, px(12.))
                .text_color(t.colors.accent_text)
                .into_any_element()
        } else {
            div().flex_none().w(px(12.)).into_any_element()
        })
        .child(
            div()
                .flex_none()
                .flex()
                .gap(px(3.))
                .children(row.glyphs.iter().map(|art| art.image(ROW_GLYPH, scale))),
        )
        .child(
            div()
                .flex_none()
                .whitespace_nowrap()
                .child(SharedString::from(row.name.clone())),
        )
        .children(row.hint.clone().map(|hint| {
            div()
                .flex_1()
                .min_w_0()
                .ellipsis()
                .text_size(px(t.typography.caption))
                .text_color(t.colors.text_faint)
                .child(SharedString::from(hint))
        }))
        .on_hover(move |hovered, window, cx| {
            if let Some(hover) = &hover {
                hover(hover_id.as_str(), *hovered, window, cx);
            }
        })
        .on_click(move |event, window, cx| {
            // A key-up of Enter or Space clicks the focused element: the list's key handler
            // chose already.
            if event.is_keyboard() {
                return;
            }
            state.read(cx).active.set(Some(at));
            window.focus(&list_focus);
            if let Some(pick) = &pick {
                pick(&click_id, window, cx);
            }
        })
        .into_any_element()
}

fn title_line(line: usize, text: &str, count: Option<&str>, t: &Tokens) -> AnyElement {
    div()
        .id(("module-icon-title", line))
        .flex_none()
        .w_full()
        .h(px(LINE_HEIGHT))
        .flex()
        .items_end()
        .gap(px(6.))
        .px(px(8.))
        .pb(px(3.))
        .child(
            div()
                .text_size(px(t.typography.small))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.colors.text_muted)
                .child(SharedString::from(text.to_owned())),
        )
        .children(count.map(|count| {
            div()
                .text_size(px(t.typography.caption))
                .text_color(t.colors.text_faint)
                .child(SharedString::from(count.to_owned()))
        }))
        .into_any_element()
}

/// A line of cells. Only the lines on screen come here, and only their cells are drawn.
#[allow(clippy::too_many_arguments)]
fn cells_line(
    line: usize,
    ids: &[String],
    selected: &str,
    active: Option<usize>,
    index_of: &std::collections::HashMap<String, usize>,
    cell_art: &CellArt,
    wiring: &Wiring,
    scale: f32,
    t: &Tokens,
) -> AnyElement {
    let (sel_bg, sel_border, ring) = (
        t.colors.control_bg_selected,
        t.colors.control_border_selected,
        t.colors.primary_400,
    );
    div()
        .id(("module-icon-cells", line))
        .flex_none()
        .w_full()
        .h(px(LINE_HEIGHT))
        .flex()
        .items_center()
        .px(px(4.))
        .children(ids.iter().map(|cell_id| {
            let at = index_of.get(cell_id).copied().unwrap_or_default();
            let (click_id, hover_id) = (cell_id.clone(), cell_id.clone());
            let (pick, hover, state, list_focus) = (
                wiring.pick.clone(),
                wiring.hover.clone(),
                wiring.state.clone(),
                wiring.list_focus.clone(),
            );
            let chosen = selected == cell_id;
            div()
                .id(SharedString::from(cell_id.clone()))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .size(px(CELL))
                .border_1()
                .rounded(px(6.))
                .text_color(t.colors.text)
                .cursor_pointer()
                .border_color(if active == Some(at) {
                    ring
                } else if chosen {
                    sel_border
                } else {
                    gpui::transparent_black()
                })
                .when(chosen, |cell| cell.bg(sel_bg))
                .hover(move |cell| cell.bg(sel_bg))
                .children((cell_art)(cell_id).map(|art| art.image(CELL_GLYPH, scale)))
                .on_hover(move |hovered, window, cx| {
                    if let Some(hover) = &hover {
                        hover(hover_id.as_str(), *hovered, window, cx);
                    }
                })
                .on_click(move |event, window, cx| {
                    if event.is_keyboard() {
                        return;
                    }
                    state.read(cx).active.set(Some(at));
                    window.focus(&list_focus);
                    if let Some(pick) = &pick {
                        pick(&click_id, window, cx);
                    }
                })
        }))
        .into_any_element()
}

fn right_column(right: &ModuleRight, scale: f32, t: &Tokens) -> AnyElement {
    let mut column = div()
        .flex_1()
        .min_w_0()
        .h_full()
        .p(px(12.))
        .border_l_1()
        .border_color(t.colors.border_subtle)
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(column_title(&right.title, None, t))
        .children((!right.chips.is_empty()).then(|| {
            if right.dock {
                // The Dock: the tiles side by side in its capsule, the module's glyph on each.
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(DOCK_TILE_GAP))
                    .h(px(36.))
                    .px(px(6.))
                    .rounded(px(t.radii.md))
                    .bg(t.colors.bg)
                    .text_color(t.colors.text)
                    .children(right.chips.iter().map(|chip| {
                        div()
                            .flex_none()
                            .size(px(DOCK_TILE))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(t.radii.control))
                            .border_1()
                            .border_color(t.colors.border_subtle)
                            .bg(t.colors.control_bg)
                            .when(!chip.focus, |slot| slot.opacity(0.45))
                            .child(chip.art.image(STATE_GLYPH, scale))
                    }))
            } else {
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(36.))
                    .px(px(10.))
                    .rounded(px(t.radii.control))
                    .bg(t.colors.bg)
                    .text_color(t.colors.text)
                    .children(right.chips.iter().map(|chip| {
                        div()
                            .flex_none()
                            .when(!chip.focus, |slot| slot.opacity(0.45))
                            .child(chip.art.image(STATE_GLYPH, scale))
                    }))
            }
        }))
        .children((!right.menu.is_empty()).then(|| menu_list(&right.menu, scale, t)))
        .child(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(1.))
                .child(
                    div()
                        .ellipsis()
                        .text_size(px(t.typography.body))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.colors.text_strong)
                        .child(SharedString::from(right.who.name.clone())),
                )
                .child(
                    div()
                        .ellipsis()
                        .text_size(px(t.typography.caption))
                        .text_color(t.colors.text_muted)
                        .child(SharedString::from(right.who.source.clone())),
                )
                .child(
                    div()
                        .text_size(px(t.typography.caption))
                        .text_color(t.colors.text_faint)
                        .line_clamp(2)
                        .child(SharedString::from(right.who.detail.clone())),
                ),
        );
    if let Some(states) = &right.states {
        // The nine conditions of Weather on one line: smaller cells past eight.
        let (state_cell, state_gap) = if states.len() > 8 {
            (20., 2.)
        } else {
            (22., 4.)
        };
        column = column
            .child(
                div()
                    .flex_none()
                    .mt(px(2.))
                    .text_size(px(t.typography.caption))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.colors.text_muted)
                    .child(SharedString::from(right.states_title.clone())),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_wrap()
                    .gap(px(state_gap))
                    .children(states.iter().map(|cell| {
                        div()
                            .id(SharedString::from(format!("module-state-{}", cell.label)))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(state_cell))
                            .border_1()
                            .rounded(px(5.))
                            .bg(t.colors.bg)
                            .text_color(t.colors.text)
                            .map(|boxed| {
                                if cell.fallback {
                                    boxed
                                        .border_dashed()
                                        .border_color(t.colors.control_border_rest)
                                } else {
                                    boxed.border_color(gpui::transparent_black())
                                }
                            })
                            .child(cell.art.image(STATE_GLYPH, scale))
                    })),
            );
    }
    if let Some(says) = &right.says {
        column = column.child(
            div()
                .flex_none()
                .text_size(px(t.typography.caption))
                .text_color(t.colors.text_muted)
                .child(SharedString::from(says.clone())),
        );
    }
    if let Some(legend) = &right.legend {
        column = column.child(
            div()
                .mt_auto()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(t.typography.caption))
                .text_color(t.colors.text_faint)
                .child(
                    div()
                        .flex_none()
                        .size(px(12.))
                        .border_1()
                        .border_dashed()
                        .border_color(t.colors.control_border_rest)
                        .rounded(px(4.)),
                )
                .child(SharedString::from(legend.clone())),
        );
    }
    column.into_any_element()
}

/// The actions of a menu, one under the other, the edited one raised: the menu as it would be.
fn menu_list(items: &[MenuItem], scale: f32, t: &Tokens) -> AnyElement {
    div()
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(1.))
        .p(px(4.))
        .rounded(px(t.radii.control))
        .bg(t.colors.bg)
        .children(items.iter().map(|item| {
            div()
                .id(SharedString::from(format!("module-menu-{}", item.label)))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(24.))
                .px(px(6.))
                .rounded(px(5.))
                .text_size(px(t.typography.small))
                .text_color(if item.focus {
                    t.colors.text_strong
                } else {
                    t.colors.text_muted
                })
                .when(item.focus, |row| row.bg(t.colors.raised))
                .child(item.art.image(STATE_GLYPH - 1., scale))
                .child(SharedString::from(item.label.clone()))
        }))
        .into_any_element()
}

fn footer_row(
    id: &ElementId,
    footer: &ModuleFooter,
    ok: &Option<DoneHandler>,
    cancel: &Option<DoneHandler>,
    t: &Tokens,
) -> AnyElement {
    let (ok_click, cancel_click) = (ok.clone(), cancel.clone());
    let value = div()
        .ellipsis()
        .text_size(px(t.typography.caption))
        .child(SharedString::from(footer.value.clone()));
    let value = if footer.sentence {
        value.text_color(t.colors.text)
    } else {
        value
            .font_family(t.typography.mono.clone())
            .text_color(t.colors.text_muted)
    };
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(12.))
        .px(px(12.))
        .py(px(10.))
        .border_t_1()
        .border_color(t.colors.border_subtle)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .ellipsis()
                        .text_size(px(t.typography.small))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.colors.text_strong)
                        .child(SharedString::from(footer.name.clone())),
                )
                .child(value),
        )
        .child(
            div()
                .flex_none()
                .flex()
                .gap(px(8.))
                .child(
                    Button::new((id.clone(), "ok"), "OK")
                        .primary()
                        .small()
                        .on_click(move |window, cx| run(&ok_click, window, cx)),
                )
                .child(
                    Button::new((id.clone(), "cancel"), "Cancel")
                        .small()
                        .on_click(move |window, cx| run(&cancel_click, window, cx)),
                ),
        )
        .into_any_element()
}

fn column_title(title: &str, note: Option<&str>, t: &Tokens) -> impl IntoElement {
    div()
        .flex_none()
        .flex()
        .items_baseline()
        .gap(px(6.))
        .h(px(16.))
        .text_size(px(t.typography.small))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.colors.text_muted)
        .child(SharedString::from(title.to_owned()))
        .children(note.map(|note| {
            div()
                .min_w_0()
                .ellipsis()
                .text_size(px(t.typography.caption))
                .font_weight(FontWeight::NORMAL)
                .text_color(t.colors.text_faint)
                .child(SharedString::from(note.to_owned()))
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str) -> ModalRow {
        ModalRow {
            id: id.to_owned(),
            glyphs: Vec::new(),
            name: id.to_owned(),
            hint: None,
        }
    }

    fn cells(ids: &[&str]) -> ModalLine {
        ModalLine::Cells(ids.iter().map(|id| (*id).to_owned()).collect())
    }

    /// pinned, a title, two pack rows, then 6 + 6 + 2 cells.
    fn sample() -> (ModalRow, Vec<ModalLine>) {
        let lines = vec![
            ModalLine::Title {
                text: "Suggested".into(),
                count: None,
            },
            ModalLine::Row(row("pack:lucide")),
            ModalLine::Row(row("pack:fluent")),
            cells(&["a", "b", "c", "d", "e", "f"]),
            cells(&["g", "h", "i", "j", "k", "l"]),
            cells(&["m", "n"]),
        ];
        (row("follow"), lines)
    }

    fn at(items: &[GridItem], id: &str) -> usize {
        items.iter().position(|item| item.id == id).unwrap()
    }

    #[test]
    fn the_items_are_the_pinned_row_the_pack_rows_and_the_cells_in_order() {
        let (pinned, lines) = sample();
        let items = grid_items(&pinned, &lines);
        let ids: Vec<&str> = items.iter().map(|item| item.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "follow",
                "pack:lucide",
                "pack:fluent",
                "a",
                "b",
                "c",
                "d",
                "e",
                "f",
                "g",
                "h",
                "i",
                "j",
                "k",
                "l",
                "m",
                "n"
            ]
        );
        assert_eq!(items[0].line, None, "the pinned row is above the list");
    }

    #[test]
    fn left_and_right_walk_in_order_and_stop_at_the_ends() {
        let (pinned, lines) = sample();
        let items = grid_items(&pinned, &lines);
        let f = at(&items, "f");
        assert_eq!(navigate(&items, f, key::RIGHT), Move::To(at(&items, "g")));
        assert_eq!(navigate(&items, f, key::LEFT), Move::To(at(&items, "e")));
        assert_eq!(navigate(&items, 0, key::LEFT), Move::To(0));
        let last = items.len() - 1;
        assert_eq!(navigate(&items, last, key::RIGHT), Move::To(last));
        assert_eq!(navigate(&items, f, key::HOME), Move::To(0));
        assert_eq!(navigate(&items, f, key::END), Move::To(last));
    }

    #[test]
    fn up_and_down_go_to_the_nearest_cell_of_the_next_line() {
        let (pinned, lines) = sample();
        let items = grid_items(&pinned, &lines);
        // Second line of cells, third column: down is the third column of the last line, which has
        // only two: the nearest is the second.
        assert_eq!(
            navigate(&items, at(&items, "i"), key::DOWN),
            Move::To(at(&items, "n"))
        );
        assert_eq!(
            navigate(&items, at(&items, "h"), key::DOWN),
            Move::To(at(&items, "n"))
        );
        assert_eq!(
            navigate(&items, at(&items, "g"), key::DOWN),
            Move::To(at(&items, "m"))
        );
        // Up keeps the column: the cell above `h` is `b`.
        assert_eq!(
            navigate(&items, at(&items, "h"), key::UP),
            Move::To(at(&items, "b"))
        );
        // From the first line of cells, up reaches the pack row above.
        assert_eq!(
            navigate(&items, at(&items, "a"), key::UP),
            Move::To(at(&items, "pack:fluent"))
        );
        // Down from the last line moves nothing.
        assert_eq!(navigate(&items, at(&items, "n"), key::DOWN), Move::Stay);
    }

    #[test]
    fn up_on_the_first_row_returns_to_the_search() {
        let (pinned, lines) = sample();
        let items = grid_items(&pinned, &lines);
        assert_eq!(navigate(&items, 0, key::UP), Move::Search);
        // Down from the pinned row is the first pack row.
        assert_eq!(navigate(&items, 0, key::DOWN), Move::To(1));
        assert_eq!(
            navigate(&items, at(&items, "pack:lucide"), key::UP),
            Move::To(0)
        );
        // Another key moves nothing.
        assert_eq!(navigate(&items, 0, "x"), Move::Stay);
    }
}
