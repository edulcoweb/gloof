//! The foot of the window, the same in Carve and in Settings: the count of what the
//! drafts hold on the left, `Discard` and `Save` on the right, a rule on top. `Save` never moves, so
//! it is always in the same corner. Carve adds `Compare` and says what a gesture in progress is doing
//! in place of the count; Settings has no `Compare`, and says only what a drag on Home's map does.
//!
//! ```text
//! 2 changes                                  [Compare] [Discard] [Save]
//! ```
//!
//! `Discard` exists only with a draft, and nothing brings the drafts back: a first press asks
//! (`Discard all?`), and leaving the button takes the question back. The one rule serves the foot
//! and the recap sheet alike.

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px,
};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::ellipsis::Ellipsis;
use loof_gpui_kit::tokens::Tokens;

use crate::app::Shell;
use crate::chrome::unsaved_changes_text;

/// What the foot says when the drafts are empty.
const NOTHING_TO_SAVE: &str = "Nothing to save";

/// The height of the foot. It is the header's: the two frame the page at the same size.
pub(crate) fn footer_height(t: &Tokens) -> f32 {
    t.spacing.header_height
}

impl Shell {
    /// The foot of the window. Carve (`Mode::Compact`) adds `Compare` and the line of a gesture in
    /// progress (a drag on a mark, Pick); Settings is always the plain foot.
    pub(crate) fn render_footer(&mut self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        // The full window does not fold for a Place: the foot says what is placed and what to click.
        if self.is_extended()
            && let Some(line) = self.fold_line()
        {
            return self.place_foot(t, line, |shell, _, cx| shell.end_placing(cx), cx);
        }
        // `Place` of an object of Home's map: the same line.
        if let Some(line) = self.home_place_line() {
            return self.place_foot(t, line, Shell::home_cancel_carry, cx);
        }
        let entity = cx.entity();
        let carve = self.on_carve_page();
        let trying = self.settings.trying_on().is_some();
        let count: usize = self
            .settings
            .pending_changes()
            .iter()
            .map(|change| change.count)
            .sum();
        let summary = if count == 0 {
            NOTHING_TO_SAVE.to_owned()
        } else {
            unsaved_changes_text(count)
        };
        // Pick says what it is doing here, so that switching it on moves nothing in the window.
        // Neither a gesture nor Pick outlives the switch to Settings.
        // A drag on Home's map says what a release does.
        let status = if carve {
            self.look_status_line(t)
                .or_else(|| self.pick_status_line(t))
        } else {
            self.home_carry_status(t)
        };
        // While `Hold to compare` is held the count says what the desktop shows; the buttons
        // stay where they are, so nothing moves under the pointer.
        let summary = if carve && self.carve.compare.is_held() {
            crate::carve::compare::SHOWING_SAVED.to_owned()
        } else {
            summary
        };
        div()
            .id("footer")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(t.spacing.sm))
            .h(px(footer_height(t)))
            .px(px(t.spacing.page_padding))
            .border_t_1()
            .border_color(t.colors.border_subtle)
            .bg(t.colors.bg)
            // While a gesture is in progress the status line takes the place of the count
            // (`Glass highlight 82 % · release to write · Esc cancels`). Otherwise the state of the
            // draft sits right before the buttons it is about, whatever the width.
            .child(match status {
                Some(line) => div().flex_1().min_w_0().child(line),
                None => div().flex_1().min_w_0().flex().justify_end().child(
                    div()
                        .id("footer-summary")
                        .min_w_0()
                        .ellipsis()
                        .text_size(px(t.typography.small))
                        .text_color(t.colors.text_muted)
                        .child(SharedString::from(summary)),
                ),
            })
            .children(if carve { self.compare_button(cx) } else { None })
            // A Setup is being tried on: `Keep` and `Go back` are the two ways out, so the foot
            // counts the changes and offers neither `Discard` nor `Save`.
            .children(
                (count > 0 && !trying).then(|| self.discard_button("discard", "discard-slot", cx)),
            )
            .children((!trying).then(|| {
                self.tour_marked(crate::tour::Mark::Save, self.save_button("save", &entity))
            }))
            .into_any_element()
    }

    /// The foot of the full window while something is placed (`Placing Dock · Click an edge ·
    /// Cancel`): the line the column folds to, in the place of the count and of the
    /// buttons. Nothing is saved, compared or discarded in the middle of a Place; `Cancel` and `Esc`
    /// end it (`cancel`).
    fn place_foot(
        &mut self,
        t: &Tokens,
        (what, hint): (String, &'static str),
        cancel: fn(&mut Shell, &mut gpui::Window, &mut Context<Shell>),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = cx.entity();
        div()
            .id("footer")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(t.spacing.sm))
            .h(px(footer_height(t)))
            .px(px(t.spacing.page_padding))
            .border_t_1()
            .border_color(t.colors.border_subtle)
            .bg(t.colors.bg)
            .child(
                div()
                    .id("carve-place-line")
                    .flex_none()
                    .whitespace_nowrap()
                    .text_size(px(t.typography.small))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.colors.text_strong)
                    .child(SharedString::from(what)),
            )
            .child(
                div().flex_1().min_w_0().child(
                    div()
                        .ellipsis()
                        .text_size(px(t.typography.small))
                        .text_color(t.colors.text_muted)
                        .child(hint),
                ),
            )
            .child(
                Button::new("opt-place-cancel", "Cancel")
                    .small()
                    .on_click(move |window, cx| {
                        entity.update(cx, |shell, cx| cancel(shell, window, cx))
                    }),
            )
            .into_any_element()
    }

    /// `Discard`: nothing brings the drafts back, so a first press asks and leaving the button takes
    /// the question back. `id` and `slot` tell the foot's button from the sheet's.
    pub(crate) fn discard_button(
        &self,
        id: &'static str,
        slot: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = cx.entity();
        let armed = self.carve.discard_armed;
        let button =
            Button::new(id, if armed { "Discard all?" } else { "Discard" }).disabled(self.busy());
        let button = if armed {
            button.danger()
        } else {
            button.ghost()
        };
        let button = button.on_click(move |_, cx| {
            entity.update(cx, |shell, cx| {
                if std::mem::take(&mut shell.carve.discard_armed) {
                    shell.discard_recap(cx);
                } else {
                    shell.carve.discard_armed = true;
                }
                cx.notify();
            });
        });
        div()
            .id(slot)
            .flex_none()
            .on_hover(cx.listener(|shell, hovered: &bool, _, cx| {
                if !hovered && std::mem::take(&mut shell.carve.discard_armed) {
                    cx.notify();
                }
            }))
            .child(button)
            .into_any_element()
    }
}
