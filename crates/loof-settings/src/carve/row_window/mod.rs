//! The window of a row, hosted in Settings: which row is open, pinned or only previewed,
//! and in which form. The words and the data are the model's ([`RowWindow`]), the drawing the kit's
//! ([`loof_gpui_kit::row_window`]); this module is the place and the gestures.
//!
//! ```text
//! pane (the extended window, by default)        floating (the only form of the compact window)
//! ┌────────────────────────┬────────────┐       ┌────────────────────────────┐
//! │ Shadow ●               │ Shadow  ⊟ ×│       │ Shadow ●                   │
//! │ Corner radius          │ …          │       │ ┌────────────┐ the pointer on the
//! └────────────────────────┴────────────┘       │ │ Shadow     │ target 0.4 s: a preview,
//!   a click opens it, a click on another         │ └────────────┘ a click pins it
//!   target makes it follow; hover does nothing
//! ```
//!
//! - **Pane**: a click (or Enter, Space) on a target opens the pane at the right of the page; a click
//!   on another target makes it follow; hovering does nothing. The close button and Escape close it.
//! - **Floating**: the window sits under its target (above it when there is no room below). The
//!   pointer resting 400 ms on the target previews it, with no header buttons; it leaves 180 ms after
//!   the pointer has left both the target and the window (the delays of the mark's bubble, which this
//!   replaces, [`crate::carve::inherit_mark`]). A click, Enter or Space pins it and shows the
//!   buttons; Escape or the close button lets it go. It is the page's own element, anchored to the
//!   target, as the bubble is: GPUI's tooltip follows the pointer.
//! - A window too narrow to keep its page beside the pane has the floating form, without the
//!   button, until it is wide again.
//! - The header button passes from one form to the other for the row that is open, and the choice is
//!   kept in `settings-ui.json` (`row_window_form`, `pane` when absent), never written during a test
//!   session ([`crate::ui_prefs::test_session`]). The compact window has no pane and no button.
//! - The keyboard: a target is a Tab stop; a pinned window takes the focus, so Tab walks its header
//!   buttons then its actions, and Escape closes it and gives the focus back to the target.
//!
//! There is no animation: none was validated.
//!
//! # For a real row
//!
//! ```text
//! shell.row_target(&t, RowSpec { id, name, sign }, |shell| build_row_window(shell, …), run, cx)
//! shell.row_window_pane(&t, |shell, id| …, run, cx)  // once per page
//! ```
//!
//! `sign` is what the row already knows at rest (one lookup, the strongest state); the window itself
//! is only built, by the closure, while it is shown. `run` carries out an action
//! ([`BlockAct`]): the model says which, the page does it.
//!
//! # Cost
//!
//! A row at rest costs one target and at most one icon: nothing is built, laid out or painted for a
//! window that is closed, and no timer runs. A hover starts one 400 ms timer per entry onto a
//! target; the window is built when it shows, never per frame for a closed one.

pub(crate) mod demo;
pub(crate) mod real;

use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, Context, Corner, FocusHandle, IntoElement, MouseButton, SharedString, Window,
    anchored, deferred, div, prelude::*, px,
};
use loof_gpui_kit::icons::Icon;
use loof_gpui_kit::row_window::{
    self as kit, HeaderButtons, Rich, RowSign, RowTarget, RowWindowContent, WindowAction,
    WindowBlock, WindowForm, WindowRow, WindowValues,
};
use loof_gpui_kit::tokens::Tokens;
use loof_settings_model::row_window::{
    ActionIcon, Block, BlockAct, BlockValues, RowState, RowWindow, Text,
};
use serde_json::Value;

use crate::app::Shell;

/// What an action of a window does: the model says which ([`BlockAct`]), the page carries it out.
pub(crate) type RowRun = Rc<dyn Fn(&mut Shell, &BlockAct, &mut Window, &mut Context<Shell>)>;

/// The pointer rests this long on a target before its window previews, and may be this long on
/// neither the target nor the window (the way from one to the other) before it closes.
const SHOW_DELAY: Duration = Duration::from_millis(400);
const HIDE_DELAY: Duration = Duration::from_millis(180);

/// The room between a target and its floating window, in px.
const WINDOW_GAP: f32 = 4.;

/// The key of the form in `settings-ui.json`.
const FORM_KEY: &str = "row_window_form";

// -- The words of the model, in the kit's ---------------------------------------------------

