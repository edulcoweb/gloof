//! The first-launch tour: four gestures the user makes, not pages to read. Point at
//! the Dock with `Select`, try another Theme, `Save` it or `Discard` it, then choose whether gloof
//! starts with Windows (applied at once by the core).
//!
//! The tour is **not modal**: the window stays usable, and what the bubble says is read off the
//! window at each frame ([`ask`]), so a detour never breaks it. `Select` folds the window to the
//! compact form, so the bubble stands in both forms. A bubble points at a control through the
//! rectangle that control published at the last frame ([`Mark`], [`Shell::tour_mark`]); while a
//! dialog covers the page the bubble is hidden, and `Change Theme` carries the words itself
//! ([`Shell::tour_theme_words`]).
//!
//! What the tour does not teach is told where it is needed, on the first visit of a page (`tips`).
//!
//! It opens by itself once: the first start of the public install launches Settings with `--tour`
//! (`first_launch` of the core), because the setup cannot ask about Start with Windows.
//! System › About shows it again. `LOOF_SETTINGS_GPUI_TOUR=N` forces it at step N (captures, never
//! saved), `=0` silences it. Finishing, skipping or escaping it marks its edition seen
//! (`tour_edition` in `settings-ui.json`, see `ui_prefs`).
//!
//! Each step belongs to an edition ([`TOUR_EDITION`]): `--tour` shows only the steps of the editions
//! not seen yet, so an update whose novelties deserve a tour adds its steps to the base tour and the
//! update shows those alone. Edition 1 (gloof 0.2) ignores the `tour_seen` of the frozen tour: it is
//! shown in full once to everyone.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, App, Bounds, Context, ElementId, FocusHandle, FontWeight,
    IntoElement, Pixels, SharedString, Window, canvas, deferred, div, prelude::*, px,
};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::focus::{Cancel, activatable_row, tab_navigation};
use loof_gpui_kit::switch::Switch;
use loof_gpui_kit::tokens::{Tokens, alpha_hsla, tokens};
use loof_ipc::system::{TOUR_ARGUMENT, TOUR_EDITION};
use loof_settings_model::carve::Object;
use serde_json::Value;

use crate::advanced::system::autostart_line;
use crate::app::Shell;
use crate::model::Link;
use crate::ui_prefs;

/// The last edition of the tour seen, in `settings-ui.json`.
const KEY: &str = "tour_edition";
const ENV: &str = "LOOF_SETTINGS_GPUI_TOUR";
/// The label of the switch, as in System › Windows.
const AUTOSTART_TITLE: &str = "Start with Windows";

const BUBBLE_WIDTH: f32 = 320.;
/// The height of a bubble before it was ever laid out.
const BUBBLE_HEIGHT: f32 = 130.;
/// Between the control and its bubble.
const GAP: f32 = 14.;
/// The least room between a bubble and the edges of the window.
const MARGIN: f32 = 12.;
/// How far the ring stands out of the control it surrounds.
const RING: f32 = 4.;
/// Above the page and its menus, under the dialogs (10) and the toasts (20) of the kit.
const LAYER: usize = 8;

/// A step of the tour, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Welcome,
    /// `Select`, then a click on the desktop.
    Point,
    /// `Change Theme`.
    Theme,
    /// `Save` or `Discard`.
    Keep,
    Autostart,
}

impl Step {
    pub const ALL: [Self; 5] = [
        Self::Welcome,
        Self::Point,
        Self::Theme,
        Self::Keep,
        Self::Autostart,
    ];

    /// The edition of the tour that brought the step.
    const fn edition(self) -> u32 {
        1
    }
}

/// The steps shown to a user who saw the editions up to `seen`.
fn shown(seen: u32) -> Vec<Step> {
    Step::ALL
        .into_iter()
        .filter(|step| step.edition() > seen)
        .collect()
}

/// `2 of 4`: the place of a step among the gestures shown. The welcome is not one.
fn progress(step: Step, seen: u32) -> Option<String> {
    let gestures: Vec<Step> = shown(seen)
        .into_iter()
        .filter(|step| *step != Step::Welcome)
        .collect();
    let at = gestures.iter().position(|gesture| *gesture == step)?;
    Some(format!("{} of {}", at + 1, gestures.len()))
}

