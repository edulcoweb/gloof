//! Toasts: brief messages, stacked at the bottom right of the window, which disappear on their own.
//!
//! - [`Toast`]: the look of a toast (a `RenderOnce`, can be shown alone in the gallery).
//! - [`ToastQueue`]: the model (add, close, countdown, pause, cap), without GPUI,
//!   tested separately.
//! - [`ToastCenter`]: the GPUI view that carries the queue, drives the countdown and draws the
//!   stack; to be created once (`cx.new(|_| ToastCenter::new())`) and set as the last child of the
//!   root container; `center.update(cx, |c, cx| c.push(ToastKind::Success, "Saved", cx))` adds one.
//!
//! # Durations
//!
//! A toast disappears on its own. Its duration is that of its kind ([`ToastKind::duration`]):
//!
//! | kind              | duration                  | why                                    |
//! | ----------------- | ------------------------- | -------------------------------------- |
//! | `Info`, `Success` | [`INFO_DURATION`] 5 s     | brief confirmation, read at a glance   |
//! | `Warning`         | [`WARNING_DURATION`] 7 s  | carries a consequence to read          |
//! | `Error`           | [`ERROR_DURATION`] 9 s    | carries the cause and often the fix    |
//!
//! The countdown **stops** as long as the pointer hovers the toast and as long as the keyboard
//! focus is in the toast (its action, its cross): a message that is being read or activated is
//! never lost. It resumes where it stopped. The cross closes at once; Escape too, when the focus is
//! in the toast.
//!
//! A toast that offers a recovery action ("Keep my changes") sets its own duration with
//! [`ToastCenter::push_with_action`]: the caller chooses it according to the delay the action
//! really has (30 s for the adoption of a Settings core state, `UNDO_WINDOW`). The same pause
//! rules apply.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Context, FocusHandle, FontWeight, IntoElement, ParentElement, Render,
    RenderOnce, SharedString, Window, deferred, div, prelude::*, px,
};

use crate::button::{Button, Handler};
use crate::icons::{Icon, icon};
use crate::interaction::{is_key, key};
use crate::tokens::{Tokens, alpha_hsla, tokens};

/// Kind of a toast.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ToastKind {
    #[default]
    Info,
    Success,
    Warning,
    Error,
}

impl ToastKind {
    pub const ALL: [ToastKind; 4] = [
        ToastKind::Info,
        ToastKind::Success,
        ToastKind::Warning,
        ToastKind::Error,
    ];

    pub fn icon(self) -> Icon {
        match self {
            ToastKind::Info => Icon::Info,
            ToastKind::Success => Icon::Check,
            ToastKind::Warning | ToastKind::Error => Icon::Warning,
        }
    }

    pub fn tint(self, t: &Tokens) -> gpui::Hsla {
        match self {
            ToastKind::Info => t.colors.info,
            ToastKind::Success => t.colors.ok,
            ToastKind::Warning => t.colors.warn,
            ToastKind::Error => t.colors.danger,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ToastKind::Info => "info",
            ToastKind::Success => "success",
            ToastKind::Warning => "warning",
            ToastKind::Error => "error",
        }
    }

    /// Standard display duration of the kind: warnings and errors stay longer
    /// than confirmations.
    pub fn duration(self) -> Duration {
        match self {
            ToastKind::Info | ToastKind::Success => INFO_DURATION,
            ToastKind::Warning => WARNING_DURATION,
            ToastKind::Error => ERROR_DURATION,
        }
    }
}

/// Duration of an info or success toast.
pub const INFO_DURATION: Duration = Duration::from_secs(5);
/// Duration of a warning toast.
pub const WARNING_DURATION: Duration = Duration::from_secs(7);
/// Duration of an error toast.
pub const ERROR_DURATION: Duration = Duration::from_secs(9);
/// Countdown step: fine enough for pause and resume to be accurate, coarse enough
/// to cost nothing (one wake-up every 250 ms while a toast is displayed).
const TICK: Duration = Duration::from_millis(250);

// ── Model ─────────────────────────────────────────────────────────────────────────────────────

/// Identifier of a toast in the queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ToastId(pub u64);

#[derive(Clone, Debug, PartialEq)]
pub struct ToastItem {
    pub id: ToastId,
    pub kind: ToastKind,
    pub message: SharedString,
    /// What remains to be displayed; does not go down while the toast is paused.
    pub remaining: Duration,
}

