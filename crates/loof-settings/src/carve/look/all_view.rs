//! `All settings`: one screen, never an entry of the
//! column. A page opens it (`All settings ›` at the foot of a section, a result of `Search settings`
//! that no page holds, `Manage layers`); `‹ Back to …` in the head returns to that page.
//!
//! ```text
//! ‹ Back to Bottom dock   All settings
//! ┌ where ───────────┬ what ─────────────────────────────┬ Why this value ──────────┐
//! │ Your changes   5 │ Bottom dock          212 settings │ Icon size                │
//! │ Layers           │ [ Filter all settings          ] │ Bottom dock · 52 px      │
//! │ Everywhere       │ Visibility                        │ This dock only  52 px Used│
//! │ Bars             │ ● Auto-hide              [ on ]  │ Layer Wide      44 px Off │
//! │   All bars       │ Items                             │ All docks       48 px     │
//! │   Top bar        │ ● Icon size            [ 52 px ] │   Reset to 48 px          │
//! │ Docks …          │   Glass grain  Needs Glass        │ gloof's default 32 px     │
//! └──────────────────┴───────────────────────────────────┴──────────────────────────┘
//! ```
//!
//! What the screen says is the model's ([`loof_settings_model::all_settings`]): the tree, the rows
//! of a place, the stack of a value, the `Layers` view and `Your changes` by layer. The screen stands
//! on the page of its place: the selection of the editor is the place's, so a control writes where
//! that page writes (the Theme, or the own look of a Dock under `This dock only`). Anything else that
//! moves the selection (the column, `Select on desktop`, `Previous`) leaves the screen.
//!
//! The rows are the existing ones: a Theme row's control is the Look face's, a configuration row is
//! the page's own. Every size is a token of the kit; no text is drawn under the body size of 12 px.
//!
//! # Performance
//!
//! The list of a place can hold hundreds of rows: it is a `gpui::list` (only the rows on screen are
//! built), and the rows are built by the model when the drafts, the place or the filter change
//! ([`AllUi::built`]). `Why this value` is built for the selected row only, and kept until the drafts
//! change. The tree is kept the same way.

use std::rc::Rc;

use gpui::{
    AnyElement, Context, Entity, FontWeight, InteractiveElement, IntoElement, ListAlignment,
    ListState, ParentElement, SharedString, StatefulInteractiveElement, Styled, Window, div, list,
    prelude::*, px, relative,
};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::ellipsis::Ellipsis;
use loof_gpui_kit::focus::{activatable_row, focus_ring};
use loof_gpui_kit::icons::{Icon, icon};
use loof_gpui_kit::interaction::key;
use loof_gpui_kit::list_scrollbar::ListScrollbar;
use loof_gpui_kit::scroll_area::ScrollArea;
use loof_gpui_kit::switch::Switch;
use loof_gpui_kit::text_input::{TextInput, TextInputEvent};
use loof_gpui_kit::toast::ToastKind;
use loof_gpui_kit::tokens::{Tokens, alpha_hsla, tokens};
use loof_gpui_kit::tooltip::tooltip_text;
use loof_settings_model::all_settings::{
    self as all, AllRow, LAYERS_SENTENCE, LayerKind, Place, Source, WhereItem, WhyStack,
};
use loof_settings_model::carve::Selection;
use loof_settings_model::object_page::PageRow;
use loof_settings_model::route::LibraryTab;
use loof_settings_model::theme_editor::look::{EveryRow, RowMark};
use loof_settings_model::theme_editor::tree::RootInfo;
use loof_settings_model::updates::ReadableValue;
use loof_settings_model::your_changes::Change;

use super::inspector::{action_with_icon, press};
use super::row_view::{layout, mark_slot};
use crate::app::Shell;
use crate::objects::fields::RowCtx;

/// The line the values of the own look of an object hang under, in `Your changes`.
const OWN_LOOK: &str = "Own look";

/// The chevron of a line of `Layers`, its gap to the name and the ring around the two: where the
/// text of the name starts, and so where the lines under it may.
const CHEVRON: f32 = 14.;
const CHEVRON_GAP: f32 = 6.;
const RING: f32 = 1.;

/// A layer of `Layers` being dragged: its id and its name, for the shadow that follows the pointer.
#[derive(Clone)]
struct DraggedLayer {
    id: String,
    name: SharedString,
}

impl gpui::Render for DraggedLayer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens(cx);
        div()
            .h(px(t.spacing.control_height_sm))
            .flex()
            .items_center()
            .px(px(t.spacing.md))
            .border_1()
            .border_color(t.colors.control_border_selected)
            .rounded(px(t.radii.control))
            .bg(t.colors.control_bg_selected)
            .text_size(px(t.typography.label))
            .font_weight(FontWeight::MEDIUM)
            .text_color(t.colors.text_strong)
            .shadow(vec![t.shadows.overlay.clone()])
            .child(self.name.clone())
    }
}

/// How a layer of `Layers` moves in the order.
#[derive(Clone, Copy)]
enum LayerMove {
    /// One step: up (towards the Theme) or down.
    Step(bool),
    /// To a place among the layers.
    To(usize),
}

/// How `Your changes` groups its lines on this screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Grouping {
    #[default]
    ByObject,
    ByLayer,
}

/// The screen while it is open.
#[derive(Clone, Debug)]
pub(crate) struct AllOpen {
    pub place: Place,
    /// The page it was opened from: `‹ Back to …` returns there.
    pub back: Selection,
    pub back_title: String,
    /// The selection the screen stands on: the place's, or the page's for the two views. Another
    /// selection means the person left the screen by another way.
    pub stands_on: Selection,
    /// The row whose `Why this value` is shown, by its registry id.
    pub focus: Option<String>,
    /// In `Your changes`, the place where the focused change is read: the pane tells it there,
    /// without leaving the list.
    pub focus_place: Option<Place>,
    /// In `Layers`, the source whose value is selected (`Some(None)` is the Theme): two sources may
    /// write the same setting.
    pub focus_layer: Option<Option<String>>,
    /// The lines `Own look` of `Your changes` whose chevron was pressed, by the title of their
    /// object: it is then folded. Everything opens unfolded (owner's review of 26 Nov).
    pub flipped: std::collections::BTreeSet<String>,
    pub grouping: Grouping,
    /// The source of `Layers` whose content is unfolded: `Some(None)` is the Theme.
    pub unfolded: Option<Option<String>>,
    /// The layer whose `Delete` asked once.
    pub armed: Option<String>,
    /// Opened by the `Layers` entry of the sidebar: the layers
    /// alone, a page of their own, without the tree and `Why this value` of the full editor.
    pub standalone: bool,
}

/// The list of a place as last built, with what it was built from.
#[derive(Clone, Debug)]
pub(crate) struct Built {
    stamp: u64,
    place: Place,
    filter: String,
    pub rows: Rc<Vec<AllRow>>,
    keys: Vec<String>,
}

/// What the screen keeps between two frames. It lives in the `Shell` with the Look face.
pub(crate) struct AllUi {
    pub open: Option<AllOpen>,
    /// The filter of the list, made with the first list.
    filter: Option<Entity<TextInput>>,
    /// The tree of the registry the lists read: it only depends on the registry.
    tree: Option<(usize, Rc<Vec<RootInfo>>)>,
    built: Option<Built>,
    list: ListState,
    /// The tree of the left, kept until the drafts or the place change.
    places: Option<(u64, Place, Rc<Vec<WhereItem>>)>,
    /// `Why this value` of the focused row, kept until the drafts change.
    why: Option<(u64, Place, String, Option<Rc<WhyStack>>)>,
    /// The widths of the side panes the person dragged (`None`: the defaults), remembered in
    /// `settings-ui.json` at the end of a drag.
    panes: Option<Panes>,
}

impl Default for AllUi {
    fn default() -> Self {
        Self {
            open: None,
            filter: None,
            tree: None,
            built: None,
            list: ListState::new(0, ListAlignment::Top, px(240.)),
            places: None,
            why: None,
            panes: load_panes(),
        }
    }
}

impl std::fmt::Debug for AllUi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AllUi")
            .field("open", &self.open)
            .finish_non_exhaustive()
    }
}

impl AllUi {
    /// The screen is open.
    pub(crate) fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// The page the screen returns to, while it is open.
    pub(crate) fn back(&self) -> Option<&Selection> {
        self.open.as_ref().map(|open| &open.back)
    }
}

/// A quiet word that acts, at the size of the body (the screen draws nothing under 12 px).
/// How wide the page of the layers stands, in px: a page of Settings, not the three panes.
const LAYERS_PAGE_WIDTH: f32 = 960.;

fn word(id: impl Into<gpui::ElementId>, label: &str, t: &Tokens) -> gpui::Stateful<gpui::Div> {
    let link = loof_gpui_kit::link::colors(t);
    div()
        .id(id)
        .flex_none()
        .cursor_pointer()
        .px(px(2.))
        .rounded(px(t.radii.sm))
        .text_size(px(t.typography.body))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(link.rest)
        .whitespace_nowrap()
        .hover(move |style| style.text_color(link.hover))
        .child(SharedString::from(label.to_owned()))
}

