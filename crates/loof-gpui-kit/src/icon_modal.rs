//! The icon modal: one modal for the icons of the desktop, shaped like the color
//! picker's (`color_picker/theme_list.rs`): 476 px wide, the choices on the left, what the choice
//! looks like on the right, a footer with the name and value of the choice, `OK` and `Cancel`.
//!
//! What it chooses is its *purpose* ([`IconPurpose`]): today an icon pack for every module (`Pack`);
//! the icon of one module is the purpose that comes next. The modal itself owns nothing the purpose
//! knows: the application hands it the rows, the rendering of what is shown and the footer, already
//! drawn in the colors it wants, and hears of the gestures through its handlers.
//!
//! ```text
//! ┌────────────────────────────┬──────────────────────┐
//! │ Icon packs  for every mod… │ Lucide on your modu… │
//! │ ✓ ▣ ◔ ✉  gloof     Default │ [ ▣  ▤  ▥  ◔  ◖  ✉ ] │
//! │   ▣ ◔ ✉  Lucide            │ Network              │
//! │ …                          │ [◔][◔][◔]…           │
//! │ Exceptions                 │                      │
//! │   ▣  CPU            Phosph │ ┌┈┐ Drawn by gloof   │
//! ├────────────────────────────┴──────────────────────┤
//! │ [▣|▣]  Foundations · Icons          [ OK ][Cancel] │
//! └───────────────────────────────────────────────────┘
//! ```
//!
//! **Nothing is written before OK.** A choice (a click, Space, an arrow) is *previewed*: the
//! application shows it on the desktop. Enter is OK, as in the picker; Escape, `Cancel` and a click
//! outside restore what the preview changed. The state of that exchange is [`IconSession`], which is
//! pure and tested without a window.
//!
//! The modal is a veil over its parent: place it as the last child of a container the size of the
//! window (like [`crate::dialog::Dialog`]).
//!
//! # Keyboard
//!
//! One Tab stop for the list (the chosen row); Up, Down, Home and End move the choice, and so
//! preview it; Enter chooses and confirms; Escape cancels. GPUI clicks the focused element on the
//! *release* of Enter and Space: a row has both a click and a key handler, so its click
//! ignores what the keyboard made.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Corner, ElementId, FocusHandle, FontWeight, IntoElement,
    ParentElement, Pixels, RenderOnce, SharedString, Window, anchored, deferred, div, img, point,
    prelude::*, px,
};

use crate::button::Button;
use crate::ellipsis::Ellipsis;
use crate::focus::{Cancel, FocusNext, FocusPrev};
use crate::icons::{Icon, icon};
use crate::interaction::{Axis, Step, is_key, key, step_index};
use crate::roving;
use crate::scroll_area::ScrollArea;
use crate::svg_image::svg_image;
use crate::tokens::{Tokens, tokens};

/// What the modal is choosing. The purpose names the columns; the application fills them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconPurpose {
    /// The icon pack of every module (the `Icons` decision of Foundations).
    Pack,
    /// The icon of one module: Foundations' pack, a pack of its own or a free icon. Drawn by
    /// [`crate::module_icon_modal::ModuleIconModal`], which has a search and a grid of its own.
    ModuleIcon,
}

impl IconPurpose {
    /// The title of the list, and the note beside it.
    pub fn list_title(self) -> (&'static str, &'static str) {
        match self {
            Self::Pack => ("Icon packs", "for every module"),
            Self::ModuleIcon => ("Icons", "for one module"),
        }
    }
}

/// How a closed session ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Closed {
    /// OK on the choice the modal opened with: nothing to write, and the preview shows what it did
    /// before (the application restores it).
    Unchanged,
    /// OK on another choice: the id to write.
    Chosen(String),
}

/// The state of an open modal, without the window: the choice the modal opened with, the choice in
/// progress and the row under the pointer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconSession {
    start: String,
    selected: String,
    hovered: Option<String>,
}