/// A control the tour points at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Mark {
    /// `Select`, in the header.
    Select,
    /// The way to the Theme page: its entry of the column, or the button of the compact header.
    ThemeEntry,
    ChangeTheme,
    Save,
}

/// Where the controls were laid out: at the last frame, and at the one being drawn.
#[derive(Debug, Default)]
struct Marks {
    last: BTreeMap<Mark, Bounds<Pixels>>,
    now: BTreeMap<Mark, Bounds<Pixels>>,
}

impl Marks {
    /// A new frame starts: a control it does not draw is forgotten at the next one.
    fn turn(&mut self) {
        self.last = std::mem::take(&mut self.now);
    }

    /// Notes where a control stands. True when it was not there: the bubble has to follow.
    fn note(&mut self, mark: Mark, area: Bounds<Pixels>) -> bool {
        self.now.insert(mark, area);
        self.last.get(&mark) != Some(&area)
    }
}

/// The open tour.
#[derive(Debug)]
pub struct TourUi {
    step: Step,
    seen: u32,
    /// Forced by the test variable: it stays at its step.
    forced: bool,
    marks: Rc<RefCell<Marks>>,
    /// The height of the bubble at its last layout.
    height: Rc<Cell<f32>>,
    /// The control the bubble waited one frame for, not laid out yet.
    awaited: Option<Mark>,
    /// The bubble itself, for the keyboard, and the step it last took the focus for.
    focus: FocusHandle,
    focused: Option<Step>,
}

impl TourUi {
    fn new(opening: Opening, focus: FocusHandle) -> Self {
        Self {
            step: opening.step,
            seen: opening.seen,
            forced: opening.forced,
            marks: Rc::default(),
            height: Rc::new(Cell::new(BUBBLE_HEIGHT)),
            awaited: None,
            focus,
            focused: None,
        }
    }

    /// The step after this one, none at the end.
    fn following(&self) -> Option<Step> {
        let steps = shown(self.seen);
        let at = steps.iter().position(|step| *step == self.step)?;
        steps.get(at + 1).copied()
    }
}

/// What the tour asks for now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ask {
    Welcome,
    PressSelect,
    PointAtDesktop,
    OpenTheme,
    ChangeTheme,
    Keep,
    Autostart,
}

/// What the tour reads off the window.
#[derive(Clone, Copy, Debug, Default)]
struct Scene {
    selecting: bool,
    on_theme_page: bool,
}

/// The gesture a step waits for, given where the user is.
fn ask(step: Step, scene: Scene) -> Ask {
    match step {
        Step::Welcome => Ask::Welcome,
        Step::Point if scene.selecting => Ask::PointAtDesktop,
        Step::Point => Ask::PressSelect,
        Step::Theme if scene.on_theme_page => Ask::ChangeTheme,
        Step::Theme => Ask::OpenTheme,
        Step::Keep => Ask::Keep,
        Step::Autostart => Ask::Autostart,
    }
}

impl Ask {
    /// The control the bubble points at.
    const fn mark(self) -> Option<Mark> {
        match self {
            Self::PressSelect => Some(Mark::Select),
            Self::OpenTheme => Some(Mark::ThemeEntry),
            Self::ChangeTheme => Some(Mark::ChangeTheme),
            Self::Keep => Some(Mark::Save),
            Self::Welcome | Self::PointAtDesktop | Self::Autostart => None,
        }
    }

    const fn words(self) -> (&'static str, &'static str) {
        match self {
            Self::Welcome => (
                "Welcome to gloof",
                "Four quick things to try, about a minute. Nothing is kept unless you save it.",
            ),
            Self::PressSelect => ("Point at what you want to change", "Click Select."),
            Self::PointAtDesktop => (
                "Now click your Dock, on the desktop",
                "Anything you click there opens its page: a bar, a dock, a module.",
            ),
            Self::OpenTheme => (
                "Now, the look of everything",
                "It all starts on the Theme page. Open it.",
            ),
            Self::ChangeTheme => ("Try another look", "Click Change Theme."),
            Self::Keep => (
                "Keep it, or not",
                "What you see is a preview. Save keeps it, Discard puts your desktop back.",
            ),
            Self::Autostart => ("One last choice", "You can change it later in System."),
        }
    }