/// The sign of a row, from the strongest state the model found.
pub(crate) fn sign_of(state: RowState) -> RowSign {
    match state {
        RowState::Kept => RowSign::Kept,
        RowState::Own => RowSign::Own,
        RowState::Unlinked => RowSign::Unlinked,
        RowState::Linked => RowSign::Linked,
        RowState::Unsaved => RowSign::Unsaved,
    }
}

/// The icon of an action.
pub(crate) fn icon_of(icon: ActionIcon) -> Icon {
    match icon {
        ActionIcon::Undo => Icon::Undo,
        ActionIcon::External => Icon::External,
        ActionIcon::Link => Icon::Link,
        ActionIcon::Up => Icon::ArrowUp,
        ActionIcon::On => Icon::Activate,
    }
}

/// A sentence or a label, the names of its objects marked.
pub(crate) fn rich_of(text: &Text) -> Rich {
    text.spans.iter().fold(Rich::new(), |rich, span| {
        if span.strong {
            rich.name(span.text.clone())
        } else {
            rich.text(span.text.clone())
        }
    })
}

fn values_of(values: &BlockValues) -> WindowValues {
    match values {
        BlockValues::None => WindowValues::None,
        BlockValues::Table(rows) => WindowValues::Table(
            rows.iter()
                .map(|row| WindowRow {
                    label: row.label.clone().into(),
                    value: row.value.clone().into(),
                    current: row.current,
                })
                .collect(),
        ),
        BlockValues::Change { was, now } => WindowValues::Change {
            was: was.clone().into(),
            now: now.clone().into(),
        },
    }
}

/// A block of the model as the kit draws it; an action runs `run` with its [`BlockAct`].
fn block_of(block: &Block, run: &RowRun, entity: &gpui::Entity<Shell>) -> WindowBlock {
    WindowBlock {
        sign: block.state.map(sign_of),
        says: rich_of(&block.says),
        values: values_of(&block.values),
        actions: block
            .actions
            .iter()
            .map(|action| {
                let (entity, run, act) = (entity.clone(), run.clone(), action.act.clone());
                let mut line = WindowAction::new(
                    rich_of(&action.label),
                    icon_of(action.icon),
                    move |window, cx| {
                        entity.update(cx, |shell, cx| {
                            run(shell, &act, window, cx);
                            cx.notify();
                        });
                    },
                );
                if let Some(consequence) = &action.consequence {
                    line = line.consequence(consequence.clone());
                }
                line
            })
            .collect(),
    }
}

/// What a row says of itself at rest: its target, the one thing a row costs while it is closed.
pub(crate) struct RowSpec {
    /// Unique on the page.
    pub id: SharedString,
    pub name: SharedString,
    /// The strongest state the row has, if it has one.
    pub sign: Option<RowState>,
}

// -- The state: which row is open ---------------------------------------------------------------

/// The row that has its window open, and whether a click pinned it (otherwise it is a preview).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Open {
    pub id: SharedString,
    pub pinned: bool,
}

/// The gestures of the window, with no GPUI in them: which row is open and what the pointer is on.
/// The timers belong to the shell, which asks this what is due once they ring.
#[derive(Debug, Default)]
pub(crate) struct Machine {
    open: Option<Open>,
    /// A preview next to a window pinned in the pane: the row the pointer rests on, floating, while
    /// the pane keeps its own.
    side: Option<SharedString>,
    over_target: Option<SharedString>,
    over_window: bool,
}

impl Machine {
    pub fn open(&self) -> Option<&Open> {
        self.open.as_ref()
    }

    /// `id` has its window open, pinned or not.
    pub fn shows(&self, id: &str) -> bool {
        self.open.as_ref().is_some_and(|open| open.id == id) || self.is_side(id)
    }

    /// `id` is previewed floating while the pane holds another row.
    pub fn is_side(&self, id: &str) -> bool {
        self.side.as_ref().is_some_and(|side| side == id)
    }

    /// The row the actions of the window under the pointer are for: the side preview when the
    /// pointer is on it, else the open window.
    pub fn acting(&self) -> Option<SharedString> {
        match &self.side {
            Some(side) if self.over_window => Some(side.clone()),
            _ => self.open.as_ref().map(|open| open.id.clone()),
        }
    }

    /// A preview of `id` may open: it is not shown already, and nothing is pinned, or the pinned
    /// window is the pane, which the preview does not replace.
    fn may_preview(&self, id: &SharedString, pane: bool) -> bool {
        !self.shows(id) && (!self.any_pinned() || pane)
    }