impl IconSession {
    /// Opens on `start`, which is also the choice in progress.
    pub fn open(start: impl Into<String>) -> Self {
        let start = start.into();
        Self {
            selected: start.clone(),
            start,
            hovered: None,
        }
    }

    /// The choice the modal opened with: the *before* of the footer.
    pub fn start(&self) -> &str {
        &self.start
    }

    /// The choice in progress: the *now* of the footer, and what the desktop previews.
    pub fn selected(&self) -> &str {
        &self.selected
    }

    /// What the right column shows: the row under the pointer, otherwise the choice.
    pub fn shown(&self) -> &str {
        self.hovered.as_deref().unwrap_or(&self.selected)
    }

    /// The choice differs from the one the modal opened with: the desktop shows a preview.
    pub fn is_previewing(&self) -> bool {
        self.selected != self.start
    }

    /// Chooses `id`. `true` when the choice moved, so the preview must follow.
    pub fn choose(&mut self, id: &str) -> bool {
        if self.selected == id {
            return false;
        }
        self.selected = id.to_owned();
        true
    }

    /// The pointer entered (`on`) or left the row `id`. A leave only clears its own row: moving from
    /// one row to the next, GPUI may deliver the enter of the next before the leave of the previous,
    /// which cleared the next one and flashed back to the choice.
    pub fn hover(&mut self, id: &str, on: bool) {
        if on {
            self.hovered = Some(id.to_owned());
        } else if self.hovered.as_deref() == Some(id) {
            self.hovered = None;
        }
    }

    /// The choice after moving by `step` among `ids` (the chooseable rows, in order). It does not
    /// wrap around; `None` when it cannot move.
    pub fn stepped(&self, ids: &[String], step: Step) -> Option<String> {
        let enabled = vec![true; ids.len()];
        let current = ids.iter().position(|id| *id == self.selected);
        step_index(current, &enabled, step).map(|index| ids[index].clone())
    }

    /// OK: what to write. Nothing is written for the choice the modal opened with.
    pub fn ok(self) -> Closed {
        if self.is_previewing() {
            Closed::Chosen(self.selected)
        } else {
            Closed::Unchanged
        }
    }

    /// Cancel, Escape, a click outside: `true` when a preview is on the desktop and must be
    /// restored.
    pub fn cancel(self) -> bool {
        self.is_previewing()
    }
}

/// A drawing, ready to paint: an SVG body in `view_box` whose colors are resolved (`#rrggbb`; the
/// SVG rasterizer reads neither `currentColor` nor `var()`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconArt {
    pub body: SharedString,
    pub view_box: SharedString,
}

impl IconArt {
    pub fn new(body: impl Into<SharedString>, view_box: impl Into<SharedString>) -> Self {
        Self {
            body: body.into(),
            view_box: view_box.into(),
        }
    }

    /// The drawing at `side` logical px, rasterized at the window's scale (memoized).
    pub(crate) fn image(&self, side: f32, scale: f32) -> gpui::Img {
        img(svg_image(&self.body, &self.view_box, side, side, scale))
            .flex_none()
            .size(px(side))
    }
}

/// A chooseable row of the list.
#[derive(Clone, Debug, PartialEq)]
pub struct ModalRow {
    pub id: String,
    /// A few glyphs of the choice, before its name.
    pub glyphs: Vec<IconArt>,
    pub name: String,
    /// A word after the name: `Default`, or the state gloof draws for the pack (`<State> by gloof`).
    pub hint: Option<String>,
}

/// A row of a group that only tells (the exceptions): not chooseable.
#[derive(Clone, Debug, PartialEq)]
pub struct ModalNote {
    pub glyph: IconArt,
    pub name: String,
    pub value: String,
    /// What a click on the note hands to the application (the module the exception is of): the
    /// note then leads there. `None`: it only tells.
    pub goto: Option<String>,
}

/// A titled group of [`ModalNote`]s under the chooseable rows.
#[derive(Clone, Debug, PartialEq)]
pub struct ModalGroup {
    pub title: String,
    pub notes: Vec<ModalNote>,
}