    /// The button that goes on, where the gesture is that button.
    const fn button(self) -> Option<&'static str> {
        match self {
            Self::Welcome => Some("Start"),
            Self::Autostart => Some("Done"),
            _ => None,
        }
    }
}

/// How the tour opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Opening {
    step: Step,
    seen: u32,
    forced: bool,
}

/// The tour opened at launch, if it opens: `LOOF_SETTINGS_GPUI_TOUR=N` forces it at step N (1 to 5,
/// captures) and `=0` silences it; otherwise `--tour` opens it at its first step, unless it was
/// already seen.
pub fn at_start(cx: &App) -> Option<TourUi> {
    let asked = std::env::args_os()
        .skip(1)
        .any(|argument| argument == TOUR_ARGUMENT);
    let opening = opening(std::env::var(ENV).ok().as_deref(), asked, edition_seen())?;
    Some(TourUi::new(opening, cx.focus_handle()))
}

/// What opens: the test variable decides alone when set; then `--tour`, at the first step of the
/// editions not seen yet.
fn opening(variable: Option<&str>, asked: bool, seen: u32) -> Option<Opening> {
    match variable {
        Some(value) => forced(value),
        None if asked => shown(seen).first().map(|step| Opening {
            step: *step,
            seen,
            forced: false,
        }),
        None => None,
    }
}

/// The last edition seen: none (0) without a mark, whatever the frozen tour's `tour_seen` says.
fn edition_seen() -> u32 {
    ui_prefs::read(KEY)
        .and_then(|value| value.as_u64())
        .and_then(|edition| u32::try_from(edition).ok())
        .unwrap_or(0)
}

fn forced(value: &str) -> Option<Opening> {
    let index = value.parse::<usize>().ok()?.checked_sub(1)?;
    Some(Opening {
        step: Step::ALL[index.min(Step::ALL.len() - 1)],
        seen: 0,
        forced: true,
    })
}

/// Notes the current edition of the tour as seen, except when the test variable forces it.
fn remember_seen() -> std::io::Result<()> {
    if std::env::var_os(ENV).is_some() {
        return Ok(());
    }
    ui_prefs::write(KEY, Value::from(TOUR_EDITION))
}

/// A rectangle in logical pixels: `(x, y, width, height)`.
type Area = (f32, f32, f32, f32);

fn area_of(bounds: Bounds<Pixels>) -> Area {
    (
        f32::from(bounds.origin.x),
        f32::from(bounds.origin.y),
        f32::from(bounds.size.width),
        f32::from(bounds.size.height),
    )
}

/// The control is in the window, not scrolled out of it.
fn in_view((x, y, width, height): Area, (view_width, view_height): (f32, f32)) -> bool {
    width > 0. && x >= 0. && y >= 0. && x + width <= view_width && y + height <= view_height
}

/// Where a bubble goes: beside its control (`aside`, an entry of the column), else under it, else
/// over it, always inside the window; in the middle without a control.
fn placed(
    control: Option<Area>,
    aside: bool,
    (width, height): (f32, f32),
    (view_width, view_height): (f32, f32),
) -> (f32, f32) {
    let Some((x, y, control_width, control_height)) = control else {
        return (
            ((view_width - width) / 2.).max(MARGIN),
            ((view_height - height) / 2.).max(MARGIN),
        );
    };
    let (left, top) = if aside {
        (x + control_width + GAP, y)
    } else {
        let under = y + control_height + GAP;
        let top = if under + height + MARGIN <= view_height {
            under
        } else {
            y - GAP - height
        };
        (x + (control_width - width) / 2., top)
    };
    (
        left.min(view_width - width - MARGIN).max(MARGIN),
        top.min(view_height - height - MARGIN).max(MARGIN),
    )
}

impl Shell {
    /// `Show` of System › About: the tour from its first step, and the tips of the pages again.
    pub fn open_tour(&mut self, cx: &mut Context<Self>) {
        let opening = Opening {
            step: Step::Welcome,
            seen: 0,
            forced: false,
        };
        self.tour = Some(TourUi::new(opening, cx.focus_handle()));
        self.tips.forget();
        cx.notify();
    }