    /// `id` has its window open and a click pinned it.
    pub fn is_pinned(&self, id: &str) -> bool {
        self.open
            .as_ref()
            .is_some_and(|open| open.id == id && open.pinned)
    }

    /// Some window is pinned: no preview replaces it.
    fn any_pinned(&self) -> bool {
        self.open.as_ref().is_some_and(|open| open.pinned)
    }

    /// A click, Enter or Space on the target `id`: its window opens pinned, or goes when it was.
    /// `true` when it is pinned now.
    pub fn click(&mut self, id: &SharedString) -> bool {
        if self.is_pinned(id) {
            self.open = None;
            return false;
        }
        self.side = None;
        self.open = Some(Open {
            id: id.clone(),
            pinned: true,
        });
        true
    }

    /// The pointer came on the target `id` (or left it). `true` when a preview is to be scheduled.
    pub fn target_hover(&mut self, id: &SharedString, hovered: bool, pane: bool) -> bool {
        if !hovered {
            if self.over_target.as_ref() == Some(id) {
                self.over_target = None;
            }
            return false;
        }
        self.over_target = Some(id.clone());
        self.may_preview(id, pane)
    }

    /// The pointer rested on `id` long enough: the preview opens, if the pointer is still there and
    /// nothing is pinned. `true` when something changed.
    pub fn preview_due(&mut self, id: &SharedString, pane: bool) -> bool {
        if self.over_target.as_ref() != Some(id) || !self.may_preview(id, pane) {
            return false;
        }
        if self.any_pinned() {
            self.side = Some(id.clone());
        } else {
            self.open = Some(Open {
                id: id.clone(),
                pinned: false,
            });
        }
        true
    }

    /// The pointer came on the window or left it.
    pub fn window_hover(&mut self, over: bool) {
        self.over_window = over;
    }

    /// The pointer has been away long enough: a preview closes unless the pointer is on its target
    /// or on it by now. `true` when something changed.
    pub fn hide_due(&mut self) -> bool {
        if self.over_window {
            return false;
        }
        let mut changed = false;
        if let Some(side) = &self.side
            && self.over_target.as_ref() != Some(side)
        {
            self.side = None;
            changed = true;
        }
        if let Some(open) = &self.open
            && !open.pinned
            && self.over_target.as_ref() != Some(&open.id)
        {
            self.open = None;
            changed = true;
        }
        changed
    }

    /// Opens the window of the row `id`, pinned: a navigation led to that row.
    pub fn open_pinned(&mut self, id: SharedString) {
        self.side = None;
        self.open = Some(Open { id, pinned: true });
    }

    /// Closes the window, whichever it is. `true` when one was open.
    pub fn close(&mut self) -> bool {
        self.over_window = false;
        let side = self.side.take().is_some();
        self.open.take().is_some() || side
    }

    /// The pointer is on the target of the open window: a press there is the target's own gesture.
    pub fn over_open_target(&self) -> bool {
        self.open
            .as_ref()
            .is_some_and(|open| self.over_target.as_ref() == Some(&open.id))
    }
}

/// What the Settings window keeps of the windows of its rows.
#[derive(Default)]
pub(crate) struct RowWindowUi {
    machine: Machine,
    /// The form the user chose, read from `settings-ui.json` the first time it is needed.
    form: Option<WindowForm>,
    /// The handle the pinned window takes the focus with, and where the focus goes back to.
    focus: Option<FocusHandle>,
    back: Option<FocusHandle>,
    /// The demonstration of the captures, if one is on ([`demo`]).
    pub(crate) demo: Option<demo::Demo>,
    /// The real rows of the page: what each window is rebuilt from ([`real`]).
    pub(crate) rows: real::RowSources,
}

// -- The form, kept in settings-ui.json ---------------------------------------------------------

/// The form a file says: `pane` unless it says `floating`.
pub(crate) fn form_of(value: Option<&Value>) -> WindowForm {
    match value.and_then(Value::as_str) {
        Some("floating") => WindowForm::Floating,
        _ => WindowForm::Pane,
    }
}

fn form_name(form: WindowForm) -> &'static str {
    match form {
        WindowForm::Pane => "pane",
        WindowForm::Floating => "floating",
    }
}