/// Toast queue: arrival order, cap of visible toasts, countdown. The elapsed time
/// is given by the caller ([`ToastQueue::tick`]), which makes the model deterministic to test.
#[derive(Clone, Debug)]
pub struct ToastQueue {
    items: Vec<ToastItem>,
    next_id: u64,
    max_visible: usize,
}

impl ToastQueue {
    pub fn new(max_visible: usize) -> Self {
        Self {
            items: Vec::new(),
            next_id: 1,
            max_visible: max_visible.max(1),
        }
    }

    /// Adds a toast for `lifetime`; beyond the cap, the oldest disappears.
    pub fn push(
        &mut self,
        kind: ToastKind,
        message: impl Into<SharedString>,
        lifetime: Duration,
    ) -> ToastId {
        let id = ToastId(self.next_id);
        self.next_id += 1;
        self.items.push(ToastItem {
            id,
            kind,
            message: message.into(),
            remaining: lifetime,
        });
        while self.items.len() > self.max_visible {
            self.items.remove(0);
        }
        id
    }

    /// Closes a toast; `false` if it no longer exists (already expired or closed).
    pub fn dismiss(&mut self, id: ToastId) -> bool {
        let before = self.items.len();
        self.items.retain(|item| item.id != id);
        self.items.len() != before
    }

    /// Advances the countdown by `elapsed` for each toast that `paused` does not hold back
    /// (hover, focus), removes those whose duration has run out and returns those that left.
    pub fn tick(&mut self, elapsed: Duration, paused: impl Fn(ToastId) -> bool) -> Vec<ToastId> {
        let mut gone = Vec::new();
        for item in &mut self.items {
            if paused(item.id) {
                continue;
            }
            item.remaining = item.remaining.saturating_sub(elapsed);
            if item.remaining.is_zero() {
                gone.push(item.id);
            }
        }
        self.items.retain(|item| !gone.contains(&item.id));
        gone
    }

    pub fn items(&self) -> &[ToastItem] {
        &self.items
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

// ── Aspect ────────────────────────────────────────────────────────────────────────────────────

/// Hover on a toast: `true` when the pointer enters, `false` when it leaves.
type HoverHandler = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// A toast: accent bar, icon, message, optional action and close.
#[derive(IntoElement)]
pub struct Toast {
    id: gpui::ElementId,
    kind: ToastKind,
    message: SharedString,
    action: Option<AnyElement>,
    on_dismiss: Option<Handler>,
    on_hover: Option<HoverHandler>,
    focus: Option<FocusHandle>,
}

impl Toast {
    pub fn new(
        id: impl Into<gpui::ElementId>,
        kind: ToastKind,
        message: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            kind,
            message: message.into(),
            action: None,
            on_dismiss: None,
            on_hover: None,
            focus: None,
        }
    }

    /// The toast's hover starts (`true`) or ends (`false`): the queue stops its countdown
    /// there.
    pub fn on_hover(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_hover = Some(Rc::new(handler));
        self
    }

    /// The toast's focus: what makes it possible to know that one of its buttons is focused.
    pub fn track_focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }

    /// Inline action ("Undo", "Restart now"): a small ghost button.
    pub fn action(
        mut self,
        label: impl Into<SharedString>,
        handler: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.action = Some(
            Button::new((self.id.clone(), "action"), label)
                .ghost()
                .small()
                .on_click(handler)
                .into_any_element(),
        );
        self
    }

    pub fn on_dismiss(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Toast {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let tint = self.kind.tint(&t);
        let id = self.id.clone();
        let escape = self.on_dismiss.clone();
        div()
            .id(self.id)
            .when_some(self.focus.as_ref(), |toast, focus| {
                // The toast's focus is only used to know that one of its buttons has it: clicking
                // its text does not steal the focus from the field being filled in.
                toast
                    .track_focus(focus)
                    .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                        window.prevent_default()
                    })
            })
            .when_some(self.on_hover, |toast, handler| {
                toast.on_hover(move |hovered, window, cx| handler(*hovered, window, cx))
            })
            .when_some(escape, |toast, handler| {
                // Escape, when the focus is in the toast (its action, its cross), closes it.
                toast.on_key_down(move |event, window, cx| {
                    if is_key(&event.keystroke, key::ESCAPE) {
                        handler(window, cx);
                        cx.stop_propagation();
                    }
                })
            })
            .flex()
            .items_center()
            .gap(px(10.))
            .min_w(px(280.))
            .max_w(px(400.))
            .pl(px(12.))
            .pr(px(8.))
            .py(px(8.))
            .border_1()
            .border_color(alpha_hsla(tint, 0.45))
            .rounded(px(t.radii.md))
            .bg(t.colors.overlay)
            .shadow(vec![t.shadows.overlay.clone()])
            .child(icon(self.kind.icon(), px(16.)).text_color(tint))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(t.typography.body))
                    .line_height(px(17.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.colors.text)
                    .child(self.message),
            )
            .children(self.action)
            .when_some(self.on_dismiss, |row, handler| {
                row.child(
                    Button::icon_button((id, "close"), Icon::Close)
                        .ghost()
                        .small()
                        .tooltip("Dismiss")
                        .on_click(move |window, cx| handler(window, cx)),
                )
            })
    }
}