/// One state of a module, in its cell.
#[derive(Clone, Debug, PartialEq)]
pub struct StateCell {
    pub art: IconArt,
    pub label: String,
    /// The pack does not draw it: gloof does, and the cell is circled in dots.
    pub fallback: bool,
}

/// A module and its states, under a title.
#[derive(Clone, Debug, PartialEq)]
pub struct StateRow {
    pub title: String,
    pub cells: Vec<StateCell>,
}

/// The right column: what the choice shown looks like.
#[derive(Clone, Debug, PartialEq)]
pub struct Rendering {
    pub title: String,
    pub note: String,
    /// The modules in a strip, as on the Bar.
    pub strip: Vec<IconArt>,
    pub states: Vec<StateRow>,
    /// Said under the states when some are drawn by the stand-in.
    pub legend: Option<String>,
}

/// The footer: the name and the value of the choice. No before and now, unlike the colour modal:
/// the right column already shows the result, and two glyphs of one icon look alike.
#[derive(Clone, Debug, PartialEq)]
pub struct ModalFooter {
    pub name: String,
    pub value: String,
}

type PickHandler = Rc<dyn Fn(&str, &mut Window, &mut App)>;
type HoverHandler = Rc<dyn Fn(&str, bool, &mut Window, &mut App)>;
type DoneHandler = Rc<dyn Fn(&mut Window, &mut App)>;

struct ModalFocus {
    /// The panel, the entry point of the focus and its home when a click lands on nothing.
    panel: FocusHandle,
    /// After the last control: Shift+Tab turns back here.
    end: FocusHandle,
    entered: Rc<Cell<bool>>,
}

/// The modal: veil, panel, trapped focus.
#[derive(IntoElement)]
pub struct IconModal {
    id: ElementId,
    purpose: IconPurpose,
    rows: Vec<ModalRow>,
    groups: Vec<ModalGroup>,
    selected: String,
    rendering: Rendering,
    footer: ModalFooter,
    on_pick: Option<PickHandler>,
    on_hover: Option<HoverHandler>,
    on_ok: Option<DoneHandler>,
    on_cancel: Option<DoneHandler>,
    on_goto: Option<PickHandler>,
    trigger: Option<Bounds<Pixels>>,
}

const WIDTH: f32 = 476.;
const LIST_WIDTH: f32 = 244.;
const BODY_HEIGHT: f32 = 336.;
const ROW_HEIGHT: f32 = 28.;
/// The footer (rule, padding, buttons) and the space between the trigger and the modal.
const FOOTER_HEIGHT: f32 = 1. + 10. + 28. + 10.;
const GAP: f32 = 4.;
/// Side of a glyph in a row, and in a state cell; the strip draws the Bar's 15.
const ROW_GLYPH: f32 = 12.;
const STATE_GLYPH: f32 = 15.;

impl IconModal {
    pub fn new(
        id: impl Into<ElementId>,
        purpose: IconPurpose,
        selected: impl Into<String>,
        rendering: Rendering,
        footer: ModalFooter,
    ) -> Self {
        Self {
            id: id.into(),
            purpose,
            rows: Vec::new(),
            groups: Vec::new(),
            selected: selected.into(),
            rendering,
            footer,
            on_pick: None,
            on_hover: None,
            on_ok: None,
            on_cancel: None,
            on_goto: None,
            trigger: None,
        }
    }

    /// A note with a destination is clicked: the application leads there (the exceptions go to the
    /// module's page).
    pub fn on_goto(mut self, handler: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_goto = Some(Rc::new(handler));
        self
    }

    /// Anchors the modal to its trigger, as the color picker is: under its right edge, above it when
    /// there is no room below. Without bounds (not measured yet) it is centered.
    pub fn anchored_to(mut self, trigger: Bounds<Pixels>) -> Self {
        self.trigger = (trigger.size.width > px(0.)).then_some(trigger);
        self
    }

    pub fn rows(mut self, rows: Vec<ModalRow>) -> Self {
        self.rows = rows;
        self
    }