/// The form the last session left; a test session keeps the default.
fn load_form() -> WindowForm {
    if crate::ui_prefs::test_session() {
        return WindowForm::Pane;
    }
    form_of(crate::ui_prefs::read(FORM_KEY).as_ref())
}

/// The least width a page keeps beside the pane, in px: a row with its name, its reading and its
/// control. Under it the pane would crush the page, so the window floats.
pub(crate) const PAGE_MIN_WIDTH: f32 = 520.;

/// The page has room for the pane: `room` is the width of the window without its sidebar.
pub(crate) fn pane_fits(room: f32) -> bool {
    room >= PAGE_MIN_WIDTH + kit::WIDTH
}

/// Where the window is: the pane only in the extended window, when the user chose it and while the
/// page has room for it (`fits`). A window too narrow has the floating form, as the compact one.
pub(crate) fn pane_in_use(extended: bool, form: WindowForm, fits: bool) -> bool {
    extended && fits && form == WindowForm::Pane
}

impl Shell {
    /// The form the user chose, `Pane` by default.
    fn row_window_form(&mut self) -> WindowForm {
        *self.row_window.form.get_or_insert_with(load_form)
    }

    /// The window of a row is the pane of the page, not a floating window.
    pub(crate) fn row_window_in_pane(&mut self) -> bool {
        let form = self.row_window_form();
        // `All settings` is a screen of its own, with no room for a pane: its rows open the
        // floating form.
        pane_in_use(
            self.is_extended() && !self.all_is_open(),
            form,
            self.row_window_pane_fits(),
        )
    }

    /// The width the pane takes at the right of the page now: none while no window of a row is
    /// pinned there. The header of the page leaves it to the pane, so that its controls are
    /// pushed with the page (owner's review of 6 Dec).
    pub(crate) fn row_window_pane_room(&mut self) -> f32 {
        let pinned = self
            .row_window
            .machine
            .open()
            .is_some_and(|open| open.pinned);
        if pinned && self.row_window_in_pane() {
            kit::WIDTH
        } else {
            0.
        }
    }

    /// The window is wide enough for the pane beside the page.
    fn row_window_pane_fits(&self) -> bool {
        let width = self.viewport_width.get();
        pane_fits(width - crate::nav_mode::sidebar_width_in(self.sidebar_collapsed, width))
    }

    /// Passes the open window to the other form and remembers the choice, except during a test.
    fn row_window_set_form(
        &mut self,
        form: WindowForm,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.row_window.form = Some(form);
        if !crate::ui_prefs::test_session()
            && let Err(error) = crate::ui_prefs::write(FORM_KEY, Value::from(form_name(form)))
        {
            eprintln!("[loof-settings] row window: the form is not saved: {error}");
        }
        // The button that was pressed is gone with its form: the keyboard goes into the new one.
        self.row_window_take_focus(window);
        cx.notify();
    }

    /// The target of the row whose window is pinned open, if one is.
    pub(crate) fn row_window_pinned_id(&self) -> Option<String> {
        self.row_window
            .machine
            .open()
            .filter(|open| open.pinned)
            .map(|open| open.id.to_string())
    }

    /// The target of the row whose window is open, if one is.
    pub(crate) fn row_window_open_id(&self) -> Option<String> {
        self.row_window
            .machine
            .open()
            .map(|open| open.id.to_string())
    }

    /// The window of the row whose target is `id` is open and pinned.
    pub(crate) fn row_window_pinned_on(&self, id: &str) -> bool {
        self.row_window.machine.is_pinned(id)
    }

