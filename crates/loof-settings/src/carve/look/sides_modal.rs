//! The row of a block of sides or corners and its modal.
//!
//! A row that heads a block (`Border width`, `Radius` of a Bar, the `Padding` of a module) leads its
//! control with an icon button: `Set each side`, `Set each corner`. It opens a modal with one line
//! per member, each with the control of the page (a slider and its field, a colour picker, and the
//! strip of a `Radius`). Nothing is a draft of its own: every edit goes into the draft like a row's,
//! one step per gesture, and while the modal is open a write is the member's alone (the first
//! member's id is the row's: [`write_now`](super::actions::write_now) would fan it out).
//!
//! When the sides differ the shared control of the row is off and reads them joined
//! (`0 · 0 · 1 · 0 px`), and the button alone is lit, in `info`. `Make all sides equal` gives every
//! member the largest value (the first side's color), as one step, and the modal stays open to show it.

use gpui::{
    AnyElement, Context, FocusHandle, FontWeight, IntoElement, ParentElement, SharedString, Styled,
    Window, div, px,
};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::dialog::Dialog;
use loof_gpui_kit::icons::Icon;
use loof_gpui_kit::tokens::tokens;
use loof_settings_model::registry::Compose;
use loof_settings_model::theme_editor::look::{ComposeBlock, RowModel, equal_writes};

use super::row_view::layout;
use super::tiers_view::RowControl;
use crate::app::Shell;

/// The width of the modal: a name, and the strip of a corner beside a slider whose track is
/// [`loof_gpui_kit::slider::ROW_TRACK_COMFORT`] long at least.
const WIDTH: f32 = 600.;

/// The modal while it is open.
#[derive(Debug)]
pub(crate) struct SidesModal {
    /// The row of the block, by the id of its first member.
    pub head: String,
    /// The button that opened it: the focus goes back there when it closes.
    pub opener: Option<FocusHandle>,
}

/// What the button of a block says, for the tooltip.
pub(crate) fn open_label(kind: Compose) -> &'static str {
    match kind {
        Compose::Sides => "Set each side",
        Compose::Corners => "Set each corner",
    }
}

/// The glyph of the button of a block: four detached sides, or four detached corners.
pub(crate) fn block_icon(kind: Compose) -> Icon {
    match kind {
        Compose::Sides => Icon::ShapeEach,
        Compose::Corners => Icon::ShapeCorners,
    }
}

/// What `Make all … equal` says.
pub(crate) fn equal_label(kind: Compose) -> &'static str {
    match kind {
        Compose::Sides => "Make all sides equal",
        Compose::Corners => "Make all corners equal",
    }
}

impl Shell {
    /// The button that leads the control of the row `row`, head of `block`.
    pub(crate) fn look_sides_button(
        &mut self,
        row: &RowModel,
        block: &ComposeBlock,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = tokens(cx);
        let focus = window
            .use_keyed_state(
                SharedString::from(format!("look-sides-focus-{}", row.id)),
                cx,
                |_, cx| cx.focus_handle(),
            )
            .read(cx)
            .clone();
        let (entity, head, opener) = (cx.entity(), row.id.clone(), focus.clone());
        // The glyph says the kind and never changes shape; the split state is the highlight's.
        let icon = block_icon(block.kind);
        Button::icon_button(SharedString::from(format!("look-sides-{}", row.id)), icon)
            .small()
            .ghost()
            .tooltip(open_label(block.kind))
            .highlight(block.split.then_some(t.colors.info))
            .focus_handle(focus)
            .on_click(move |_, cx| {
                let (head, opener) = (head.clone(), opener.clone());
                entity.update(cx, |shell, cx| shell.look_sides_open(head, opener, cx));
            })
            .into_any_element()
    }

    /// The button of the row `head` was pressed: the modal opens on its block.
    pub(crate) fn look_sides_open(
        &mut self,
        head: String,
        opener: FocusHandle,
        cx: &mut Context<Self>,
    ) {
        if self.look.sides.is_some() {
            return;
        }
        // A gesture still open (a field not left yet) ends here, so that nothing is joined to it.
        if let Some(open) = self.look.gesture_on().map(str::to_owned) {
            self.look_commit(&open, cx);
        }
        self.look.sides = Some(SidesModal {
            head,
            opener: Some(opener),
        });
        cx.notify();
    }