    pub fn groups(mut self, groups: Vec<ModalGroup>) -> Self {
        self.groups = groups;
        self
    }

    /// A row is chosen (click, Space, an arrow, Enter before OK): preview it.
    pub fn on_pick(mut self, handler: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_pick = Some(Rc::new(handler));
        self
    }

    /// The pointer enters (`true`) or leaves (`false`) the row `id`: the right column follows. The
    /// leave of one row may come after the enter of the next: hand both to [`IconSession::hover`].
    pub fn on_hover(
        mut self,
        handler: impl Fn(&str, bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_hover = Some(Rc::new(handler));
        self
    }

    pub fn on_ok(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_ok = Some(Rc::new(handler));
        self
    }

    /// Cancel, Escape, a click outside.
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

impl RenderOnce for IconModal {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let scale = window.scale_factor();
        let id = self.id.clone();
        let focus =
            window.use_keyed_state::<ModalFocus>((id.clone(), "focus"), cx, |_, cx| ModalFocus {
                panel: cx.focus_handle().tab_index(0).tab_stop(false),
                end: cx.focus_handle().tab_index(0).tab_stop(false),
                entered: Rc::new(Cell::new(false)),
            });
        let (panel_focus, end_focus, entered) = {
            let state = focus.read(cx);
            (
                state.panel.clone(),
                state.end.clone(),
                state.entered.clone(),
            )
        };

        // ── The list: one Tab stop (the chosen row), arrows move the choice ─────────────────────
        let ids: Rc<Vec<String>> = Rc::new(self.rows.iter().map(|row| row.id.clone()).collect());
        let chosen = ids.iter().position(|row| *row == self.selected);
        let handles = Rc::new(roving::handles(
            (id.clone(), "rows"),
            ids.len(),
            chosen,
            window,
            cx,
        ));
        if !entered.replace(true) {
            // First display: the focus enters on the chosen row, once its handle is laid out.
            let target = handles
                .get(chosen.unwrap_or(0))
                .cloned()
                .unwrap_or_else(|| panel_focus.clone());
            window.on_next_frame(move |window, _| window.focus(&target));
        }

        let pick = self.on_pick.clone();
        let hover = self.on_hover.clone();
        let (ok, cancel) = (self.on_ok.clone(), self.on_cancel.clone());

        let mut list_children: Vec<AnyElement> = Vec::new();
        for (position, row) in self.rows.iter().enumerate() {
            let selected = row.id == self.selected;
            list_children.push(modal_row(
                (id.clone(), format!("row-{}", row.id)).into(),
                row,
                selected,
                position,
                RowWiring {
                    ids: ids.clone(),
                    handles: handles.clone(),
                    pick: pick.clone(),
                    hover: hover.clone(),
                    ok: ok.clone(),
                },
                scale,
                &t,
            ));
        }
        for group in &self.groups {
            list_children.push(group_title(&group.title, &t).into_any_element());
            for (index, note) in group.notes.iter().enumerate() {
                list_children.push(
                    note_row(
                        (id.clone(), format!("note-{index}")).into(),
                        note,
                        self.on_goto.clone(),
                        scale,
                        &t,
                    )
                    .into_any_element(),
                );
            }
        }
        let (title, note) = self.purpose.list_title();
        let list = ScrollArea::new((id.clone(), "scroll"))
            .unfocusable()
            .end_space(0.)
            .flex_1()
            .min_h_0()
            .children(list_children);
        let left = div()
            .flex_none()
            .w(px(LIST_WIDTH))
            .h_full()
            .flex()
            .flex_col()
            .gap(px(6.))
            .p(px(12.))
            .child(column_title(title, Some(note), &t))
            .child(list);

        // ── What the choice looks like ──────────────────────────────────────────────────────────
        let right = right_column(&self.rendering, scale, &t);

        // ── The footer ──────────────────────────────────────────────────────────────────────────
        let (ok_click, cancel_click) = (ok.clone(), cancel.clone());
        let footer = div()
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
                            .child(SharedString::from(self.footer.name.clone())),
                    )
                    .child(
                        div()
                            .ellipsis()
                            .font_family(t.typography.mono.clone())
                            .text_size(px(t.typography.caption))
                            .text_color(t.colors.text_muted)
                            .child(SharedString::from(self.footer.value.clone())),
                    ),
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
            );