    /// The windows are closed; the keyboard goes back to what had it. `false` when none was open.
    pub(crate) fn row_window_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let closed = self.row_window.machine.close();
        let back = self.row_window.back.take();
        if !closed {
            return false;
        }
        // The window goes with its focus handle: a focus left on it would leave Tab nowhere.
        let inside = self
            .row_window
            .focus
            .as_ref()
            .is_some_and(|focus| focus.contains_focused(window, cx));
        if inside {
            match back {
                Some(back) => window.focus(&back),
                None => window.blur(),
            }
        }
        cx.notify();
        true
    }

    /// The keyboard goes into the pinned window at the next frame, once it is drawn.
    fn row_window_take_focus(&mut self, window: &mut Window) {
        if let Some(focus) = self.row_window.focus.clone() {
            window.on_next_frame(move |window, _| window.focus(&focus));
        }
    }

    /// A click, Enter or Space on the target `id`.
    fn row_window_click(&mut self, id: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        if self.row_window.machine.is_pinned(&id) {
            self.row_window_close(window, cx);
            return;
        }
        // Following from one target to another keeps the first place the focus came from.
        if self.row_window.back.is_none() {
            self.row_window.back = window.focused(cx);
        }
        self.row_window.machine.click(&id);
        self.row_window_take_focus(window);
        cx.notify();
    }

    fn row_window_target_hover(&mut self, id: SharedString, hovered: bool, cx: &mut Context<Self>) {
        // The preview is the floating window in every form: the pane and the compact window have it
        // too, the pane only holds what a click pinned.
        let pane = self.row_window_in_pane();
        if self.row_window.machine.target_hover(&id, hovered, pane) {
            cx.spawn(async move |shell, cx| {
                cx.background_executor().timer(SHOW_DELAY).await;
                shell
                    .update(cx, |shell, cx| {
                        let pane = shell.row_window_in_pane();
                        if shell.row_window.machine.preview_due(&id, pane) {
                            cx.notify();
                        }
                    })
                    .ok();
            })
            .detach();
        } else if !hovered {
            self.row_window_hover_left(cx);
        }
    }

    fn row_window_over_window(&mut self, over: bool, cx: &mut Context<Self>) {
        self.row_window.machine.window_hover(over);
        if !over {
            self.row_window_hover_left(cx);
        }
    }

    /// The pointer left a target or a window: a preview closes unless the pointer is on the other by
    /// then.
    fn row_window_hover_left(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |shell, cx| {
            cx.background_executor().timer(HIDE_DELAY).await;
            shell
                .update(cx, |shell, cx| {
                    if shell.row_window.machine.hide_due() {
                        cx.notify();
                    }
                })
                .ok();
        })
        .detach();
    }

    /// The content of the window of the row `id`, built from the model.
    fn row_window_content(
        &mut self,
        id: &SharedString,
        window_of: &RowWindow,
        run: &RowRun,
        cx: &mut Context<Self>,
    ) -> RowWindowContent {
        let entity = cx.entity();
        let pinned = self.row_window.machine.is_pinned(id);
        let in_pane = self.row_window_in_pane();
        // `All settings` has one window and no second form: no button to close it or to move it.
        let buttons = (pinned && !self.all_is_open()).then(|| {
            let close = {
                let entity = entity.clone();
                Rc::new(move |window: &mut Window, cx: &mut gpui::App| {
                    entity.update(cx, |shell, cx| {
                        shell.row_window_close(window, cx);
                    });
                }) as kit::OnAct
            };
            // Only the extended window has two forms to pass between, and only while the pane fits.
            let toggle = (self.is_extended() && self.row_window_pane_fits()).then(|| {
                let to = if in_pane {
                    WindowForm::Floating
                } else {
                    WindowForm::Pane
                };
                let entity = entity.clone();
                let act = Rc::new(move |window: &mut Window, cx: &mut gpui::App| {
                    entity.update(cx, |shell, cx| shell.row_window_set_form(to, window, cx));
                }) as kit::OnAct;
                (to, act)
            });
            HeaderButtons {
                toggle,
                on_close: close,
            }
        });
        RowWindowContent::new(
            SharedString::from(format!("{id}-window")),
            window_of.name.clone(),
            window_of.crumb.clone(),
        )
        .description(window_of.description.clone())
        .note(window_of.note.clone())
        .blocks(
            window_of
                .blocks
                .iter()
                .map(|block| block_of(block, run, &entity))
                .collect(),
        )
        .buttons(buttons)
    }

    /// The window of `All settings`: the one pane of the screen. The window of the row (`source`, or
    /// the name and the place of the setting when it has no row of the model) with the layers of
    /// the setting as its last block.
    pub(crate) fn row_window_all(
        &mut self,
        why: &loof_settings_model::all_settings::WhyStack,
        source: Option<real::RowSource>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = SharedString::from("rw-all-pane");
        let source = source.unwrap_or_else(|| real::RowSource::Marked {
            window: RowWindow::new(
                why.setting.clone(),
                why.place.clone(),
                why.help.clone(),
                None,
                Vec::new(),
            ),
            run: Rc::new(|_, _, _| {}),
            undo: None,
        });
        self.row_window.rows.sources_insert(id.clone(), source);
        self.row_window.machine.open_pinned(id.clone());
        let window_of = match self.row_window_of(&id) {
            Some(window) => loof_settings_model::row_window::with_stack(window, why),
            None => loof_settings_model::row_window::stack_window(why),
        };
        let content = self.row_window_content(&id, &window_of, &real::row_run(), cx);
        // The pane of the screen has its own width, its scroll and its padding: the window fills it.
        div().w_full().min_w_0().child(content).into_any_element()
    }

    /// The focus handle of the pinned window, made on the first need.
    fn row_window_focus(&mut self, cx: &mut Context<Self>) -> FocusHandle {
        self.row_window
            .focus
            .get_or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone()
    }

    /// The target of a row: its name and its `sign`, and, when the row's window is open as a floating
    /// one, that window under it. `build` makes the window, and runs only while it is shown. `id` is
    /// unique on the page.
    pub(crate) fn row_target(
        &mut self,
        t: &Tokens,
        spec: RowSpec,
        build: impl FnOnce(&Shell) -> RowWindow,
        run: RowRun,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let RowSpec { id, name, sign } = spec;
        let entity = cx.entity();
        let in_pane = self.row_window_in_pane();
        let shows = self.row_window.machine.shows(&id);
        let pinned = self.row_window.machine.is_pinned(&id);
        let target = RowTarget::new(id.clone(), name, sign.map(sign_of), {
            let (entity, id) = (entity.clone(), id.clone());
            move |window, cx| {
                let id = id.clone();
                entity.update(cx, |shell, cx| shell.row_window_click(id, window, cx));
            }
        })
        .open(pinned)
        .on_hover({
            let (entity, id) = (entity.clone(), id.clone());
            move |hovered, _, cx| {
                let id = id.clone();
                entity.update(cx, |shell, cx| {
                    shell.row_window_target_hover(id, hovered, cx)
                });
            }
        })
        .on_escape({
            let entity = entity.clone();
            move |window, cx| {
                entity.update(cx, |shell, cx| {
                    shell.row_window_close(window, cx);
                });
            }
        });
        // The pane holds the pinned window; a preview is floating whatever the form.
        if !shows || (in_pane && pinned) {
            return target.into_any_element();
        }
        // The window is the page's own element, anchored to the target, in the same place whether
        // the pointer opened it or a click pinned it.
        let window_of = build(self);
        let focus = self.row_window_focus(cx);
        let content = self.row_window_content(&id, &window_of, &run, cx);
        let frame = kit::floating_frame(t, SharedString::from(format!("{id}-floating")), content)
            .when(pinned, |frame| frame.track_focus(&focus))
            .on_key_down(
                cx.listener(|shell, event: &gpui::KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" && shell.row_window_close(window, cx) {
                        cx.stop_propagation();
                    }
                }),
            )
            .occlude()
            .on_hover(cx.listener(|shell, over: &bool, _, cx| {
                shell.row_window_over_window(*over, cx);
            }))
            .on_mouse_down_out(cx.listener({
                let this = id.clone();
                move |shell, _, window, cx| {
                    // A press on the target itself is its own gesture: closing here would pin it
                    // again. A preview next to the pane closes by itself: a press outside it is not
                    // the pane's.
                    let machine = &shell.row_window.machine;
                    if machine.open().is_some_and(|open| open.pinned)
                        && !machine.over_open_target()
                        && !machine.is_side(&this)
                    {
                        shell.row_window_close(window, cx);
                    }
                }
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        // The anchor is the middle of the target and the window wears, above and below, an empty
        // band of half the target plus the gap: GPUI switches the corner around one point, and the
        // band keeps the window clear of the target on either side.
        let clear = px(kit::TARGET_HEIGHT / 2. + WINDOW_GAP);
        target
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(kit::TARGET_HEIGHT / 2. - 1.))
                    .child(deferred(
                        anchored()
                            .anchor(Corner::TopLeft)
                            .child(div().py(clear).child(frame)),
                    )),
            )
            .into_any_element()
    }

    /// The pane at the right of the page, once per page: the window of the row that is open, in its
    /// pane form. Nothing when none is pinned, when the window is floating or compact. `build` makes
    /// the window of the row `id`.
    pub(crate) fn row_window_pane(
        &mut self,
        t: &Tokens,
        build: impl FnOnce(&Shell, &str) -> Option<RowWindow>,
        run: RowRun,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.row_window_in_pane() {
            return None;
        }
        let open = self.row_window.machine.open()?;
        if !open.pinned {
            return None;
        }
        let id = open.id.clone();
        let window_of = build(self, &id)?;
        let focus = self.row_window_focus(cx);
        let content = self.row_window_content(&id, &window_of, &run, cx);
        let pane = kit::pane_frame(t, SharedString::from("row-window-pane"), content);
        Some(
            div()
                .id("row-window-pane-host")
                .track_focus(&focus)
                .flex_none()
                .h_full()
                .on_key_down(
                    cx.listener(|shell, event: &gpui::KeyDownEvent, window, cx| {
                        if event.keystroke.key == "escape" && shell.row_window_close(window, cx) {
                            cx.stop_propagation();
                        }
                    }),
                )
                .child(pane)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use loof_settings_model::row_window::{BlockAction, ValueRow};
    use serde_json::json;

    use super::*;

    fn id(name: &str) -> SharedString {
        SharedString::from(name.to_owned())
    }

    #[test]
    fn a_click_pins_the_window_and_a_second_one_lets_it_go() {
        let mut machine = Machine::default();
        assert!(machine.click(&id("shadow")));
        assert!(machine.is_pinned("shadow"));
        // Another target takes it over: the pane follows.
        assert!(machine.click(&id("veil")));
        assert!(machine.is_pinned("veil") && !machine.shows("shadow"));
        assert!(!machine.click(&id("veil")));
        assert!(machine.open().is_none());
    }

    #[test]
    fn every_form_previews_after_the_delay() {
        let mut machine = Machine::default();
        let shadow = id("shadow");
        // The pointer comes on: a timer is to run, nothing is open yet.
        assert!(machine.target_hover(&shadow, true, false));
        assert!(machine.open().is_none());
        // Still there when it rings: the preview opens, not pinned.
        assert!(machine.preview_due(&shadow, false));
        assert_eq!(
            machine.open(),
            Some(&Open {
                id: shadow.clone(),
                pinned: false
            })
        );
    }

    #[test]
    fn a_pane_keeps_its_row_while_another_one_is_previewed_floating() {
        let mut machine = Machine::default();
        let (a, b) = (id("a"), id("b"));
        machine.click(&a);
        // In the floating form a pinned window blocks every preview.
        assert!(!machine.target_hover(&b, true, false));
        // In the pane form, the pointer on `b` previews it: `a` stays pinned.
        assert!(machine.target_hover(&b, true, true));
        assert!(machine.preview_due(&b, true));
        assert!(machine.is_pinned("a") && machine.is_side("b") && machine.shows("b"));
        // Never a preview of the row the pane shows.
        assert!(!machine.target_hover(&a, true, true));
        assert!(!machine.preview_due(&a, true));
        // The actions of the preview are `b`'s while the pointer is on it, the pane's otherwise.
        machine.window_hover(true);
        assert_eq!(machine.acting(), Some(b.clone()));
        machine.window_hover(false);
        assert_eq!(machine.acting(), Some(a.clone()));
        // Away from `b`, it goes and the pane stays.
        machine.target_hover(&b, false, true);
        assert!(machine.hide_due());
        assert!(!machine.is_side("b") && machine.is_pinned("a"));
        // A click on `b` moves the pane there and closes the preview.
        machine.target_hover(&b, true, true);
        machine.preview_due(&b, true);
        assert!(machine.click(&b));
        assert!(machine.is_pinned("b") && !machine.is_side("b") && !machine.shows("a"));
    }

    #[test]
    fn a_pointer_that_left_before_the_delay_opens_nothing() {
        let mut machine = Machine::default();
        let shadow = id("shadow");
        machine.target_hover(&shadow, true, false);
        machine.target_hover(&shadow, false, false);
        assert!(!machine.preview_due(&shadow, false));
        assert!(machine.open().is_none());
    }

    #[test]
    fn a_preview_stays_while_the_pointer_is_on_the_target_or_the_window() {
        let mut machine = Machine::default();
        let shadow = id("shadow");
        machine.target_hover(&shadow, true, false);
        machine.preview_due(&shadow, false);
        // Off the target, on the window: it stays.
        machine.target_hover(&shadow, false, false);
        machine.window_hover(true);
        assert!(!machine.hide_due());
        // Off both: it goes.
        machine.window_hover(false);
        assert!(machine.hide_due());
        assert!(machine.open().is_none());
        // Back on the target before the delay rang: it stays.
        machine.target_hover(&shadow, true, false);
        machine.preview_due(&shadow, false);
        machine.target_hover(&shadow, false, false);
        machine.target_hover(&shadow, true, false);
        assert!(!machine.hide_due());
    }

    #[test]
    fn a_pinned_window_is_neither_replaced_by_a_preview_nor_closed_by_the_pointer() {
        let mut machine = Machine::default();
        machine.click(&id("shadow"));
        assert!(!machine.target_hover(&id("veil"), true, false));
        assert!(!machine.preview_due(&id("veil"), false));
        assert!(machine.is_pinned("shadow"));
        assert!(!machine.hide_due());
        assert!(machine.close());
        assert!(!machine.close());
    }

    #[test]
    fn a_press_on_the_open_target_is_its_own_gesture() {
        let mut machine = Machine::default();
        machine.click(&id("shadow"));
        assert!(!machine.over_open_target());
        machine.target_hover(&id("shadow"), true, false);
        assert!(machine.over_open_target());
        machine.target_hover(&id("shadow"), false, false);
        assert!(!machine.over_open_target());
    }

    #[test]
    fn the_form_is_the_pane_unless_the_file_says_otherwise() {
        assert_eq!(form_of(None), WindowForm::Pane);
        assert_eq!(form_of(Some(&json!("pane"))), WindowForm::Pane);
        assert_eq!(form_of(Some(&json!("floating"))), WindowForm::Floating);
        for odd in [json!(1), json!(null), json!("window"), json!(["floating"])] {
            assert_eq!(form_of(Some(&odd)), WindowForm::Pane, "{odd}");
        }
        assert_eq!(form_name(WindowForm::Floating), "floating");
        assert_eq!(form_name(WindowForm::Pane), "pane");
    }

    #[test]
    fn the_pane_is_for_the_extended_window_that_chose_it() {
        assert!(pane_in_use(true, WindowForm::Pane, true));
        assert!(!pane_in_use(true, WindowForm::Floating, true));
        // A window too narrow for the pane beside its page floats, and comes back to the pane once
        // it is wide again: the choice is not touched.
        assert!(!pane_in_use(true, WindowForm::Pane, false));
        assert!(!pane_fits(PAGE_MIN_WIDTH + kit::WIDTH - 1.));
        assert!(pane_fits(PAGE_MIN_WIDTH + kit::WIDTH));
        // The compact window has the floating form only, whatever was chosen.
        assert!(!pane_in_use(false, WindowForm::Pane, true));
        assert!(!pane_in_use(false, WindowForm::Floating, true));
    }

    #[test]
    fn the_words_of_the_model_keep_their_names_in_bold_and_their_icons() {
        let text = Text::new()
            .text("Make ")
            .name("All popups")
            .text(" use this value");
        let rich = rich_of(&text);
        assert_eq!(rich.to_text(), "Make All popups use this value");
        assert_eq!(rich.name_ranges(), vec![5..15]);
        assert_eq!(sign_of(RowState::Kept), RowSign::Kept);
        assert_eq!(sign_of(RowState::Unsaved), RowSign::Unsaved);
        assert_eq!(icon_of(ActionIcon::Up), Icon::ArrowUp);
        assert_eq!(icon_of(ActionIcon::Undo), Icon::Undo);
        assert_eq!(icon_of(ActionIcon::External), Icon::External);
        assert_eq!(icon_of(ActionIcon::Link), Icon::Link);
    }

    #[test]
    fn a_table_and_a_change_keep_their_lines() {
        let table = BlockValues::Table(vec![
            ValueRow {
                label: "All popups".into(),
                value: "Soft".into(),
                current: true,
            },
            ValueRow {
                label: "Panel".into(),
                value: "None".into(),
                current: false,
            },
        ]);
        match values_of(&table) {
            WindowValues::Table(rows) => {
                assert_eq!(rows.len(), 2);
                assert!(rows[0].current && !rows[1].current);
                assert_eq!(rows[1].label.as_ref(), "Panel");
            }
            other => panic!("not a table: {other:?}"),
        }
        let change = BlockValues::Change {
            was: "Deep".into(),
            now: "Soft".into(),
        };
        assert_eq!(
            values_of(&change),
            WindowValues::Change {
                was: "Deep".into(),
                now: "Soft".into()
            }
        );
        assert_eq!(values_of(&BlockValues::None), WindowValues::None);
        // An action of the model exists with a consequence: the kit has a place for it.
        let _ = |action: BlockAction| action.consequence;
    }
}