    /// `Done`, Escape, a click outside: the modal closes, the focus goes back to the button. Every
    /// edit was already written.
    pub(crate) fn look_sides_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(modal) = self.look.sides.take() else {
            return;
        };
        if let Some(opener) = &modal.opener {
            window.focus(opener);
        }
        cx.notify();
    }

    /// `Make all sides equal`: the members take the same value, in one step.
    pub(crate) fn look_sides_equal(&mut self, cx: &mut Context<Self>) {
        let writes = self
            .look
            .sides
            .as_ref()
            .and_then(|modal| self.look.block_rows.get(&modal.head))
            .and_then(|head| head.block.as_ref())
            .map(equal_writes)
            .unwrap_or_default();
        self.look_write_equal(&writes, cx);
    }

    /// The modal, over the window, while it is open. It closes itself when the page no longer has
    /// the block (another object was selected).
    pub(crate) fn look_sides_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let head = self.look.sides.as_ref()?.head.clone();
        let Some((title, block)) = self
            .look
            .block_rows
            .get(&head)
            .and_then(|entry| Some((entry.row.label.clone(), entry.block.clone()?)))
        else {
            self.look.sides = None;
            return None;
        };
        let t = tokens(cx);
        let lines: Vec<AnyElement> = block
            .rows
            .iter()
            .map(|member| self.look_side_line(member, window, cx))
            .collect();
        let (equal, done, dismiss) = (cx.entity(), cx.entity(), cx.entity());
        let make_equal = Button::new("look-sides-equal", equal_label(block.kind))
            .icon(Icon::ShapeOne)
            .small()
            .disabled(!block.split || !self.settings.appearance_available())
            .on_click(move |_, cx| {
                equal.update(cx, |shell, cx| shell.look_sides_equal(cx));
            });
        let finish = Button::new("look-sides-done", "Done")
            .primary()
            .small()
            .on_click(move |window, cx| {
                done.update(cx, |shell, cx| shell.look_sides_close(window, cx));
            });
        Some(
            Dialog::new("look-sides")
                .title(title)
                .width(WIDTH)
                // A line may hold a color picker or a select, whose panel is deferred.
                .in_flow()
                .dismiss_on_scrim(true)
                .on_dismiss(move |window, cx| {
                    dismiss.update(cx, |shell, cx| shell.look_sides_close(window, cx));
                })
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .border_t_1()
                        .border_color(t.colors.border_subtle)
                        .children(lines),
                )
                .action(make_equal)
                .action(div().flex_1())
                .action(finish)
                .into_any_element(),
        )
    }

    /// The line of one side or corner: its name, and the control of the page. A side that is a dead
    /// lever (the color of a side with no border) is shown off, with the reason the registry gives
    /// (`Border width is 0`), so that it is seen why it takes no value.
    fn look_side_line(
        &mut self,
        member: &RowModel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = tokens(cx);
        let reason = member.dead.as_ref().map(|reason| reason.words());
        // A slider has the column of every slider (owner's decision of 6 Dec).
        let slider = reason.is_none() && super::row_view::is_slider_row(member);
        let cell = if slider {
            self.look_slider_column(member, None, None, window, cx)
                .cell()
        } else if reason.is_some() {
            RowControl {
                line: self.look_control_with(member, None, true, window, cx),
                width: layout::control_of(member),
                narrowest: layout::control_of(member),
            }
            .cell()
        } else {
            self.look_row_control(member, false, None, None, window, cx)
                .cell()
        };
        let name = div()
            .flex_1()
            .min_w(px(super::tiers_view::LABEL_MIN))
            .flex()
            .flex_col()
            .child(
                div()
                    .text_size(px(t.typography.label))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(if reason.is_some() {
                        t.colors.text_muted
                    } else {
                        t.colors.text
                    })
                    .child(SharedString::from(member.label.clone())),
            )
            .children(reason.map(|reason| {
                div()
                    .text_size(px(t.typography.small))
                    .text_color(t.colors.text_muted)
                    .child(SharedString::from(reason))
            }));
        div()
            .w_full()
            .flex()
            .flex_col()
            .py(px(4.))
            .border_b_1()
            .border_color(t.colors.border_subtle)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .min_h(px(36.))
                    .child(name)
                    .child(cell),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_button_and_the_footer_name_what_they_set() {
        assert_eq!(open_label(Compose::Sides), "Set each side");
        assert_eq!(open_label(Compose::Corners), "Set each corner");
        assert_eq!(equal_label(Compose::Sides), "Make all sides equal");
        assert_eq!(equal_label(Compose::Corners), "Make all corners equal");
    }

    #[test]
    fn the_glyph_of_the_button_says_the_kind() {
        assert_eq!(block_icon(Compose::Sides), Icon::ShapeEach);
        assert_eq!(block_icon(Compose::Corners), Icon::ShapeCorners);
    }
}