// ── View ──────────────────────────────────────────────────────────────────────────────────────

/// Where the stack of a [`ToastCenter`] sits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToastPlace {
    /// At the bottom right of the parent, 16 px from its edges (which must cover the window): over
    /// whatever is under it.
    #[default]
    Corner,
    /// In the flow of the parent, a column ending at the right: a parent that stacks its children
    /// puts the toasts where it wants them, so that they sit over a control instead of hiding it.
    InFlow,
}

/// View carrying the toast queue. Draws the stack at the bottom right of its parent (which must
/// cover the window), or in its flow ([`ToastPlace`]).
pub struct ToastCenter {
    queue: ToastQueue,
    place: ToastPlace,
    /// The inline action of the toasts that have one ("Keep my changes"), per toast of the queue.
    actions: HashMap<ToastId, ToastAction>,
    /// The pointer is on these toasts: their countdown is stopped.
    hovered: HashSet<ToastId>,
    /// The keyboard focus is in these toasts (read at each draw): same.
    focused: HashSet<ToastId>,
    /// One focus per toast (`track_focus`) to know whether one of its buttons has the focus.
    focus_handles: HashMap<ToastId, FocusHandle>,
    /// The countdown loop is running.
    ticking: bool,
}

/// What a toast's inline action does.
type ActionHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// A toast's inline action: its label and what it does. The toast then closes.
#[derive(Clone)]
struct ToastAction {
    label: SharedString,
    handler: ActionHandler,
}

impl ToastCenter {
    pub fn new() -> Self {
        Self {
            queue: ToastQueue::new(4),
            place: ToastPlace::default(),
            actions: HashMap::new(),
            hovered: HashSet::new(),
            focused: HashSet::new(),
            focus_handles: HashMap::new(),
            ticking: false,
        }
    }

    /// Where the stack sits from the next frame. The parent that moves it draws the center in the
    /// same frame, so nothing is notified.
    pub fn set_place(&mut self, place: ToastPlace) {
        self.place = place;
    }

    /// The displayed messages, from oldest to newest (the keyboard acceptance test notes that a
    /// gesture produced a toast).
    pub fn messages(&self) -> Vec<String> {
        self.queue
            .items()
            .iter()
            .map(|item| item.message.to_string())
            .collect()
    }