/// A value as a line says it: its swatch when it is a color, then its words, on one line cut with
/// `…`, the whole value in the bubble. Beside a label it takes at most half the line.
fn value_of(t: &Tokens, value: Option<&ReadableValue>) -> AnyElement {
    value_line(t, value, 0.5)
}

/// [`value_of`], taking at most `share` of the line.
fn value_line(t: &Tokens, value: Option<&ReadableValue>, share: f32) -> AnyElement {
    let Some(value) = value else {
        return div()
            .flex_none()
            .text_size(px(t.typography.body))
            .text_color(t.colors.text_faint)
            .child(all::NOT_SET)
            .into_any_element();
    };
    let swatch = value
        .swatch
        .as_deref()
        .and_then(loof_gpui_kit::tokens::parse_hex)
        .map(|color| {
            div()
                .flex_none()
                .size(px(t.typography.body))
                .rounded(px(t.radii.sm))
                .border_1()
                .border_color(t.colors.border)
                .bg(gpui::Hsla::from(color))
        });
    div()
        .id("all-value")
        .flex_shrink()
        .min_w_0()
        .max_w(relative(share))
        .flex()
        .items_center()
        .gap(px(t.spacing.xs))
        .text_size(px(t.typography.body))
        .text_color(t.colors.text)
        .children(swatch)
        .child(
            div()
                .min_w_0()
                .ellipsis()
                .child(SharedString::from(value.text.clone())),
        )
        .tooltip(tooltip_text(value.text.clone()))
        .into_any_element()
}

/// The width of the tree on the left: the column's own (a token of the kit).
fn tree_width(t: &Tokens) -> f32 {
    t.spacing.sidebar_width
}

/// The width of `Why this value`: a step wider than the tree, from the same token.
fn why_width(t: &Tokens) -> f32 {
    t.spacing.sidebar_width + t.spacing.xxl * 3.
}

// -- The three panes ---------------------------------------------------------------------------

/// The key of `settings-ui.json` that remembers the widths of the two side panes.
const PANES_KEY: &str = "all-settings-panes";

/// The widths of the two side panes, in logical pixels: the tree of the left and `Why this value`.
/// The centre takes the rest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Panes {
    pub tree: f32,
    pub why: f32,
}

/// How narrow and how wide each pane may be, from the column's token: the tree from three quarters
/// of the column to twice it, `Why this value` from the column to three times it, and the centre
/// never under one and a half.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PaneLimits {
    pub tree: (f32, f32),
    pub why: (f32, f32),
    pub centre: f32,
}

fn pane_limits(t: &Tokens) -> PaneLimits {
    let column = t.spacing.sidebar_width;
    PaneLimits {
        tree: (column * 0.75, column * 2.),
        why: (column, column * 3.),
        centre: column * 1.5,
    }
}

impl PaneLimits {
    /// The width under which the three panes no longer fit at their minima, the two separators
    /// (`separator` wide each) counted: `Why this value` then goes under the list.
    pub(crate) fn stacks_below(&self, separator: f32) -> f32 {
        self.tree.0 + self.centre + self.why.0 + 2. * separator
    }
}

/// One of the two separators between the panes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Separator {
    /// Between the tree and the centre.
    Tree,
    /// Between the centre and `Why this value`.
    Why,
}

impl Panes {
    /// The widths within their limits, whatever the file said.
    pub(crate) fn clamped(self, limits: &PaneLimits) -> Self {
        Self {
            tree: self.tree.clamp(limits.tree.0, limits.tree.1),
            why: self.why.clamp(limits.why.0, limits.why.1),
        }
    }

    /// The widths once `separator` is dragged to `x` logical pixels from the left of the screen,
    /// `total` wide: the pane it bounds follows the pointer within its limits, and leaves the
    /// centre its minimum. The other pane does not move.
    pub(crate) fn dragged(
        self,
        separator: Separator,
        x: f32,
        total: f32,
        limits: &PaneLimits,
    ) -> Self {
        match separator {
            Separator::Tree => {
                let most = limits.tree.1.min(total - self.why - limits.centre);
                Self {
                    tree: x.min(most).max(limits.tree.0),
                    ..self
                }
            }
            Separator::Why => {
                let most = limits.why.1.min(total - self.tree - limits.centre);
                Self {
                    why: (total - x).min(most).max(limits.why.0),
                    ..self
                }
            }
        }
    }

    /// The JSON `settings-ui.json` keeps.
    fn to_json(self) -> serde_json::Value {
        serde_json::json!({ "where": self.tree, "why": self.why })
    }

    /// What the file says, `None` when it says nothing usable (the defaults then).
    fn from_json(value: &serde_json::Value) -> Option<Self> {
        let width = |key: &str| {
            value
                .get(key)?
                .as_f64()
                .map(|width| width as f32)
                .filter(|width| width.is_finite() && *width > 0.)
        };
        Some(Self {
            tree: width("where")?,
            why: width("why")?,
        })
    }
}

/// The widths the last session left, `None` in a test session or without any.
fn load_panes() -> Option<Panes> {
    if crate::ui_prefs::test_session() {
        return None;
    }
    crate::ui_prefs::read(PANES_KEY).and_then(|value| Panes::from_json(&value))
}

/// What a separator drags: the preview of the drag is nothing, the separator itself moves.
#[derive(Clone, Copy, Debug)]
struct PaneDrag(Separator);

impl gpui::Render for PaneDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl Shell {
    // -- Opening and leaving --------------------------------------------------------------------

    /// Opens `All settings` on `place`, the row `focus` selected with its `Why this value`. From the
    /// compact form the window expands first (the screen lives in the full window); the
    /// page shown now is the way back. Opened already, it moves to the place and keeps its way back.
    pub(crate) fn all_open(&mut self, place: Place, focus: Option<String>, cx: &mut Context<Self>) {
        let (back, back_title) = match &self.look.all.open {
            Some(open) => (open.back.clone(), open.back_title.clone()),
            None => {
                let back = self.carve.selection().clone();
                let title = if back.is_root() {
                    "Theme".to_owned()
                } else {
                    self.carve_selection_title(&back)
                };
                (back, title)
            }
        };
        let stands_on = place.selection().unwrap_or_else(|| back.clone());
        if *self.carve.selection() != stands_on {
            self.carve.select(stands_on.clone());
        }
        self.look.every.open = None;
        self.look.every.only = None;
        self.look.crumb_menu = false;
        let grouping = self
            .look
            .all
            .open
            .as_ref()
            .map_or(Grouping::default(), |open| open.grouping);
        self.look.all.open = Some(AllOpen {
            place,
            back,
            back_title,
            stands_on,
            focus,
            focus_place: None,
            focus_layer: None,
            flipped: Default::default(),
            grouping,
            unfolded: None,
            armed: None,
            standalone: false,
        });
        if let Some(filter) = self.look.all.filter.clone() {
            filter.update(cx, |input, cx| input.set_value("", cx));
        }
        if self.is_extended() {
            self.show_carve_page();
        } else {
            self.expand_form(cx);
        }
        cx.notify();
    }

    /// `All settings ›` of a page: the screen on the place the page writes.
    pub(crate) fn all_open_here(&mut self, cx: &mut Context<Self>) {
        let place = Place::of_selection(self.carve.selection());
        self.all_open(place, None, cx);
    }

    /// A Theme setting no page holds (`Search settings`, a line of `Your changes`): the place that
    /// lists it, the row selected.
    pub(crate) fn all_open_key(&mut self, key: &str, cx: &mut Context<Self>) {
        self.all_open(Place::of_key(key), Some(key.to_owned()), cx);
    }

    /// The `Layers` entry of the sidebar: the layers as a page of their own.
    pub(crate) fn all_open_layers_page(&mut self, cx: &mut Context<Self>) {
        self.all_open_layers(None, cx);
        if let Some(open) = &mut self.look.all.open {
            open.standalone = true;
        }
    }

    /// `Manage layers` of the Theme page, and the old route of the composition: `Layers`.
    pub(crate) fn all_open_layers(&mut self, unfold: Option<String>, cx: &mut Context<Self>) {
        self.all_open(Place::Layers, None, cx);
        if let Some(open) = &mut self.look.all.open {
            open.unfolded = unfold.map(Some);
        }
    }

    /// `‹ Back to …`: the page the screen was opened from.
    pub(crate) fn all_back(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.look.all.open.take() else {
            return;
        };
        self.carve.select(open.back);
        cx.notify();
    }

    /// The screen goes away when the person left it by another way: the selection moved (the
    /// column, `Select on desktop`, `Previous`) or a page of Settings took the window.
    pub(crate) fn all_settle(&mut self) {
        let left =
            self.look.all.open.as_ref().is_some_and(|open| {
                *self.carve.selection() != open.stands_on || !self.on_carve_page()
            });
        if left {
            self.look.all.open = None;
        }
    }

    /// The screen is shown.
    pub(crate) fn all_is_open(&self) -> bool {
        self.look.all.is_open()
    }

    /// The screen is shown on `Layers`, the page of the column of that name.
    pub(crate) fn all_on_layers(&self) -> bool {
        self.look
            .all
            .open
            .as_ref()
            .is_some_and(|open| open.place == Place::Layers)
    }