        // ── The panel, trapped focus, Escape and Enter ──────────────────────────────────────────
        let (outside, escape, keys) = (cancel.clone(), cancel.clone(), cancel.clone());
        let enter = ok.clone();
        let (next_start, prev_start, trap_end) =
            (panel_focus.clone(), panel_focus.clone(), end_focus.clone());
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
            // A click outside the panel means Cancel.
            .on_mouse_down_out(move |_, window, cx| run(&outside, window, cx))
            // Escape: the action first (a text field would keep its own), then the key.
            .on_action(move |_: &Cancel, window, cx| {
                run(&escape, window, cx);
                cx.stop_propagation();
            })
            .on_key_down(move |event, window, cx| {
                let stroke = &event.keystroke;
                if is_key(stroke, key::ESCAPE) {
                    run(&keys, window, cx);
                    cx.stop_propagation();
                } else if is_key(stroke, key::ENTER) {
                    // Enter is OK, except where someone has taken it: the buttons and the rows.
                    run(&enter, window, cx);
                    cx.stop_propagation();
                }
            })
            // Tab loops within the panel.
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

/// What a row needs of its neighbours: the keyboard moves the choice among them.
struct RowWiring {
    ids: Rc<Vec<String>>,
    handles: Rc<Vec<FocusHandle>>,
    pick: Option<PickHandler>,
    hover: Option<HoverHandler>,
    ok: Option<DoneHandler>,
}

/// A chooseable row: check mark, glyphs, name, hint. A click or Space chooses it, Enter chooses it
/// then confirms, Up, Down, Home and End move the choice (and so preview it).
fn modal_row(
    id: ElementId,
    row: &ModalRow,
    selected: bool,
    position: usize,
    wiring: RowWiring,
    scale: f32,
    t: &Tokens,
) -> AnyElement {
    let RowWiring {
        ids,
        handles,
        pick,
        hover,
        ok,
    } = wiring;
    let key_id = row.id.clone();
    let click_id = row.id.clone();
    let hover_id = row.id.clone();
    let (click_pick, key_pick, nav_pick) = (pick.clone(), pick.clone(), pick);
    let (raised, text_strong) = (t.colors.raised, t.colors.text_strong);
    let focus_border = t.colors.primary_400;
    let handle = handles[position].clone();
    let nav_handles = handles.clone();
    div()
        .id(id)
        .track_focus(&handle)
        .flex()
        .items_center()
        .gap(px(8.))
        .flex_none()
        .w_full()
        .h(px(ROW_HEIGHT))
        .pl(px(8.))
        // Room on the right for the scrollbar, which sits on the edge of the area.
        .pr(px(14.))
        .border_1()
        .border_color(gpui::transparent_black())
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
        .focus(move |row| row.border_color(focus_border))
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
            // The release of Enter or Space clicks the focused row: the key handler did it.
            if event.is_keyboard() {
                return;
            }
            if let Some(pick) = &click_pick {
                pick(&click_id, window, cx);
            }
        })
        .on_key_down(move |event, window, cx| {
            let stroke = &event.keystroke;
            if is_key(stroke, key::ENTER) {
                if let Some(pick) = &key_pick {
                    pick(&key_id, window, cx);
                }
                run(&ok, window, cx);
                cx.stop_propagation();
            } else if is_key(stroke, key::SPACE) {
                if let Some(pick) = &key_pick {
                    pick(&key_id, window, cx);
                }
                cx.stop_propagation();
            } else if let Some(target) = roving::navigate(
                event,
                Axis::Vertical,
                Some(position),
                &vec![true; ids.len()],
                &nav_handles,
                window,
            ) {
                // The focus moved with the arrow: the choice follows it.
                if let (Some(pick), Some(id)) = (&nav_pick, ids.get(target)) {
                    pick(id, window, cx);
                }
                cx.stop_propagation();
            }
        })
        .into_any_element()
}

