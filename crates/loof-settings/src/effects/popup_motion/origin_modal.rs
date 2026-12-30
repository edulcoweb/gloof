//! The modal of the origin: where the popup opens from. The popup drawn as a rectangle with
//! its nine points (its corners, the middles of its sides, its center), and, beside it, the two
//! origins that are not a point of the popup: the trigger it opens from and the pointer.

use gpui::{AnyElement, Context, IntoElement, SharedString, div, prelude::*, px};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::dialog::Dialog;
use loof_gpui_kit::tokens::tokens;
use loof_settings_model::effects::EffectInfo;
use loof_style::popup_score::Origin;

use super::page::{faint, origin_label, write_origin};
use crate::app::Shell;

/// The popup of the modal, px.
const POPUP: (f32, f32) = (240., 150.);
/// A point, px.
const POINT: f32 = 18.;
const WIDTH: f32 = 440.;

/// The modal for `origin`, the one written now.
pub(super) fn modal(
    origin: Origin,
    effect: EffectInfo,
    surface: Option<String>,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = tokens(cx);
    let c = t.colors;
    let entity = cx.entity();
    let choose = {
        let (entity, effect, surface) = (entity.clone(), effect.clone(), surface.clone());
        move |picked: Origin| {
            let (entity, effect, surface) = (entity.clone(), effect.clone(), surface.clone());
            move |_: &mut gpui::Window, cx: &mut gpui::App| {
                entity.update(cx, |shell, cx| {
                    write_origin(shell, &effect, surface.as_deref(), picked, cx);
                });
            }
        }
    };
    let points = (0..9u8).map(|index| {
        let (column, row) = (f32::from(index % 3), f32::from(index / 3));
        let picked = Origin::Point(index);
        let chosen = origin == picked;
        let on_click = choose(picked);
        div()
            .id(SharedString::from(format!("pm-origin-point-{index}")))
            .absolute()
            .left(px(column * POPUP.0 / 2. - POINT / 2.))
            .top(px(row * POPUP.1 / 2. - POINT / 2.))
            .size(px(POINT))
            .rounded_full()
            .border_2()
            .border_color(if chosen { c.primary_300 } else { c.text_muted })
            .bg(if chosen { c.primary_400 } else { c.surface })
            .cursor_pointer()
            .hover(|point| point.border_color(c.primary_300))
            .tooltip(loof_gpui_kit::tooltip::tooltip_text(origin_label(picked)))
            .on_click(move |_, window, cx| on_click(window, cx))
    });
    let popup = div()
        .relative()
        .flex_none()
        .w(px(POPUP.0))
        .h(px(POPUP.1))
        .m(px(POINT))
        .rounded(px(t.radii.md))
        .border_1()
        .border_color(faint(&t))
        .bg(c.card_bg)
        .children(points);
    let other = |picked: Origin, label: &'static str, id: &'static str| {
        let on_click = choose(picked);
        Button::new(id, label)
            .small()
            .selected(origin == picked)
            .on_click(on_click)
    };
    let others = div()
        .flex()
        .flex_col()
        .gap(px(t.spacing.xs))
        .child(
            div()
                .text_size(px(t.typography.small))
                .text_color(c.text_muted)
                .child("Or from"),
        )
        .child(other(Origin::Trigger, "Trigger", "pm-origin-trigger"))
        .child(other(Origin::Cursor, "Cursor", "pm-origin-cursor"));
    let done = {
        let entity = entity.clone();
        Button::new("pm-origin-done", "Done")
            .primary()
            .on_click(move |_, cx| {
                entity.update(cx, |shell, cx| shell.popup_motion_origin_close(cx));
            })
    };
    let dismiss = entity.clone();
    Dialog::new("pm-origin")
        .title("Origin")
        .description("Where the popup opens from, and leaves toward.")
        .width(WIDTH)
        .dismiss_on_scrim(true)
        .on_dismiss(move |_, cx| {
            dismiss.update(cx, |shell, cx| shell.popup_motion_origin_close(cx));
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(t.spacing.lg))
                .child(popup)
                .child(others),
        )
        .action(div().flex_1())
        .action(done)
        .into_any_element()
}