    /// Ends the tour (last step, `Skip tour`, Esc): it does not come back on its own.
    pub fn close_tour(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tour.take().is_none() {
            return;
        }
        if let Err(error) = remember_seen() {
            log::warn!("the tour could not be marked as seen: {error}");
        }
        window.focus(&self.root_focus);
        cx.notify();
    }

    /// `Start`, `Skip step` and `Done`.
    fn tour_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .tour
            .as_ref()
            .is_some_and(|tour| tour.step == Step::Point)
            && self.picking.active
        {
            self.end_select(cx);
        }
        if !self.tour_advance(cx) {
            self.close_tour(window, cx);
        }
    }

    /// Goes to the next step. False when there is none.
    fn tour_advance(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(tour) = self.tour.as_mut() else {
            return false;
        };
        let Some(step) = tour.following() else {
            return false;
        };
        tour.step = step;
        cx.notify();
        true
    }

    /// The gesture of `step` was made. Nothing at another step.
    fn tour_done(&mut self, step: Step, cx: &mut Context<Self>) {
        if self.tour.as_ref().is_some_and(|tour| tour.step == step) {
            self.tour_advance(cx);
        }
    }

    /// Something was clicked on the desktop while selecting: its page is open. The tour has what it
    /// asked for, so the desktop gives its clicks back.
    pub(crate) fn tour_note_pointed(&mut self, cx: &mut Context<Self>) {
        if self
            .tour
            .as_ref()
            .is_some_and(|tour| tour.step == Step::Point)
        {
            self.end_pick(cx);
            self.tour_done(Step::Point, cx);
        }
    }

    /// `Apply` of `Change Theme`: done once there is something to keep.
    pub(crate) fn tour_note_theme(&mut self, cx: &mut Context<Self>) {
        if self.settings.has_pending_changes() {
            self.tour_done(Step::Theme, cx);
        }
    }

    /// The words of `Change Theme` while the tour asks for another Theme: the dialog covers the page,
    /// so it says them in the place of its own.
    pub(crate) fn tour_theme_words(&self) -> Option<String> {
        let tour = self.tour.as_ref()?;
        (tour.step == Step::Theme).then(|| {
            let place = progress(tour.step, tour.seen).unwrap_or_default();
            format!(
                "{place}: click a Theme and watch your desktop change. Apply when you like one."
            )
        })
    }

    /// What `mark` adds to its control while the tour is open: a layer that publishes where it is.
    /// The control's box must be `relative`.
    pub(crate) fn tour_mark(&self, mark: Mark) -> Option<AnyElement> {
        let marks = self.tour.as_ref()?.marks.clone();
        Some(
            canvas(
                move |area, window, _| {
                    if marks.borrow_mut().note(mark, area) {
                        window.on_next_frame(|window, _| window.refresh());
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0()
            .into_any_element(),
        )
    }

    /// `control` in a box of its own that publishes where it is ([`Shell::tour_mark`]); as is while
    /// the tour is closed.
    pub(crate) fn tour_marked(&self, mark: Mark, control: AnyElement) -> AnyElement {
        match self.tour_mark(mark) {
            Some(probe) => div()
                .relative()
                .flex_none()
                .child(control)
                .child(probe)
                .into_any_element(),
            None => control,
        }
    }

    /// The Theme page is the one shown.
    pub(crate) fn on_theme_page(&self) -> bool {
        self.on_carve_page()
            && !self.carve.library
            && !self.all_is_open()
            && matches!(self.carve.selection().object(), Object::Root)
    }

    /// A dialog, the review of the changes, a Place or a change of form has the window: the bubble
    /// waits for it to be over.
    fn tour_waits(&self) -> bool {
        self.look.theme_modal.is_some()
            || self.modal_open()
            || self.fold_line().is_some()
            || self.form_changing()
    }

    /// The bubble of the tour, over the page.
    pub(crate) fn render_tour(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let pending = self.settings.has_pending_changes();
        let tour = self.tour.as_ref()?;
        tour.marks.borrow_mut().turn();
        // Saved or discarded, by whatever button.
        if tour.step == Step::Keep && !pending && !tour.forced {
            self.tour_done(Step::Keep, cx);
        }
        if self.tour_waits() {
            return None;
        }
        let scene = Scene {
            selecting: self.picking.active,
            on_theme_page: self.on_theme_page(),
        };
        let aside = self.is_extended();
        let tour = self.tour.as_mut()?;
        let ask = ask(tour.step, scene);
        let viewport = window.viewport_size();
        let view = (f32::from(viewport.width), f32::from(viewport.height));
        let control = ask.mark().and_then(|mark| {
            let area = area_of(*tour.marks.borrow().last.get(&mark)?);
            in_view(area, view).then_some(area)
        });
        // The control may be drawn for the first time in this very frame: the bubble gives it one
        // frame rather than showing in the middle first.
        let missing = ask.mark().filter(|_| control.is_none());
        if missing.is_some() && missing != tour.awaited {
            tour.awaited = missing;
            window.on_next_frame(|window, _| window.refresh());
            return None;
        }
        tour.awaited = missing;
        // A bubble that is its own gesture takes the keyboard, once: Enter goes on.
        if ask.button().is_some() && tour.focused != Some(tour.step) {
            tour.focused = Some(tour.step);
            let focus = tour.focus.clone();
            window.on_next_frame(move |window, _| {
                window.focus(&focus);
                window.focus_next();
            });
        }
        let size = (BUBBLE_WIDTH.min(view.0 - 2. * MARGIN), tour.height.get());
        let at = placed(
            control,
            aside && ask.mark() == Some(Mark::ThemeEntry),
            size,
            view,
        );
        if ask == Ask::Autostart {
            // The core is asked where Start with Windows stands, once per core.
            self.refresh_advanced_system(cx);
        }
        let t = tokens(cx);
        let ring = control.map(|area| ring(&t, ask, area));
        let bubble = self.render_tour_bubble(&t, ask, at, size.0, cx)?;
        Some(
            deferred(
                div()
                    .absolute()
                    .inset_0()
                    .font_family(t.typography.font.clone())
                    .children(ring)
                    .child(bubble),
            )
            .with_priority(LAYER)
            .into_any_element(),
        )
    }

    fn render_tour_bubble(
        &self,
        t: &Tokens,
        ask: Ask,
        (left, top): (f32, f32),
        width: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let tour = self.tour.as_ref()?;
        let (title, text) = ask.words();
        // An overlay of the Theme, as a menu is; its accent border tells it from one.
        let c = t.colors;
        let entity = cx.entity();
        let on = |action: fn(&mut Shell, &mut Window, &mut Context<Shell>)| {
            let entity = entity.clone();
            move |window: &mut Window, cx: &mut App| {
                entity.update(cx, |shell, cx| action(shell, window, cx));
            }
        };
        let link = |id: &'static str, words: &'static str| {
            div()
                .id(id)
                .flex()
                .items_center()
                .h(px(t.spacing.control_height_sm))
                .px(px(t.spacing.xs))
                .border_1()
                .border_color(gpui::transparent_black())
                .rounded(px(t.radii.sm))
                .text_color(c.text_muted)
                .hover(move |link| link.text_color(c.text_strong).bg(c.control_bg_hover))
                .child(words)
        };
        let skip_tour = (ask != Ask::Autostart)
            .then(|| activatable_row(link("tour-skip", "Skip tour"), t, on(Shell::close_tour)));
        let forward = match ask.button() {
            Some(words) => Button::new("tour-next", words)
                .primary()
                .small()
                .on_click(on(Shell::tour_next))
                .into_any_element(),
            None => activatable_row(link("tour-skip-step", "Skip step"), t, on(Shell::tour_next))
                .into_any_element(),
        };
        // The forward button first in the document, so the keyboard enters the bubble on it; the
        // reversed row keeps it at the right.
        let actions = div()
            .flex()
            .flex_row_reverse()
            .flex_none()
            .gap(px(t.spacing.xs))
            .child(forward)
            .children(skip_tour);
        let height = tour.height.clone();
        let measure = canvas(
            move |area, window, _| {
                let now = f32::from(area.size.height);
                if height.replace(now) != now {
                    window.on_next_frame(|window, _| window.refresh());
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0();
        Some(
            // It stands beside the root of the page, so it carries its own keys.
            tab_navigation(div().id("tour-bubble"))
                .on_action(cx.listener(|shell, _: &Cancel, window, cx| {
                    shell.close_tour(window, cx);
                }))
                .track_focus(&tour.focus)
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(width))
                .occlude()
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .flex()
                .flex_col()
                .gap(px(t.spacing.xs))
                .p(px(t.spacing.lg))
                .rounded(px(t.radii.md + 4.))
                .border_1()
                .border_color(c.control_border_selected)
                .bg(c.overlay)
                .text_color(c.text)
                .text_size(px(t.typography.body))
                .shadow(vec![t.shadows.overlay.clone()])
                .child(measure)
                .child(
                    div()
                        .text_size(px(t.typography.label))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c.text_strong)
                        .child(title),
                )
                .child(div().line_height(px(1.4 * t.typography.body)).child(text))
                .children((ask == Ask::Autostart).then(|| self.render_tour_autostart(t, cx)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .pt(px(t.spacing.xs))
                        .text_size(px(t.typography.small))
                        .child(
                            div()
                                .text_color(c.text_muted)
                                .children(progress(tour.step, tour.seen).map(SharedString::from)),
                        )
                        .child(actions),
                )
                .into_any_element(),
        )
    }

    /// The Start with Windows switch of the last step: the row of System › Windows, inactive with its
    /// reason where this copy cannot manage the entry.
    fn render_tour_autostart(&self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let state = &self.advanced.system;
        let shown = autostart_line(state.autostart.as_ref(), state.autostart_busy);
        let entity = cx.entity();
        let switch = Switch::new("tour-start-with-windows", shown.on)
            .disabled(!shown.usable || self.conn.link != Link::Connected)
            .on_toggle(move |on, _, cx| {
                entity.update(cx, |shell, cx| shell.set_autostart(on, cx));
            });
        div()
            .flex()
            .items_center()
            .gap(px(t.spacing.md))
            .mt(px(t.spacing.xs))
            .py(px(t.spacing.sm))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.colors.text_strong)
                            .child(AUTOSTART_TITLE),
                    )
                    .children(shown.explanation.map(|why| {
                        div()
                            .text_color(t.colors.text_muted)
                            .child(SharedString::from(why))
                    })),
            )
            .child(switch)
            .into_any_element()
    }
}

/// The ring around the control to use: it beats three times, then rests; still under reduced motion.
fn ring(t: &Tokens, ask: Ask, (x, y, width, height): Area) -> AnyElement {
    let color = t.colors.accent_text;
    let ring = div()
        .absolute()
        .left(px(x - RING))
        .top(px(y - RING))
        .w(px(width + 2. * RING))
        .h(px(height + 2. * RING))
        .rounded(px(t.radii.sm + RING))
        .border_2()
        .border_color(color);
    if crate::motion::reduced_motion() {
        return ring.into_any_element();
    }
    ring.with_animation(
        ElementId::from(SharedString::from(format!("tour-ring-{ask:?}"))),
        Animation::new(Duration::from_millis(2_400)),
        move |ring, at| {
            let beat = (1. + (at * 3. * std::f32::consts::TAU).cos()) / 2.;
            ring.border_color(alpha_hsla(color, 0.35 + 0.65 * beat))
        },
    )
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ASKS: [Ask; 7] = [
        Ask::Welcome,
        Ask::PressSelect,
        Ask::PointAtDesktop,
        Ask::OpenTheme,
        Ask::ChangeTheme,
        Ask::Keep,
        Ask::Autostart,
    ];

    #[test]
    fn the_tour_is_a_welcome_and_four_gestures_that_end_on_start_with_windows() {
        assert_eq!(shown(0), Step::ALL);
        assert_eq!(progress(Step::Welcome, 0), None);
        assert_eq!(progress(Step::Point, 0).as_deref(), Some("1 of 4"));
        assert_eq!(progress(Step::Autostart, 0).as_deref(), Some("4 of 4"));
        assert_eq!(Step::ALL.last(), Some(&Step::Autostart));
    }

    #[test]
    fn what_is_asked_follows_where_the_user_is() {
        let rest = Scene::default();
        let selecting = Scene {
            selecting: true,
            ..rest
        };
        let theme = Scene {
            on_theme_page: true,
            ..rest
        };
        assert_eq!(ask(Step::Point, rest), Ask::PressSelect);
        assert_eq!(ask(Step::Point, selecting), Ask::PointAtDesktop);
        assert_eq!(ask(Step::Theme, rest), Ask::OpenTheme);
        assert_eq!(ask(Step::Theme, theme), Ask::ChangeTheme);
        // Leaving the page brings back the way to it.
        assert_eq!(ask(Step::Theme, selecting), Ask::OpenTheme);
    }

    #[test]
    fn a_gesture_has_a_control_or_a_button_except_the_one_on_the_desktop() {
        for ask in ASKS {
            let told = ask.mark().is_some() || ask.button().is_some();
            assert_eq!(told, ask != Ask::PointAtDesktop, "{ask:?}");
        }
    }

    #[test]
    fn the_words_are_short_and_calm() {
        for ask in ASKS {
            let (title, text) = ask.words();
            assert!(title.chars().count() <= 40, "{title}");
            assert!(text.chars().count() <= 90, "{text}");
            // No exclamation mark (design system, section 9).
            assert!(!title.contains('!') && !text.contains('!'), "{ask:?}");
        }
    }

    #[test]
    fn a_bubble_goes_under_its_control_else_over_it_and_stays_in_the_window() {
        let (size, view) = ((320., 130.), (900., 640.));
        assert_eq!(
            placed(Some((400., 40., 80., 30.)), false, size, view),
            (280., 84.)
        );
        // `Save`, at the foot and the right edge.
        let (left, top) = placed(Some((830., 600., 60., 30.)), false, size, view);
        assert_eq!((left, top), (900. - 320. - MARGIN, 600. - GAP - 130.));
        // An entry of the column: beside it.
        assert_eq!(
            placed(Some((8., 90., 250., 34.)), true, size, view),
            (8. + 250. + GAP, 90.)
        );
        assert_eq!(placed(None, false, size, view), (290., 255.));
        // A window too short for it: its head stays in view.
        assert_eq!(placed(None, false, size, (200., 100.)), (MARGIN, MARGIN));
    }

    #[test]
    fn a_control_scrolled_out_is_not_pointed_at() {
        assert!(in_view((10., 10., 50., 20.), (300., 300.)));
        assert!(!in_view((10., -15., 50., 20.), (300., 300.)));
        assert!(!in_view((10., 290., 50., 20.), (300., 300.)));
    }

    #[test]
    fn the_marks_of_a_frame_are_those_of_the_one_before() {
        let area = Bounds::new(gpui::point(px(1.), px(2.)), gpui::size(px(3.), px(4.)));
        let mut marks = Marks::default();
        assert!(marks.note(Mark::Save, area));
        marks.turn();
        assert_eq!(marks.last.get(&Mark::Save), Some(&area));
        assert!(!marks.note(Mark::Save, area));
        marks.turn();
        marks.turn();
        assert!(marks.last.is_empty(), "a control not drawn is forgotten");
    }

    #[test]
    fn the_test_variable_opens_the_tour_at_a_step_or_silences_it() {
        assert_eq!(forced("0"), None);
        assert_eq!(forced("no"), None);
        assert_eq!(forced("1").map(|open| open.step), Some(Step::Welcome));
        assert_eq!(forced("3").map(|open| open.step), Some(Step::Theme));
        assert_eq!(forced("9").map(|open| open.step), Some(Step::Autostart));
    }

    #[test]
    fn the_first_launch_opens_the_tour_once_and_the_variable_wins() {
        let first = opening(None, true, 0).expect("the first launch opens it");
        assert_eq!((first.step, first.forced), (Step::Welcome, false));
        // Seen (finished, skipped or escaped): the first launch does not show it twice.
        assert_eq!(opening(None, true, TOUR_EDITION), None);
        // A plain launch never opens it.
        assert_eq!(opening(None, false, 0), None);
        assert_eq!(opening(Some("0"), true, 0), None);
        let forced = opening(Some("5"), false, TOUR_EDITION).expect("the variable opens it");
        assert_eq!((forced.step, forced.forced), (Step::Autostart, true));
    }

    #[test]
    fn an_update_shows_only_the_steps_of_the_editions_not_seen() {
        // The current edition seen: nothing left to show.
        assert!(shown(TOUR_EDITION).is_empty());
        // No step comes from an edition that does not exist yet.
        assert!(
            Step::ALL
                .iter()
                .all(|step| (1..=TOUR_EDITION).contains(&step.edition()))
        );
    }
}