/// A row that tells and is not chosen: glyph, name, value.
fn note_row(
    id: ElementId,
    note: &ModalNote,
    goto: Option<PickHandler>,
    scale: f32,
    t: &Tokens,
) -> impl IntoElement {
    let target = note.goto.clone();
    let (raised, text_strong) = (t.colors.raised, t.colors.text_strong);
    let leads = target.is_some() && goto.is_some();
    div()
        .id(id)
        .when(leads, |row| {
            row.cursor_pointer()
                .hover(move |row| row.bg(raised).text_color(text_strong))
        })
        .on_click(move |event, window, cx| {
            // The release of Enter or Space clicks what holds the focus: a note takes no key.
            if event.is_keyboard() {
                return;
            }
            if let (Some(goto), Some(target)) = (&goto, &target) {
                goto(target, window, cx);
            }
        })
        .flex()
        .items_center()
        .gap(px(8.))
        .flex_none()
        .w_full()
        .h(px(ROW_HEIGHT))
        .pl(px(8.))
        .pr(px(14.))
        .text_size(px(t.typography.body))
        .text_color(t.colors.text)
        // The width of a row's check mark, so the glyphs line up with the rows above.
        .child(div().flex_none().w(px(12.)))
        .child(
            div()
                .flex_none()
                .flex()
                .child(note.glyph.image(ROW_GLYPH, scale)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .ellipsis()
                .child(SharedString::from(note.name.clone())),
        )
        .child(
            div()
                .flex_none()
                .text_size(px(t.typography.caption))
                .text_color(t.colors.text_muted)
                .child(SharedString::from(note.value.clone())),
        )
        .children(leads.then(|| icon(Icon::ChevronRight, px(12.)).text_color(t.colors.text_faint)))
}

fn right_column(rendering: &Rendering, scale: f32, t: &Tokens) -> AnyElement {
    let mut column = div()
        .id("icon-modal-rendering")
        .flex_1()
        .min_w_0()
        .h_full()
        // Eight modules and their states may outgrow the body: they scroll, never over the footer.
        .overflow_y_scroll()
        .p(px(12.))
        .border_l_1()
        .border_color(t.colors.border_subtle)
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(column_title(
            &rendering.title,
            Some(rendering.note.as_str()),
            t,
        ))
        .child(
            // The modules as the Bar draws them.
            div()
                .flex_none()
                .flex()
                .items_center()
                .justify_between()
                .h(px(36.))
                .px(px(8.))
                .rounded(px(t.radii.control))
                .bg(t.colors.bg)
                .text_color(t.colors.text)
                .children(
                    rendering
                        .strip
                        .iter()
                        .map(|art| art.image(STATE_GLYPH, scale)),
                ),
        );
    for row in &rendering.states {
        column = column
            .child(
                div()
                    .flex_none()
                    .mt(px(2.))
                    .text_size(px(t.typography.caption))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.colors.text_muted)
                    .child(SharedString::from(row.title.clone())),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_wrap()
                    // The nine conditions of Weather on one line: smaller cells past eight.
                    .gap(px(if row.cells.len() > 8 { 2. } else { 4. }))
                    .children(row.cells.iter().map(|cell| {
                        let side = if row.cells.len() > 8 { 20. } else { 22. };
                        state_cell(cell, side, scale, t)
                    })),
            );
    }
    if let Some(legend) = &rendering.legend {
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

/// A state of a module: side px (22, 20 in a long row), its drawing; circled in dots when the
/// stand-in draws it.
fn state_cell(cell: &StateCell, side: f32, scale: f32, t: &Tokens) -> impl IntoElement {
    div()
        .id(SharedString::from(format!("icon-state-{}", cell.label)))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(side))
        .border_1()
        .rounded(px(5.))
        .bg(t.colors.bg)
        .text_color(t.colors.text)
        .map(|cell_box| {
            if cell.fallback {
                cell_box
                    .border_dashed()
                    .border_color(t.colors.control_border_rest)
            } else {
                cell_box.border_color(gpui::transparent_black())
            }
        })
        .child(cell.art.image(STATE_GLYPH, scale))
}

/// The title of a column, with a discreet note.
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

fn group_title(title: &str, t: &Tokens) -> impl IntoElement {
    div()
        .flex_none()
        .px(px(8.))
        .pt(px(8.))
        .pb(px(3.))
        .text_size(px(t.typography.small))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.colors.text_muted)
        .child(SharedString::from(title.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids() -> Vec<String> {
        ["gloof", "lucide", "fluent", "phosphor"]
            .map(str::to_owned)
            .to_vec()
    }

    #[test]
    fn a_modal_opens_on_its_value_and_previews_nothing() {
        let session = IconSession::open("lucide");
        assert_eq!(session.start(), "lucide");
        assert_eq!(session.selected(), "lucide");
        assert!(!session.is_previewing());
        assert_eq!(session.clone().ok(), Closed::Unchanged);
        assert!(!session.cancel());
    }

    #[test]
    fn choosing_previews_and_ok_returns_the_choice() {
        let mut session = IconSession::open("lucide");
        assert!(session.choose("phosphor"));
        assert!(!session.choose("phosphor"), "the same choice moves nothing");
        assert!(session.is_previewing());
        assert_eq!(session.selected(), "phosphor");
        assert_eq!(session.start(), "lucide", "the before stays");
        assert_eq!(session.ok(), Closed::Chosen("phosphor".to_owned()));
    }

    #[test]
    fn cancel_restores_only_when_something_was_previewed() {
        let mut session = IconSession::open("gloof");
        assert!(!session.clone().cancel());
        session.choose("fluent");
        assert!(session.clone().cancel());
        // Back on the first choice: there is nothing left to restore, and OK writes nothing.
        session.choose("gloof");
        assert!(!session.is_previewing());
        assert_eq!(session.ok(), Closed::Unchanged);
    }

    #[test]
    fn the_right_column_follows_the_pointer_then_the_choice() {
        let mut session = IconSession::open("lucide");
        assert_eq!(session.shown(), "lucide");
        session.hover("fluent", true);
        assert_eq!(session.shown(), "fluent");
        assert_eq!(session.selected(), "lucide", "a hover chooses nothing");
        assert!(!session.is_previewing());
        session.hover("fluent", false);
        assert_eq!(session.shown(), "lucide");
        // From one row to the next, the enter of the next may come first: the late leave of the
        // previous row keeps the next one.
        session.hover("fluent", true);
        session.hover("phosphor", true);
        session.hover("fluent", false);
        assert_eq!(session.shown(), "phosphor");
        // In the other order too.
        session.hover("phosphor", false);
        session.hover("gloof", true);
        assert_eq!(session.shown(), "gloof");
    }

    #[test]
    fn the_arrows_step_through_the_rows_without_wrapping() {
        let ids = ids();
        let mut session = IconSession::open("gloof");
        assert_eq!(session.stepped(&ids, Step::Prev), None);
        assert_eq!(session.stepped(&ids, Step::Next).as_deref(), Some("lucide"));
        session.choose("phosphor");
        assert_eq!(session.stepped(&ids, Step::Next), None);
        assert_eq!(session.stepped(&ids, Step::First).as_deref(), Some("gloof"));
        assert_eq!(session.stepped(&ids, Step::Prev).as_deref(), Some("fluent"));
        assert_eq!(
            session.stepped(&ids, Step::Last).as_deref(),
            Some("phosphor")
        );
    }

    #[test]
    fn the_pack_purpose_names_its_columns() {
        assert_eq!(
            IconPurpose::Pack.list_title(),
            ("Icon packs", "for every module")
        );
    }
}