    /// Displays a toast for the standard duration of its kind.
    pub fn push(
        &mut self,
        kind: ToastKind,
        message: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> ToastId {
        self.push_for(kind, message, kind.duration(), cx)
    }

    /// Displays a toast with an inline action ("Undo", "Keep my changes") for `lifetime`. Clicking
    /// the action runs it then closes the toast; the action no longer exists when the toast expires
    /// or is closed.
    pub fn push_with_action(
        &mut self,
        kind: ToastKind,
        message: impl Into<SharedString>,
        lifetime: Duration,
        label: impl Into<SharedString>,
        handler: impl Fn(&mut Window, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> ToastId {
        let id = self.push_for(kind, message, lifetime, cx);
        self.actions.insert(
            id,
            ToastAction {
                label: label.into(),
                handler: Rc::new(handler),
            },
        );
        id
    }

    pub fn push_for(
        &mut self,
        kind: ToastKind,
        message: impl Into<SharedString>,
        lifetime: Duration,
        cx: &mut Context<Self>,
    ) -> ToastId {
        let id = self.queue.push(kind, message, lifetime);
        self.forget_gone();
        self.start_ticking(cx);
        cx.notify();
        id
    }

    /// Starts the countdown loop if it is not running: a wake-up every [`TICK`] while
    /// a toast is displayed, then it stops by itself.
    fn start_ticking(&mut self, cx: &mut Context<Self>) {
        if self.ticking {
            return;
        }
        self.ticking = true;
        cx.spawn(async move |this, cx| {
            let mut last = Instant::now();
            loop {
                cx.background_executor().timer(TICK).await;
                let now = Instant::now();
                let elapsed = now - last;
                last = now;
                let more = this
                    .update(cx, |center, cx| center.tick(elapsed, cx))
                    .unwrap_or(false);
                if !more {
                    break;
                }
            }
        })
        .detach();
    }

    /// A beat: time passes for the toasts that neither the pointer nor the focus hold back.
    /// `false` when there is nothing left to count (the loop stops).
    fn tick(&mut self, elapsed: Duration, cx: &mut Context<Self>) -> bool {
        let (hovered, focused) = (&self.hovered, &self.focused);
        let gone = self
            .queue
            .tick(elapsed, |id| hovered.contains(&id) || focused.contains(&id));
        if !gone.is_empty() {
            self.forget_gone();
            cx.notify();
        }
        self.ticking = !self.queue.is_empty();
        self.ticking
    }

    /// The pointer enters or leaves a toast.
    fn set_hovered(&mut self, id: ToastId, hovered: bool) {
        if hovered {
            self.hovered.insert(id);
        } else {
            self.hovered.remove(&id);
        }
    }

    pub fn dismiss(&mut self, id: ToastId, cx: &mut Context<Self>) {
        self.queue.dismiss(id);
        self.forget_gone();
        cx.notify();
    }

    /// What remains to be displayed of a toast (the acceptance test notes that the countdown
    /// advances, or that it is stopped).
    pub fn remaining(&self, id: ToastId) -> Option<Duration> {
        self.queue
            .items()
            .iter()
            .find(|item| item.id == id)
            .map(|item| item.remaining)
    }

    /// The toast is paused (hover or focus).
    pub fn is_paused(&self, id: ToastId) -> bool {
        self.hovered.contains(&id) || self.focused.contains(&id)
    }

    /// Beats the countdown by `elapsed` without waiting for the clock (the automatic
    /// acceptance test does not wait 5 s: it advances time and notes that the toast leaves,
    /// or stays).
    pub fn advance(&mut self, elapsed: Duration, cx: &mut Context<Self>) {
        self.tick(elapsed, cx);
    }

    /// Simulates hovering a toast (automatic acceptance test: no real mouse).
    pub fn hover(&mut self, id: ToastId, hovered: bool) {
        self.set_hovered(id, hovered);
    }

    /// The toast is still displayed.
    pub fn is_showing(&self, id: ToastId) -> bool {
        self.queue.items().iter().any(|item| item.id == id)
    }

    /// Forgets everything that belonged to a toast that left (expired, closed or evicted by the
    /// cap): its action, its hover, its focus.
    fn forget_gone(&mut self) {
        let queue = &self.queue;
        let alive = |id: &ToastId| queue.items().iter().any(|item| item.id == *id);
        self.actions.retain(|id, _| alive(id));
        self.hovered.retain(alive);
        self.focused.retain(alive);
        self.focus_handles.retain(|id, _| alive(id));
    }

    /// The label of a toast's inline action, if it has one.
    pub fn action_label(&self, id: ToastId) -> Option<&str> {
        self.actions.get(&id).map(|action| action.label.as_ref())
    }

    /// Runs a toast's inline action like a click (the automatic acceptance test), then closes
    /// it. `false` without an action. The action runs **outside** the center's borrow: it can
    /// itself display or close toasts.
    pub fn trigger_action(
        center: &gpui::Entity<Self>,
        id: ToastId,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let Some(action) = center.read(cx).actions.get(&id).cloned() else {
            return false;
        };
        (action.handler)(window, cx);
        center.update(cx, |center, cx| center.dismiss(id, cx));
        true
    }

    pub fn queue(&self) -> &ToastQueue {
        &self.queue
    }
}

impl Default for ToastCenter {
    fn default() -> Self {
        Self::new()
    }
}

impl Render for ToastCenter {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.queue.is_empty() {
            return div().into_any_element();
        }
        let entity = cx.entity();
        // Both sides are 16 px from the edges: a toast never grows wider than the window.
        let mut stack = match self.place {
            ToastPlace::Corner => div()
                .absolute()
                .left(px(16.))
                .right(px(16.))
                .bottom(px(16.)),
            ToastPlace::InFlow => div().flex_none().px(px(16.)).pb(px(8.)),
        }
        .flex()
        .flex_col()
        .items_end()
        .gap(px(8.))
        // In the flow of a sheet, a press on a toast is not a press on the veil behind it.
        .when(self.place == ToastPlace::InFlow, |stack| {
            stack.on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        });
        for item in self.queue.items() {
            let id = item.id;
            let entity = entity.clone();
            let focus = self
                .focus_handles
                .entry(id)
                .or_insert_with(|| cx.focus_handle())
                .clone();
            // The focus is in the toast (its action, its cross): the countdown waits.
            if focus.contains_focused(window, cx) {
                self.focused.insert(id);
            } else {
                self.focused.remove(&id);
            }
            let mut toast =
                Toast::new(("toast", id.0), item.kind, item.message.clone()).track_focus(&focus);
            if let Some(action) = self.actions.get(&id).cloned() {
                let entity = entity.clone();
                toast = toast.action(action.label, move |window, cx| {
                    (action.handler)(window, cx);
                    entity.update(cx, |center, cx| center.dismiss(id, cx));
                });
            }
            let hover = entity.clone();
            stack = stack.child(
                toast
                    .on_hover(move |hovered, _, cx| {
                        hover.update(cx, |center, _| center.set_hovered(id, hovered));
                    })
                    .on_dismiss(move |_, cx| {
                        entity.update(cx, |center, cx| center.dismiss(id, cx))
                    }),
            );
        }
        match self.place {
            ToastPlace::Corner => deferred(stack).with_priority(20).into_any_element(),
            ToastPlace::InFlow => stack.into_any_element(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEC: Duration = Duration::from_secs(1);

    fn never(_: ToastId) -> bool {
        false
    }

    #[test]
    fn toasts_expire_when_their_countdown_ends() {
        let mut queue = ToastQueue::new(4);
        let a = queue.push(ToastKind::Info, "a", 4 * SEC);
        let b = queue.push(ToastKind::Error, "b", 8 * SEC);
        assert!(queue.tick(3 * SEC, never).is_empty());
        assert_eq!(queue.tick(SEC, never), vec![a]);
        assert_eq!(queue.items().len(), 1);
        assert_eq!(queue.tick(4 * SEC, never), vec![b]);
        assert!(queue.is_empty());
    }

    #[test]
    fn a_paused_toast_keeps_its_remaining_time_and_resumes_where_it_stopped() {
        let mut queue = ToastQueue::new(4);
        let held = queue.push(ToastKind::Success, "held", 5 * SEC);
        let free = queue.push(ToastKind::Success, "free", 5 * SEC);
        // Two seconds with the pointer on the first, then three without: it has 2 s left.
        assert!(queue.tick(2 * SEC, |id| id == held).is_empty());
        assert_eq!(queue.tick(3 * SEC, never), vec![free]);
        assert_eq!(
            queue.items()[0].remaining,
            2 * SEC,
            "resumes where it stopped"
        );
        assert!(
            queue.tick(60 * SEC, |id| id == held).is_empty(),
            "while paused, it never leaves"
        );
        assert_eq!(queue.tick(2 * SEC, never), vec![held]);
    }

    #[test]
    fn cap_evicts_the_oldest_first() {
        let mut queue = ToastQueue::new(2);
        queue.push(ToastKind::Info, "1", 10 * SEC);
        queue.push(ToastKind::Info, "2", 10 * SEC);
        queue.push(ToastKind::Info, "3", 10 * SEC);
        let messages: Vec<_> = queue
            .items()
            .iter()
            .map(|i| i.message.to_string())
            .collect();
        assert_eq!(messages, ["2", "3"]);
    }

    #[test]
    fn dismiss_reports_whether_the_toast_still_existed() {
        let mut queue = ToastQueue::new(4);
        let id = queue.push(ToastKind::Success, "x", SEC);
        assert!(queue.dismiss(id));
        assert!(!queue.dismiss(id), "already closed");
        // An id is never reused.
        let next = queue.push(ToastKind::Success, "y", SEC);
        assert_ne!(next, id);
    }

    #[test]
    fn standard_durations_are_a_few_seconds_and_longer_for_trouble() {
        assert_eq!(ToastKind::Info.duration(), Duration::from_secs(5));
        assert_eq!(ToastKind::Success.duration(), Duration::from_secs(5));
        assert!(ToastKind::Warning.duration() > ToastKind::Success.duration());
        assert!(ToastKind::Error.duration() > ToastKind::Warning.duration());
        // No kind stays half a minute: the recovery action sets its own duration.
        assert!(
            ToastKind::ALL
                .iter()
                .all(|kind| kind.duration() < Duration::from_secs(15))
        );
    }
}