    /// The head of the window while the screen is open: `‹ Back to …` and the title.
    pub(crate) fn all_header_lead(&mut self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        // The page of the layers is an entry of the sidebar: its title, no way back.
        if self
            .look
            .all
            .open
            .as_ref()
            .is_some_and(|open| open.standalone && open.place == Place::Layers)
        {
            return div()
                .flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .items_center()
                .child(
                    div()
                        .min_w_0()
                        .ellipsis()
                        .text_size(px(t.typography.title))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.colors.text_strong)
                        .child("Layers"),
                )
                .into_any_element();
        }
        let back = self
            .look
            .all
            .open
            .as_ref()
            .map(|open| all::back_words(&open.back_title))
            .unwrap_or_default();
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .gap(px(t.spacing.md))
            .child(press(word("all-back", &back, t), t, cx, |shell, _, cx| {
                shell.all_back(cx)
            }))
            .child(
                div()
                    .min_w_0()
                    .ellipsis()
                    .text_size(px(t.typography.title))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.colors.text_strong)
                    .child(all::TITLE),
            )
            .into_any_element()
    }

    /// Goes to another place of the tree: the selection follows, the filter and the focus go.
    fn all_go(&mut self, place: Place, cx: &mut Context<Self>) {
        let Some(open) = &self.look.all.open else {
            return;
        };
        let stands_on = place.selection().unwrap_or_else(|| open.back.clone());
        self.carve.select(stands_on.clone());
        if let Some(open) = &mut self.look.all.open {
            open.place = place;
            open.stands_on = stands_on;
            open.focus = None;
            open.focus_place = None;
            open.focus_layer = None;
            open.unfolded = None;
            open.armed = None;
        }
        if let Some(filter) = self.look.all.filter.clone() {
            filter.update(cx, |input, cx| input.set_value("", cx));
        }
        cx.notify();
    }

    /// A row of the list is selected: its `Why this value` shows.
    fn all_focus(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(open) = &mut self.look.all.open
            && open.focus.as_deref() != Some(id)
        {
            open.focus = Some(id.to_owned());
            cx.notify();
        }
    }

    /// A line of `Your changes` was pressed: the pane tells its value where it is read, and
    /// the list stays. Another press on it changes nothing.
    fn all_focus_change(&mut self, change: &Change, cx: &mut Context<Self>) {
        if let Some(open) = &mut self.look.all.open {
            open.focus = Some(change.id.clone());
            open.focus_place = Some(Place::of_change(change));
            cx.notify();
        }
    }

    /// The chevron of a line `Own look` of `Your changes`.
    fn all_flip_own_look(&mut self, title: String, cx: &mut Context<Self>) {
        if let Some(open) = &mut self.look.all.open {
            if !open.flipped.remove(&title) {
                open.flipped.insert(title);
            }
            cx.notify();
        }
    }

    /// The place the pane reads the focused row at: the place of the screen, or in `Your changes`
    /// the place of the change pressed; in `Layers`, the one of the value pressed.
    fn all_reading_place(open: &AllOpen) -> Option<Place> {
        if matches!(open.place, Place::Changes | Place::Layers) {
            open.focus_place.clone()
        } else {
            Some(open.place.clone())
        }
    }

    // -- What the screen reads --------------------------------------------------------------------

    /// The filter of the list, made once.
    fn all_filter_field(&mut self, cx: &mut Context<Self>) -> Entity<TextInput> {
        if let Some(filter) = self.look.all.filter.clone() {
            return filter;
        }
        let filter = cx.new(|cx| TextInput::new(cx).with_placeholder(all::FILTER));
        cx.subscribe(
            &filter,
            |this, input, event: &TextInputEvent, cx| match event {
                TextInputEvent::Changed | TextInputEvent::Submitted => cx.notify(),
                // Esc empties the filter; with nothing to empty, it goes back to the page.
                TextInputEvent::Cancelled => {
                    if input.read(cx).value().is_empty() {
                        this.all_back(cx);
                    } else {
                        input.update(cx, |input, cx| input.set_value("", cx));
                    }
                    cx.notify();
                }
            },
        )
        .detach();
        self.look.all.filter = Some(filter.clone());
        filter
    }

    /// The tree of the registry, built once.
    fn all_registry_tree(&mut self) -> Rc<Vec<RootInfo>> {
        let registry = self.settings.registry();
        let of = registry.params().len() + registry.nodes().len();
        if let Some((built_of, tree)) = &self.look.all.tree
            && *built_of == of
        {
            return tree.clone();
        }
        let tree = Rc::new(all::all_settings_tree(registry));
        self.look.all.tree = Some((of, tree.clone()));
        tree
    }

    /// The list of `place` filtered on `filter`, built if anything changed.
    fn all_built(&mut self, place: &Place, filter: &str) -> Built {
        let stamp = self.settings.changes_stamp();
        if let Some(built) = &self.look.all.built
            && built.stamp == stamp
            && built.place == *place
            && built.filter == filter
        {
            return built.clone();
        }
        let tree = self.all_registry_tree();
        let rows = self.settings.place_rows(place, &tree, filter);
        let keys: Vec<String> = rows
            .iter()
            .map(|row| match row {
                AllRow::Group(title) => format!("group:{title}"),
                _ => row.id().unwrap_or_default().to_owned(),
            })
            .collect();
        let built = Built {
            stamp,
            place: place.clone(),
            filter: filter.to_owned(),
            rows: Rc::new(rows),
            keys,
        };
        // The list keeps its place while only the values changed (a slider dragged in it).
        let same_shape = self
            .look
            .all
            .built
            .as_ref()
            .is_some_and(|old| old.keys == built.keys);
        if !same_shape {
            self.look.all.list.reset(built.rows.len());
            // A row asked for comes into view once.
            if let Some(focus) = self
                .look
                .all
                .open
                .as_ref()
                .and_then(|open| open.focus.clone())
                && let Some(index) = built.keys.iter().position(|key| *key == focus)
            {
                self.look.all.list.scroll_to(gpui::ListOffset {
                    item_ix: index.saturating_sub(1),
                    offset_in_item: px(0.),
                });
            }
        }
        self.look.all.built = Some(built.clone());
        built
    }

    /// The tree of the left, kept until the drafts or the place change.
    fn all_places(&mut self, place: &Place) -> Rc<Vec<WhereItem>> {
        let stamp = self.settings.changes_stamp();
        if let Some((built, at, items)) = &self.look.all.places
            && *built == stamp
            && at == place
        {
            return items.clone();
        }
        let items = Rc::new(self.settings.all_settings_where(place));
        self.look.all.places = Some((stamp, place.clone(), items.clone()));
        items
    }

    /// `Why this value` of the selected row, kept until the drafts change.
    fn all_why(&mut self, place: &Place, focus: &str) -> Option<Rc<WhyStack>> {
        let stamp = self.settings.changes_stamp();
        if let Some((built, at, id, why)) = &self.look.all.why
            && *built == stamp
            && at == place
            && id == focus
        {
            return why.clone();
        }
        let config = self.all_config_row(focus);
        let why = match config {
            Some(row) => self.settings.config_why(place, &row),
            None => self.settings.why_stack(place, focus),
        }
        .map(Rc::new);
        self.look.all.why = Some((stamp, place.clone(), focus.to_owned(), why.clone()));
        why
    }

    /// The configuration row of the list whose setting is `id`, if it is one.
    fn all_config_row(&self, id: &str) -> Option<PageRow> {
        let built = self.look.all.built.as_ref()?;
        built.rows.iter().find_map(|row| match row {
            AllRow::Config(row) if row.row.field.id == id => Some((**row).clone()),
            _ => None,
        })
    }

    /// `Reset to…` on a line of the stack: that source wins, as unsaved changes.
    pub(crate) fn all_reset_to(&mut self, source: Source, cx: &mut Context<Self>) {
        let Some(open) = self.look.all.open.clone() else {
            return;
        };
        let Some(place) = Self::all_reading_place(&open) else {
            return;
        };
        let Some(focus) = open.focus else {
            return;
        };
        if let Some(row) = self.all_config_row(&focus) {
            self.settings.reset_config_to(&row, &source);
            self.changed(cx);
            return;
        }
        match self.settings.reset_to(&place, &focus, &source) {
            Ok(()) => {
                self.look.after = None;
                self.changed(cx);
            }
            Err(refused) => self.toast(ToastKind::Warning, refused.words(), cx),
        }
    }

    // -- The screen -------------------------------------------------------------------------------

    /// The body of the window while the screen is open: where, what, why.
    pub(crate) fn all_body(
        &mut self,
        t: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(open) = self.look.all.open.clone() else {
            return div().into_any_element();
        };
        // The `Layers` entry of the sidebar: the stack alone, at the width of a page.
        if open.standalone && open.place == Place::Layers {
            return div()
                .id("layers-page")
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .justify_center()
                .child(
                    div()
                        .h_full()
                        .w_full()
                        .max_w(px(LAYERS_PAGE_WIDTH))
                        .child(self.all_layers_pane(t, &open, cx)),
                )
                .into_any_element();
        }
        let tree = self.all_tree_pane(t, &open.place, cx);
        let centre = match &open.place {
            Place::Changes => self.all_changes_pane(t, open.grouping, cx),
            Place::Layers => self.all_layers_pane(t, &open, cx),
            place => self.all_list_pane(t, place, window, cx),
        };
        let why = self.all_why_pane(t, &open, cx);
        let limits = pane_limits(t);
        let panes = self.all_panes(t);
        // Where the three panes do not fit at their minima, `Why this value` goes under the list,
        // across the width of the centre, instead of falling out of the window.
        let stacked = self.header_width() < limits.stacks_below(t.spacing.sm);
        let (why_below, why_beside) = if stacked {
            (Some(why), None)
        } else {
            (None, Some(why))
        };
        let why_separator = why_beside
            .is_some()
            .then(|| self.all_separator(t, Separator::Why));
        div()
            .id("all-settings")
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .border_t_1()
            .border_color(t.colors.border_subtle)
            // A separator follows the pointer while it is dragged; the widths are written once,
            // where it is let go.
            .on_drag_move::<PaneDrag>(cx.listener(
                |shell, event: &gpui::DragMoveEvent<PaneDrag>, _, cx| {
                    let separator = event.drag(cx).0;
                    let t = tokens(cx);
                    let (left, width) = (
                        f32::from(event.bounds.origin.x),
                        f32::from(event.bounds.size.width),
                    );
                    let x = f32::from(event.event.position.x) - left;
                    let next = shell
                        .all_panes(&t)
                        .dragged(separator, x, width, &pane_limits(&t));
                    if shell.look.all.panes != Some(next) {
                        shell.look.all.panes = Some(next);
                        cx.notify();
                    }
                },
            ))
            .on_drop(cx.listener(|shell, _: &PaneDrag, _, _| shell.all_store_panes()))
            // The side panes keep their width while there is room; in a narrow window they give
            // way down to their minimum before the centre goes under its own.
            .child(
                div()
                    .flex_shrink()
                    .w(px(panes.tree))
                    .min_w(px(limits.tree.0))
                    .h_full()
                    .child(tree),
            )
            .child(self.all_separator(t, Separator::Tree))
            .child(
                div()
                    .flex_grow()
                    .flex_shrink_0()
                    .flex_basis(px(limits.centre))
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .when(stacked, |list| list.flex_1().min_h_0())
                            .when(!stacked, |list| list.size_full())
                            .child(centre),
                    )
                    .children(why_below.map(|why| {
                        div()
                            .flex_none()
                            .w_full()
                            .h(relative(0.4))
                            .border_t_1()
                            .border_color(t.colors.border_subtle)
                            // One step above the list, so that it stands apart from the rows.
                            .bg(t.colors.raised)
                            .child(why)
                    })),
            )
            .children(why_separator)
            .children(why_beside.map(|why| {
                div()
                    .flex_shrink()
                    .w(px(panes.why))
                    .min_w(px(limits.why.0))
                    .h_full()
                    .child(why)
            }))
            .into_any_element()
    }

    /// The widths of the side panes now: the dragged ones within their limits, or the defaults.
    fn all_panes(&self, t: &Tokens) -> Panes {
        self.look
            .all
            .panes
            .unwrap_or(Panes {
                tree: tree_width(t),
                why: why_width(t),
            })
            .clamped(&pane_limits(t))
    }

    /// Writes the dragged widths to `settings-ui.json`, except during a test.
    fn all_store_panes(&self) {
        let Some(panes) = self.look.all.panes else {
            return;
        };
        if crate::ui_prefs::test_session() {
            return;
        }
        if let Err(error) = crate::ui_prefs::write(PANES_KEY, panes.to_json()) {
            eprintln!("[loof-settings] all settings: the widths are not saved: {error}");
        }
    }

    /// A separator between two panes: a line, and a band around it that drags.
    fn all_separator(&self, t: &Tokens, separator: Separator) -> AnyElement {
        let c = t.colors;
        let (id, group) = match separator {
            Separator::Tree => ("all-split-where", "all-split-where"),
            Separator::Why => ("all-split-why", "all-split-why"),
        };
        div()
            .id(id)
            .group(group)
            .flex_none()
            .w(px(t.spacing.sm))
            .h_full()
            .flex()
            .justify_center()
            .cursor(gpui::CursorStyle::ResizeLeftRight)
            .on_drag(PaneDrag(separator), |drag, _, _, cx| cx.new(|_| *drag))
            .child(
                div()
                    .w(px(1.))
                    .h_full()
                    .bg(c.border_subtle)
                    .group_hover(group, move |style| style.bg(c.control_border_hover)),
            )
            .into_any_element()
    }

    /// The tree of the left: the places, under their titles.
    fn all_tree_pane(&mut self, t: &Tokens, current: &Place, cx: &mut Context<Self>) -> AnyElement {
        let c = t.colors;
        let items = self.all_places(current);
        let mut lines: Vec<AnyElement> = Vec::new();
        for item in items.iter() {
            let Some(place) = item.place.clone() else {
                lines.push(
                    div()
                        .pt(px(t.spacing.md))
                        .pb(px(t.spacing.xxs))
                        .px(px(t.spacing.sm))
                        .text_size(px(t.typography.body))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c.text_muted)
                        .child(SharedString::from(item.label.clone()))
                        .into_any_element(),
                );
                continue;
            };
            let on = place == *current;

            // The padding is the inner line's: the press sets the outer one for its ring.
            let line = div()
                .id(SharedString::from(format!("all-where-{}", place.id())))
                .rounded(px(t.radii.control))
                .text_size(px(t.typography.label))
                .when(on, |line| {
                    line.bg(c.control_bg_selected)
                        .text_color(c.text_strong)
                        .font_weight(FontWeight::SEMIBOLD)
                })
                .when(!on, |line| {
                    line.text_color(c.text)
                        .hover(move |style| style.bg(c.control_bg_hover))
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(t.spacing.xs))
                        .min_h(px(t.spacing.control_height_sm))
                        .pl(px(t.spacing.sm + item.depth as f32 * t.spacing.md))
                        .pr(px(t.spacing.sm))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .ellipsis()
                                .child(SharedString::from(item.label.clone())),
                        ),
                );
            lines.push(
                press(line, t, cx, move |shell, _, cx| {
                    shell.all_go(place.clone(), cx)
                })
                .into_any_element(),
            );
        }
        div()
            .id("all-where")
            .size_full()
            .child(
                ScrollArea::new("all-where-scroll").size_full().child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .p(px(t.spacing.sm))
                        .children(lines),
                ),
            )
            .into_any_element()
    }

    /// The head of the centre: what the place is, how many settings it holds.
    fn all_centre_head(&self, t: &Tokens, title: &str, detail: Option<String>) -> gpui::Div {
        div()
            .flex()
            .items_baseline()
            .gap(px(t.spacing.sm))
            .child(
                div()
                    .min_w_0()
                    .ellipsis()
                    .text_size(px(t.typography.base))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.colors.text_strong)
                    .child(SharedString::from(title.to_owned())),
            )
            .children(detail.map(|detail| {
                div()
                    .flex_none()
                    .text_size(px(t.typography.body))
                    .text_color(t.colors.text_muted)
                    .child(SharedString::from(detail))
            }))
    }

    /// The list of a place: its filter, then its rows, virtualized.
    fn all_list_pane(
        &mut self,
        t: &Tokens,
        place: &Place,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = t.colors;
        let filter = self.all_filter_field(cx);
        let text = filter.read(cx).value().to_owned();
        let built = self.all_built(place, &text);
        let count = all::count_rows(&built.rows);
        let title = self.settings.place_title(place);
        let head = div()
            .flex()
            .flex_col()
            .gap(px(t.spacing.sm))
            .px(px(t.spacing.md))
            .pt(px(t.spacing.md))
            .pb(px(t.spacing.sm))
            .child(self.all_centre_head(t, &title, Some(all::settings_words(count))))
            .child(filter);
        let body = if built.rows.is_empty() {
            div()
                .px(px(t.spacing.md))
                .py(px(t.spacing.lg))
                .text_size(px(t.typography.body))
                .text_color(c.text_muted)
                .child(all::NOTHING)
                .into_any_element()
        } else {
            let rows = built.rows.clone();
            let state = self.look.all.list.clone();
            let items = list(
                state.clone(),
                cx.processor(move |this, ix: usize, window, cx| match rows.get(ix) {
                    Some(row) => this.all_row(row, window, cx),
                    None => div().into_any_element(),
                }),
            )
            .size_full();
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(items)
                .child(ListScrollbar::new("all-list-scrollbar", state))
                .into_any_element()
        };
        div()
            .id("all-list")
            .size_full()
            .flex()
            .flex_col()
            .child(head)
            .child(body)
            .into_any_element()
    }

    /// One item of the list: a title, a configuration row, a Theme row.
    fn all_row(&mut self, row: &AllRow, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = tokens(cx);
        match row {
            AllRow::Group(title) => div()
                .px(px(t.spacing.md))
                .pt(px(t.spacing.md))
                .pb(px(t.spacing.xxs))
                .text_size(px(t.typography.label))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.colors.text_muted)
                .child(SharedString::from(title.clone()))
                .into_any_element(),
            AllRow::Config(row) => self.all_config_line(&t, row, cx),
            AllRow::Theme(line) => self.all_theme_line(&t, line, window, cx),
        }
    }

    /// The frame of a row of the list: a press selects it, the selected one is lit.
    fn all_line_frame(
        &self,
        t: &Tokens,
        id: &str,
        inner: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = t.colors;
        let focused = self
            .look
            .all
            .open
            .as_ref()
            .is_some_and(|open| open.focus.as_deref() == Some(id));
        let key = id.to_owned();
        div()
            .id(SharedString::from(format!("all-row-{id}")))
            .w_full()
            .px(px(t.spacing.md))
            .when(focused, |row| row.bg(alpha_hsla(c.primary_500, 0.12)))
            .when(!focused, |row| {
                row.hover(move |style| style.bg(c.control_bg_hover))
            })
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |shell, _, _, cx| shell.all_focus(&key, cx)),
            )
            .child(inner)
            .into_any_element()
    }

    /// A configuration row: the page's own, with its control and its `Reset`.
    fn all_config_line(&mut self, t: &Tokens, row: &PageRow, cx: &mut Context<Self>) -> AnyElement {
        let ctx = RowCtx {
            id: format!("all-{}", super::super::options::target_slug(&row.target)),
            target: row.target.clone(),
            // The controls of the pages, in the same column of the row: the cards of the old pages
            // did not fit it, and a choice with sentences came out one letter wide (owner's review
            // of 26 Nov).
            compact: true,
        };
        let inner = self.opt_field_row(t, &ctx, &row.row, cx);
        self.all_line_frame(t, &row.row.field.id, inner, cx)
    }

    /// A Theme row: the mark, the label and, for a setting that does nothing here, the short reason,
    /// then the Look face's control. The description of the setting is the pane's (`Why this value`),
    /// which also holds the registry id: the list stays scannable.
    fn all_theme_line(
        &mut self,
        t: &Tokens,
        line: &EveryRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = t.colors;
        let row = &line.row;
        let dead = row.dead.is_some();
        let help: Option<String> = row.dead.as_ref().map(|reason| reason.words());
        let label = div()
            .flex_1()
            .min_w_0()
            .when(row.tiers.is_some(), |label| {
                label.min_w(px(super::tiers_view::LABEL_MIN))
            })
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(
                div()
                    .min_w_0()
                    .ellipsis()
                    .text_size(px(t.typography.label))
                    .text_color(if dead { c.text_muted } else { c.text })
                    .child(SharedString::from(row.label.clone())),
            )
            .children(help.map(|help| {
                div()
                    .min_w_0()
                    .text_size(px(t.typography.body))
                    .line_height(relative(1.3))
                    .text_color(c.text_muted)
                    .child(SharedString::from(help))
            }));
        // A set lays its chips under the label, across the row.
        let chips = super::row_view::is_set(row);
        let head = div()
            .flex()
            .items_center()
            .gap(px(layout::GAP))
            .min_h(px(layout::MIN_HEIGHT))
            .py(px(t.spacing.xs))
            .child(mark_slot(row.mark, t))
            .child(label);
        let (head, under) = if chips {
            let control = self.look_control_filling(row, None, window, cx);
            (
                head,
                Some(super::row_view::chips_line(control).pb(px(t.spacing.sm))),
            )
        } else {
            let control = self.look_row_control(row, false, None, None, window, cx);
            (head.child(control.cell()), None)
        };
        let inner = div()
            .w_full()
            .flex()
            .flex_col()
            .border_b_1()
            .border_color(c.border_subtle)
            .when(dead, |row| row.opacity(0.6))
            .child(head)
            .children(under)
            .into_any_element();
        self.all_line_frame(t, &row.id, inner, cx)
    }

    // -- Why this value ---------------------------------------------------------------------------

    /// The panel of the right: the stack of the selected row.
    fn all_why_pane(&mut self, t: &Tokens, open: &AllOpen, cx: &mut Context<Self>) -> AnyElement {
        let c = t.colors;
        let place = Self::all_reading_place(open).filter(|place| place.selection().is_some());
        let why = open
            .focus
            .as_deref()
            .zip(place.as_ref())
            .and_then(|(focus, place)| self.all_why(place, focus));
        // In `Your changes` the pane also says where the change is, and leads there.
        let change = (open.place == Place::Changes)
            .then(|| {
                let focus = open.focus.as_deref()?;
                let wanted = open.focus_place.as_ref()?;
                self.your_changes()
                    .changes
                    .iter()
                    .find(|change| change.id == focus && Place::of_change(change) == *wanted)
                    .cloned()
            })
            .flatten();
        let mut panel = div()
            .flex()
            .flex_col()
            .gap(px(t.spacing.sm))
            .p(px(t.spacing.md));
        match why {
            // A change of the configuration has no stack here: what it is, and what gloof ships.
            None if change.is_some() => {
                let change = change.as_ref().expect("checked above");
                let fact = |label: &'static str, value: &ReadableValue| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(t.spacing.md))
                        .child(
                            div()
                                .flex_none()
                                .w(px(88.))
                                .text_size(px(t.typography.body))
                                .text_color(c.text_muted)
                                .child(label),
                        )
                        .child(value_line(t, Some(value), 1.))
                };
                panel = panel
                    .child(
                        div()
                            .text_size(px(t.typography.base))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.text_strong)
                            .child(SharedString::from(change.setting.clone())),
                    )
                    .children(change.at.as_ref().map(|at| {
                        div()
                            .text_size(px(t.typography.body))
                            .text_color(c.text_muted)
                            .child(SharedString::from(at.clone()))
                    }))
                    .child(fact("Now", &change.value))
                    .child(fact("gloof ships", &change.shipped));
            }
            None => {
                panel = panel
                    .child(
                        div()
                            .text_size(px(t.typography.label))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.text_strong)
                            .child(all::WHY_TITLE),
                    )
                    .child(
                        div()
                            .text_size(px(t.typography.body))
                            .line_height(relative(1.35))
                            .text_color(c.text_muted)
                            .child(all::WHY_EMPTY),
                    );
            }
            Some(why) => {
                // The window of the row, as everywhere: its blocks, then the layers as the
                // last of them. The registry id stays under it, muted: a click copies it.
                let source = self.all_row_source(place.as_ref(), open.focus.as_deref());
                let window = self.row_window_all(&why, source, cx);
                let id = why.id.clone();
                panel = panel.child(window).child(
                    div()
                        .id("all-why-id")
                        .pt(px(t.spacing.sm))
                        .cursor_pointer()
                        .font_family(t.typography.mono.clone())
                        .text_size(px(t.typography.body))
                        .text_color(c.text_faint)
                        .hover(move |style| style.text_color(c.text_muted))
                        .tooltip(tooltip_text("Copy its id"))
                        .on_click(cx.listener(move |shell, _, _, cx| shell.look_copy_key(&id, cx)))
                        .child(SharedString::from(why.id.clone())),
                );
            }
        }
        // `Open in dock-right`: the place that lists the change, the change selected there.
        if let (Some(change), Some(place)) = (change, open.focus_place.clone()) {
            let label = format!("Open in {}", self.settings.place_title(&place));
            panel = panel.child(
                div().flex().pt(px(t.spacing.sm)).child(press(
                    div()
                        .id("all-why-open-line")
                        .flex()
                        .items_center()
                        .gap(px(t.spacing.xs))
                        .child(
                            icon(Icon::External, px(12.))
                                .text_color(loof_gpui_kit::link::colors(t).rest),
                        )
                        .child(word("all-why-open", &label, t)),
                    t,
                    cx,
                    move |shell, _, cx| {
                        shell.all_go(place.clone(), cx);
                        shell.all_focus(&change.id, cx);
                    },
                )),
            );
        }
        div()
            .id("all-why")
            .size_full()
            .child(ScrollArea::new("all-why-scroll").size_full().child(panel))
            .into_any_element()
    }

    /// What the window of the focused row is rebuilt from: its configuration row, or its Theme row at
    /// the place being read. `None` for a line that has no row of the model.
    fn all_row_source(
        &mut self,
        place: Option<&Place>,
        focus: Option<&str>,
    ) -> Option<super::super::row_window::real::RowSource> {
        use super::super::row_window::real::RowSource;
        let focus = focus?;
        if let Some(row) = self.all_config_row(focus) {
            return Some(RowSource::Config {
                key: row.row.field.key.clone(),
                target: row.target,
            });
        }
        let selection = place?.selection()?;
        let input = self.settings.look_input_at(&selection);
        let row = loof_settings_model::theme_editor::look::build_veil_row(&input, focus)
            .or_else(|| loof_settings_model::theme_editor::look::build_row(&input, focus))?;
        drop(input);
        Some(RowSource::Look {
            keys: loof_settings_model::inherit_mark::row_keys(&row),
            id: focus.to_owned(),
            selection,
        })
    }

    // -- Your changes -----------------------------------------------------------------------------

    /// `Your changes` on this screen: every setting that differs from what gloof ships, grouped
    /// `By object` or `By layer`, with `Reset everything`.
    fn all_changes_pane(
        &mut self,
        t: &Tokens,
        grouping: Grouping,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let changes = self.your_changes();
        let switch = |key: &'static str, label: &'static str, mine: Grouping| {
            Button::new(key, label)
                .small()
                .selected(grouping == mine)
                .on_click({
                    let entity = cx.entity();
                    move |_, cx| {
                        entity.update(cx, |shell, cx| {
                            if let Some(open) = &mut shell.look.all.open {
                                open.grouping = mine;
                            }
                            cx.notify();
                        })
                    }
                })
        };
        let mut head = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(t.spacing.sm))
            .child(self.all_centre_head(t, "Your changes", None).flex_1())
            .child(switch(
                "all-changes-by-object",
                "By object",
                Grouping::ByObject,
            ))
            .child(switch(
                "all-changes-by-layer",
                "By layer",
                Grouping::ByLayer,
            ));
        if !changes.is_empty() {
            head = head.child(
                Button::new("all-changes-reset-all", "Reset everything")
                    .small()
                    .on_click({
                        let entity = cx.entity();
                        move |_, cx| entity.update(cx, |shell, cx| shell.open_reset_sheet(cx))
                    }),
            );
        }
        let mut lines: Vec<AnyElement> = Vec::new();
        if changes.is_empty() {
            lines.push(
                div()
                    .text_size(px(t.typography.body))
                    .text_color(t.colors.text_muted)
                    .child(SharedString::from(format!(
                        "Nothing yet. Everything comes from the {} theme as it ships.",
                        changes.theme_name
                    )))
                    .into_any_element(),
            );
        }
        let groups: Vec<(String, Vec<Change>)> = match grouping {
            Grouping::ByObject => changes
                .groups()
                .into_iter()
                .map(|(title, lines)| (title.to_owned(), lines.into_iter().cloned().collect()))
                .collect(),
            Grouping::ByLayer => self
                .settings
                .changes_by_layer(&changes)
                .into_iter()
                .map(|(title, lines)| (title, lines.into_iter().cloned().collect()))
                .collect(),
        };
        let mut index = 0usize;
        for (title, group) in groups {
            lines.push(
                div()
                    .pt(px(t.spacing.md))
                    .pb(px(t.spacing.xxs))
                    .text_size(px(t.typography.label))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.colors.text_muted)
                    .child(SharedString::from(title.clone()))
                    .into_any_element(),
            );
            // The values of the own look of an object hang under one line, `Own look`: the
            // same parent as in `Review before saving`. Grouped by layer, the heading is the parent.
            let (own, plain): (Vec<&Change>, Vec<&Change>) = group
                .iter()
                .partition(|change| grouping == Grouping::ByObject && change.in_own_look());
            for change in plain {
                lines.push(self.look_change_line(t, change, ("all-change", index), cx));
                index += 1;
            }
            if own.is_empty() {
                continue;
            }
            let flipped = self
                .look
                .all
                .open
                .as_ref()
                .is_some_and(|open| open.flipped.contains(&title));
            let unfolded = !flipped;
            let c = t.colors;
            let count = if own.len() == 1 {
                "1 value".to_owned()
            } else {
                format!("{} values", own.len())
            };
            let key = title.clone();
            lines.push(
                activatable_row(
                    div()
                        .id(("all-own-look", index))
                        .flex()
                        .items_center()
                        .gap(px(layout::GAP))
                        .min_h(px(layout::MIN_HEIGHT))
                        .border_1()
                        .border_color(gpui::transparent_black())
                        .rounded(px(t.radii.sm))
                        .hover(move |row| row.bg(c.control_bg_hover))
                        .child(
                            div()
                                .flex_none()
                                .w(px(layout::MARK))
                                .flex()
                                .justify_center()
                                .child(
                                    icon(
                                        if unfolded {
                                            Icon::ChevronDown
                                        } else {
                                            Icon::ChevronRight
                                        },
                                        px(12.),
                                    )
                                    .text_color(c.text_muted),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(t.typography.label))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(c.text_strong)
                                .child(OWN_LOOK),
                        )
                        .child(
                            div()
                                .text_size(px(t.typography.body))
                                .text_color(c.text_muted)
                                .child(SharedString::from(count)),
                        ),
                    t,
                    {
                        let entity = cx.entity();
                        move |_, cx| {
                            let key = key.clone();
                            entity.update(cx, |shell, cx| shell.all_flip_own_look(key, cx));
                        }
                    },
                )
                .into_any_element(),
            );
            if unfolded {
                let mut children = Vec::new();
                for change in own {
                    children.push(self.look_change_line(t, change, ("all-change", index), cx));
                    index += 1;
                }
                lines.push(
                    div()
                        .flex()
                        .flex_col()
                        .ml(px(layout::MARK / 2.))
                        .pl(px(t.spacing.md))
                        .border_l_1()
                        .border_color(c.border)
                        .children(children)
                        .into_any_element(),
                );
            }
        }
        div()
            .id("all-changes")
            .size_full()
            .child(
                ScrollArea::new("all-changes-scroll").size_full().child(
                    div()
                        .flex()
                        .flex_col()
                        .p(px(t.spacing.md))
                        .child(head)
                        .children(lines),
                ),
            )
            .into_any_element()
    }

    /// A line of `Your changes`: the mark of an unsaved change, the setting and where it is, its value,
    /// what gloof ships and `Reset`. A press selects the setting in its place.
    pub(crate) fn look_change_line(
        &mut self,
        t: &Tokens,
        change: &Change,
        id: (&'static str, usize),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = t.colors;
        let mark = if change.unsaved {
            RowMark::Unsaved
        } else {
            RowMark::Changed
        };
        let (open, reset) = (change.clone(), change.clone());
        let selected = self.look.all.open.as_ref().is_some_and(|all| {
            all.place == Place::Changes
                && all.focus.as_deref() == Some(change.id.as_str())
                && all.focus_place.as_ref() == Some(&Place::of_change(change))
        });
        let reset = word(
            SharedString::from(format!("{}-reset-{}", id.0, id.1)),
            "Reset",
            t,
        )
        .tooltip(tooltip_text(format!(
            "Back to what gloof ships: {}",
            change.shipped.text
        )))
        .on_click(cx.listener(move |shell, _, _, cx| {
            cx.stop_propagation();
            shell.your_change_reset(&reset, cx);
        }));
        let label = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .gap(px(t.spacing.xs))
                    .text_size(px(t.typography.label))
                    // The path tells two settings of the same name apart.
                    .children((!change.path.is_empty()).then(|| {
                        div()
                            .flex_shrink()
                            .min_w_0()
                            .ellipsis()
                            .text_color(c.text_muted)
                            .child(SharedString::from(format!("{} \u{203a}", change.path)))
                    }))
                    .child(
                        div()
                            .flex_none()
                            .text_color(c.text)
                            .child(SharedString::from(change.setting.clone())),
                    ),
            )
            .children(change.at.as_ref().map(|at| {
                div()
                    .min_w_0()
                    .ellipsis()
                    .text_size(px(t.typography.body))
                    .text_color(c.text_muted)
                    .child(SharedString::from(at.clone()))
            }));
        div()
            .id(id)
            .flex()
            .items_center()
            .gap(px(layout::GAP))
            .min_h(px(layout::MIN_HEIGHT))
            .border_b_1()
            .border_color(c.border_subtle)
            .cursor_pointer()
            .when(selected, |row| row.bg(c.control_bg_selected))
            .hover(move |row| row.bg(c.control_bg_hover))
            // On the Theme page a press goes to the setting's page; in `All settings` it selects the
            // change where it is listed, and the pane tells its value.
            .on_click(cx.listener(move |shell, _, window, cx| {
                if shell.all_is_open() {
                    shell.all_focus_change(&open, cx);
                } else {
                    shell.your_change_open(&open, window, cx);
                }
            }))
            .child(mark_slot(mark, t))
            .child(label)
            .child(value_of(t, Some(&change.value)))
            .child(
                div()
                    .flex_none()
                    .text_size(px(t.typography.body))
                    .text_color(c.text_muted)
                    .child(SharedString::from(format!(
                        "gloof: {}",
                        change.shipped.text
                    ))),
            )
            .child(reset)
            .into_any_element()
    }

    // -- Layers -----------------------------------------------------------------------------------

    /// `Layers`: the stack in order, the Theme first, each source
    /// with its kind, what it writes, its switch, its content, its moves, `Export` and `Delete`. The
    /// only place the word is said.
    fn all_layers_pane(
        &mut self,
        t: &Tokens,
        open: &AllOpen,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = t.colors;
        let lines = self.settings.layers_view();
        let mut rows: Vec<AnyElement> = vec![
            self.all_centre_head(t, "Layers", None).into_any_element(),
            div()
                .pb(px(t.spacing.sm))
                .text_size(px(t.typography.body))
                .text_color(c.text_muted)
                .child(LAYERS_SENTENCE)
                .into_any_element(),
        ];
        for (index, line) in lines.iter().enumerate() {
            rows.push(self.all_layer_line(t, index, line, open, cx));
        }
        let entity = cx.entity();
        let new = {
            let entity = entity.clone();
            Button::new("all-layers-new", "New layer")
                .small()
                .icon(Icon::Plus)
                .on_click(move |_, cx| {
                    entity.update(cx, |shell, cx| shell.composition_new_layer(cx))
                })
        };
        // What the Library's `Layers` tab did for them: a layer file comes in here.
        let import = Button::new("all-layers-import", "Import a layer")
            .small()
            .icon(Icon::Download)
            .on_click(move |_, cx| {
                entity.update(cx, |shell, cx| shell.library_import(LibraryTab::Layers, cx))
            });
        rows.push(
            div()
                .flex()
                .flex_wrap()
                .gap(px(t.spacing.sm))
                .pt(px(t.spacing.md))
                .child(new)
                .child(import)
                .into_any_element(),
        );
        div()
            .id("all-layers")
            .size_full()
            .child(
                ScrollArea::new("all-layers-scroll")
                    .size_full()
                    .child(div().flex().flex_col().p(px(t.spacing.md)).children(rows)),
            )
            .into_any_element()
    }

    /// A source of `Layers`: its handle, the chevron and name with its kind, how many values, its
    /// switch and its three icons (edit, export, delete); unfolded, its values line by line, each
    /// with `Reset`. Dropping another layer on it gives that layer its place.
    fn all_layer_line(
        &mut self,
        t: &Tokens,
        index: usize,
        line: &all::LayerLine,
        open: &AllOpen,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = t.colors;
        let entity = cx.entity();
        let unfolded = open.unfolded.as_ref() == Some(&line.id);
        // The grip: a layer that can move is dragged by it, and moved by `Alt+Up` / `Alt+Down`.
        // The others keep its place, so that the names stay in one column.
        let movable = line.can_move_up || line.can_move_down;
        let grip = match &line.id {
            Some(id) if movable => {
                let (key_entity, key_id) = (entity.clone(), id.clone());
                let dragged = DraggedLayer {
                    id: id.clone(),
                    name: SharedString::from(line.name.clone()),
                };
                focus_ring(
                    div()
                        .id(SharedString::from(format!("all-layer-grip-{id}")))
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .w(px(t.spacing.xl))
                        .h(px(t.spacing.control_height_sm))
                        .border_1()
                        .border_color(gpui::transparent_black())
                        .rounded(px(t.radii.sm))
                        .cursor_grab()
                        .hover(move |grip| grip.bg(c.control_bg_hover))
                        .tooltip(tooltip_text("Drag to reorder"))
                        .tab_index(0)
                        .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
                        .on_key_down(move |event, _, cx| {
                            let modifiers = &event.keystroke.modifiers;
                            if !modifiers.alt || modifiers.control || modifiers.platform {
                                return;
                            }
                            let up = match event.keystroke.key.as_str() {
                                key::UP => true,
                                key::DOWN => false,
                                _ => return,
                            };
                            let id = key_id.clone();
                            key_entity.update(cx, |shell, cx| {
                                shell.all_move_layer(&id, LayerMove::Step(up), cx)
                            });
                            cx.stop_propagation();
                        }),
                    t,
                )
                .child(icon(Icon::Grip, px(CHEVRON)).text_color(c.text_muted))
                .into_any_element()
            }
            _ => div().flex_none().w(px(t.spacing.xl)).into_any_element(),
        };
        let switch = match (line.enabled, &line.id) {
            (Some(on), Some(id)) => {
                let (entity, id) = (entity.clone(), id.clone());
                Switch::new(SharedString::from(format!("all-layer-on-{id}")), on)
                    .compact()
                    .on_toggle(move |on, _, cx| {
                        let id = id.clone();
                        entity.update(cx, |shell, cx| {
                            if shell.settings.switch_layer(&id, on) {
                                shell.changed(cx);
                            }
                            cx.notify();
                        });
                    })
                    .into_any_element()
            }
            _ => div().w(px(t.spacing.xxl)).into_any_element(),
        };
        let name = {
            div()
                .id(("all-layer-name", index))
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .min_w_0()
                        .ellipsis()
                        .text_size(px(t.typography.label))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if line.enabled == Some(false) {
                            c.text_muted
                        } else {
                            c.text_strong
                        })
                        .child(SharedString::from(line.name.clone())),
                )
                .child(
                    div()
                        .text_size(px(t.typography.body))
                        .text_color(c.text_muted)
                        // Off is the switch's to say (design review of 5 Dec).
                        .child(SharedString::from(line.kind.words())),
                )
        };
        // The whole title line (the chevron at its start and the name) unfolds the values.
        let fold = {
            let id = line.id.clone();
            let entity = entity.clone();
            activatable_row(
                div()
                    .id(SharedString::from(format!("all-layer-fold-{index}")))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(CHEVRON_GAP))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .rounded(px(t.radii.sm))
                    .child(
                        icon(
                            if unfolded {
                                Icon::ChevronDown
                            } else {
                                Icon::ChevronRight
                            },
                            px(CHEVRON),
                        )
                        .flex_none()
                        .text_color(c.text_muted),
                    )
                    .child(name),
                t,
                move |_, cx| {
                    let id = id.clone();
                    entity.update(cx, |shell, cx| {
                        if let Some(open) = &mut shell.look.all.open {
                            open.unfolded = if open.unfolded.as_ref() == Some(&id) {
                                None
                            } else {
                                Some(id)
                            };
                        }
                        cx.notify();
                    })
                },
            )
        };
        // What acts on the layer stays outside the title. A column of three icons that the Theme
        // shares (it only exports), so that the switches and the names line up.
        let slot = || div().flex_none().w(px(t.spacing.control_height_sm));
        let edit = match &line.id {
            Some(id) => {
                let (entity, id) = (entity.clone(), id.clone());
                Button::icon_button(
                    SharedString::from(format!("all-layer-edit-{index}")),
                    Icon::Edit,
                )
                .small()
                .ghost()
                .tooltip("Rename or change where it applies")
                .on_click(move |_, cx| {
                    let id = id.clone();
                    entity.update(cx, |shell, cx| shell.look_open_sheet(&id, cx))
                })
                .into_any_element()
            }
            None => slot().into_any_element(),
        };
        let export = {
            let export_id = match &line.id {
                Some(id) => Some((LibraryTab::Layers, id.clone())),
                None => self
                    .settings
                    .active_theme_id()
                    .map(|id| (LibraryTab::Themes, id.to_owned())),
            };
            let entity = entity.clone();
            let button = Button::icon_button(
                SharedString::from(format!("all-layer-export-{index}")),
                Icon::Upload,
            )
            .small()
            .ghost()
            .disabled(!line.exportable)
            .on_click(move |_, cx| {
                if let Some((tab, id)) = export_id.clone() {
                    entity.update(cx, |shell, cx| {
                        shell.library_export(
                            tab,
                            &id,
                            crate::library::actions::ExportTarget::Prompt,
                            cx,
                        )
                    });
                }
            });
            if line.exportable {
                button.tooltip("Export").into_any_element()
            } else {
                div()
                    .id(("all-layer-export-wrap", index))
                    .tooltip(tooltip_text("Save first: it is not in the Library yet."))
                    .child(button)
                    .into_any_element()
            }
        };
        // `Delete`, like every other deletion: the first press arms it, the second does it.
        let delete = match &line.id {
            Some(id) => {
                let armed = open.armed.as_deref() == Some(id.as_str());
                let (entity, id) = (entity.clone(), id.clone());
                let tip = if armed {
                    format!("Press again to delete {}", line.name)
                } else {
                    match line.kind {
                        LayerKind::AddOn => "Takes it off your desktop. It stays in the Library.",
                        _ => "Its values go. Discard brings them back until you save.",
                    }
                    .to_owned()
                };
                let button = Button::icon_button(
                    SharedString::from(format!("all-layer-delete-{id}")),
                    Icon::Trash,
                )
                .small()
                .tooltip(tip)
                .on_click(move |_, cx| {
                    let id = id.clone();
                    entity.update(cx, |shell, cx| shell.all_delete_layer(&id, cx))
                });
                if armed {
                    button.danger().error(true).into_any_element()
                } else {
                    button.ghost().into_any_element()
                }
            }
            None => slot().into_any_element(),
        };
        let head = div()
            .flex()
            .items_center()
            .gap(px(t.spacing.sm))
            .child(grip)
            .child(fold)
            .child(
                div()
                    .flex_none()
                    .min_w(px(t.spacing.xxl * 1.5))
                    .text_right()
                    .text_size(px(t.typography.body))
                    .text_color(c.text_muted)
                    // The Theme is all the values: a count says nothing of it.
                    .children(
                        line.id
                            .is_some()
                            .then(|| SharedString::from(all::values_words(line.values))),
                    ),
            )
            .child(switch)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .child(edit)
                    .child(export)
                    .child(delete),
            );
        // What the lines under the title start at: the text of the name, or further right.
        let indent = t.spacing.xl + t.spacing.sm + RING + CHEVRON + CHEVRON_GAP;
        // The update of a Theme or a layer that waits: its mark, as the Library shows it.
        let mark = match &line.id {
            Some(id) => self.composition_update_mark(id, &line.name, cx),
            None => self
                .settings
                .active_theme_id()
                .map(str::to_owned)
                .and_then(|id| self.composition_update_mark(&id, &line.name, cx)),
        };
        let content = unfolded.then(|| self.all_layer_content(t, line.id.as_deref(), indent, cx));
        let primary = c.primary_400;
        let drop_entity = entity.clone();
        div()
            .id(("all-layer", index))
            .flex()
            .flex_col()
            .gap(px(t.spacing.xs))
            .py(px(t.spacing.sm))
            .border_b_1()
            .border_color(c.border_subtle)
            // The place of a layer is the one of the line it is dropped on.
            .when(line.id.is_some(), |row| {
                row.drag_over::<DraggedLayer>(move |row, _, _, _| row.border_color(primary))
                    .on_drop(move |dragged: &DraggedLayer, _, cx| {
                        let id = dragged.id.clone();
                        // The Theme is the first line: the layers start under it.
                        let to = LayerMove::To(index.saturating_sub(1));
                        drop_entity.update(cx, |shell, cx| shell.all_move_layer(&id, to, cx));
                    })
            })
            .child(head)
            .children(mark.map(|mark| div().pl(px(indent)).child(mark)))
            .children(content)
            .into_any_element()
    }

    /// The order of the layers: one step (`Alt+Up` / `Alt+Down` on the handle) or to a place (a
    /// layer dropped on a line).
    fn all_move_layer(&mut self, id: &str, to: LayerMove, cx: &mut Context<Self>) {
        if self.refuse_while_trying_on(cx) {
            return;
        }
        let moved = match to {
            LayerMove::Step(up) => self.settings.move_layer(id, up),
            LayerMove::To(place) => self.settings.move_layer_to(id, place),
        };
        if moved {
            self.changed(cx);
        }
        cx.notify();
    }

    /// `Delete` of a layer: the first press asks, the second deletes.
    pub(crate) fn all_delete_layer(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.refuse_while_trying_on(cx) {
            return;
        }
        let armed = self
            .look
            .all
            .open
            .as_ref()
            .is_some_and(|open| open.armed.as_deref() == Some(id));
        if !armed {
            if let Some(open) = &mut self.look.all.open {
                open.armed = Some(id.to_owned());
            }
            cx.notify();
            return;
        }
        if let Some(open) = &mut self.look.all.open {
            open.armed = None;
            if open.unfolded.as_ref() == Some(&Some(id.to_owned())) {
                open.unfolded = None;
            }
        }
        // A layer the composition does not list is only on the disk: `Delete` deletes it there, as
        // the `Layers` tab of the Library did, once asked here.
        if !self.settings.composition().lists_layer(id) {
            self.library.armed = Some((LibraryTab::Layers, id.to_owned()));
            self.library_delete(LibraryTab::Layers, id, cx);
            return;
        }
        if self.settings.delete_layer(id) {
            self.look.after = None;
            self.changed(cx);
        }
        cx.notify();
    }

    /// A value of a source was pressed: the pane tells where it comes from, as for a line of
    /// `Your changes`.
    pub(crate) fn all_focus_layer_value(
        &mut self,
        layer: Option<String>,
        key: &str,
        cx: &mut Context<Self>,
    ) {
        if let Some(open) = &mut self.look.all.open {
            open.focus = Some(key.to_owned());
            open.focus_place = Some(Place::of_key(key));
            open.focus_layer = Some(layer);
            cx.notify();
        }
    }

    /// The values a source writes, line by line, each with `Reset`; a press on one selects it, and
    /// the pane shows its `Why this value`. `indent`: where the lines start.
    fn all_layer_content(
        &mut self,
        t: &Tokens,
        id: Option<&str>,
        indent: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = t.colors;
        let content = self.settings.layer_content(id);
        let focus = self
            .look
            .all
            .open
            .as_ref()
            .and_then(|open| Some((open.focus.clone()?, open.focus_layer.clone()?)));
        let mut lines: Vec<AnyElement> = Vec::new();
        if content.is_empty() {
            lines.push(
                div()
                    .text_size(px(t.typography.body))
                    .text_color(c.text_muted)
                    .child("No value.")
                    .into_any_element(),
            );
        }
        for (index, line) in content.into_iter().enumerate() {
            let (layer, key) = (id.map(str::to_owned), line.key.clone());
            let selected = focus
                .as_ref()
                .is_some_and(|(focus, from)| *focus == line.key && from.as_deref() == id);
            let reset = press(
                action_with_icon(("all-layer-value-reset", index), Icon::Undo, "Reset", t),
                t,
                cx,
                {
                    let (layer, key) = (layer.clone(), key.clone());
                    move |shell, _, cx| {
                        // The line under it is not pressed with it.
                        cx.stop_propagation();
                        match shell.settings.reset_layer_value(layer.as_deref(), &key) {
                            Ok(()) => shell.changed(cx),
                            Err(refused) => shell.toast(ToastKind::Warning, refused.words(), cx),
                        }
                    }
                },
            );
            lines.push(
                div()
                    .id(("all-layer-value", index))
                    .flex()
                    .items_center()
                    .gap(px(t.spacing.sm))
                    .min_h(px(t.spacing.control_height_sm))
                    .cursor_pointer()
                    .when(selected, |row| row.bg(alpha_hsla(c.primary_500, 0.12)))
                    .when(!selected, |row| {
                        row.hover(move |style| style.bg(c.control_bg_hover))
                    })
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        shell.all_focus_layer_value(layer.clone(), &key, cx)
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .ellipsis()
                            .text_size(px(t.typography.body))
                            .text_color(c.text)
                            .child(SharedString::from(line.setting)),
                    )
                    .child(value_of(t, Some(&line.value)))
                    .child(reset)
                    .into_any_element(),
            );
        }
        div()
            .flex()
            .flex_col()
            .pl(px(indent))
            .children(lines)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{PaneLimits, Panes, Separator};

    /// The string literals of a source, outside its comments and its tests.
    fn literals(source: &str) -> Vec<&str> {
        let marker = ["#[cfg(", "test)]"].concat();
        source
            .split(marker.as_str())
            .next()
            .unwrap_or_default()
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .flat_map(|line| line.split('"').skip(1).step_by(2))
            .collect()
    }

    #[test]
    fn no_view_says_the_old_words_nor_add_on() {
        let views = [
            ("all_view.rs", include_str!("all_view.rs")),
            ("layer_ui.rs", include_str!("layer_ui.rs")),
            ("recipe_view.rs", include_str!("recipe_view.rs")),
            ("inspector.rs", include_str!("inspector.rs")),
            ("row_view.rs", include_str!("row_view.rs")),
            ("every_view.rs", include_str!("every_view.rs")),
            ("module_icons.rs", include_str!("module_icons.rs")),
            ("system_icons.rs", include_str!("system_icons.rs")),
            ("page.rs", include_str!("../options/page.rs")),
            ("rows.rs", include_str!("../options/rows.rs")),
            ("carve/mod.rs", include_str!("../mod.rs")),
            ("composition.rs", include_str!("../composition.rs")),
        ];
        let old = [
            "Composition",
            "Base Theme",
            "Foundations",
            "Essential settings",
            "Every value",
        ];
        for (name, source) in views {
            for literal in literals(source) {
                for word in old {
                    assert!(!literal.contains(word), "{name} says {word}: {literal:?}");
                }
                // The word is `layer` everywhere; `Add-on` is gone.
                assert!(
                    !literal.contains("Add-on") && !literal.contains("add-on"),
                    "{name} says add-on: {literal:?}"
                );
            }
        }
    }

    const LIMITS: PaneLimits = PaneLimits {
        tree: (138., 368.),
        why: (184., 552.),
        centre: 276.,
    };

    #[test]
    fn a_separator_follows_the_pointer_within_its_limits_and_leaves_the_centre_room() {
        let panes = Panes {
            tree: 184.,
            why: 328.,
        };
        // The tree follows the pointer, the other pane does not move.
        assert_eq!(
            panes.dragged(Separator::Tree, 250., 1_200., &LIMITS),
            Panes {
                tree: 250.,
                why: 328.
            }
        );
        // Never under its minimum, nor over its maximum.
        assert_eq!(
            panes.dragged(Separator::Tree, 20., 1_200., &LIMITS).tree,
            138.
        );
        assert_eq!(
            panes.dragged(Separator::Tree, 900., 2_400., &LIMITS).tree,
            368.
        );
        // `Why this value` is measured from the right edge.
        assert_eq!(
            panes.dragged(Separator::Why, 800., 1_200., &LIMITS),
            Panes {
                tree: 184.,
                why: 400.
            }
        );
        assert_eq!(
            panes.dragged(Separator::Why, 1_190., 1_200., &LIMITS).why,
            184.
        );
        // In a narrow window the centre keeps its minimum: 900 - 328 - 276 leaves 296 to the tree.
        assert_eq!(
            panes.dragged(Separator::Tree, 360., 900., &LIMITS).tree,
            296.
        );
        assert_eq!(panes.dragged(Separator::Why, 100., 900., &LIMITS).why, 440.);
    }

    #[test]
    fn remembered_widths_come_back_within_their_limits_and_a_bad_file_means_the_defaults() {
        let panes = Panes {
            tree: 240.,
            why: 300.,
        };
        assert_eq!(Panes::from_json(&panes.to_json()), Some(panes));
        let odd = Panes::from_json(&serde_json::json!({ "where": 5_000, "why": 10 })).unwrap();
        assert_eq!(
            odd.clamped(&LIMITS),
            Panes {
                tree: 368.,
                why: 184.
            }
        );
        for bad in [
            serde_json::json!(null),
            serde_json::json!({ "where": 200 }),
            serde_json::json!({ "where": "200", "why": 300 }),
            serde_json::json!({ "where": -1, "why": 300 }),
        ] {
            assert_eq!(Panes::from_json(&bad), None, "{bad}");
        }
    }
}
