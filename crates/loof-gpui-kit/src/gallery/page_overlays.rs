//! Page « Toast, tooltip and dialog ».

use crate::button::Button;
use crate::dialog::{DialogKind, DialogPanel};
use crate::icons::Icon;
use crate::row_window::{
    HeaderButtons, Rich, RowSign, RowTarget, RowWindowContent, WindowAction, WindowBlock,
    WindowForm, WindowRow, WindowValues, floating_frame,
};
use crate::toast::{Toast, ToastCenter, ToastKind};
use crate::tokens::Tokens;
use crate::tooltip::Tooltip;
use gpui::{AnyElement, Context, IntoElement, div, prelude::*, px};

use super::Gallery;
use super::layout::{eid, section};

pub fn render(gallery: &Gallery, t: &Tokens, cx: &mut Context<Gallery>) -> AnyElement {
    let entity = cx.entity();
    let toasts: gpui::Entity<ToastCenter> = gallery.toasts.clone();

    let mut toast_list = div().flex().flex_col().gap(px(10.));
    for kind in ToastKind::ALL {
        let text = match kind {
            ToastKind::Info => "Reloading the style.",
            ToastKind::Success => "Layout saved.",
            ToastKind::Warning => "The core is slow to answer.",
            ToastKind::Error => "Could not reach the core.",
        };
        let toast = Toast::new(eid("toast", kind.label()), kind, text).on_dismiss(|_, _| {});
        toast_list = toast_list.child(if kind == ToastKind::Error {
            toast.action("Retry", |_, _| {})
        } else {
            toast
        });
    }

    let dialog_panel = DialogPanel::new("Discard unsaved changes?")
        .kind(DialogKind::Danger)
        .description("Closing Settings now loses 3 changes in 2 sections. This cannot be undone.")
        .width(460.)
        .action(Button::new("dlg-keep", "Keep editing"))
        .action(Button::new("dlg-discard", "Discard and close").danger());

    let open_entity = entity.clone();
    let live = div()
        .flex()
        .items_center()
        .gap(px(12.))
        .child(
            Button::new("open-dialog", "Open modal dialog").on_click(move |_, cx| {
                open_entity.update(cx, |gallery, cx| {
                    gallery.live.dialog_open = true;
                    cx.notify();
                })
            }),
        )
        .child(Button::new("push-toast", "Show a toast").on_click({
            let toasts = toasts.clone();
            move |_, cx| {
                toasts.update(cx, |center, cx| {
                    center.push(ToastKind::Success, "Layout saved.", cx);
                });
            }
        }))
        .child(
            Button::new("push-error", "Show an error").on_click(move |_, cx| {
                toasts.update(cx, |center, cx| {
                    center.push(ToastKind::Error, "Could not reach the core.", cx);
                });
            }),
        )
        .child(
            Button::icon_button("tip-button", crate::icons::Icon::Help)
                .tooltip("Hover for the tooltip (GPUI delay and placement)"),
        );

    div()
        .child(section(
            t,
            "Toast",
            "stacked bottom-right in the app; shown here in flow",
        ))
        .child(toast_list)
        .child(section(t, "Tooltip", "single shared bubble"))
        .child(
            div()
                .flex()
                .gap(px(14.))
                .child(Tooltip::new("Applied when you save and restart gloof."))
                .child(Tooltip::new("Discard all changes").shortcut("Ctrl+Z")),
        )
        .child(section(
            t,
            "Dialog",
            "card shown in flow; the live button opens the real modal",
        ))
        .child(dialog_panel)
        .child(section(
            t,
            "Window of a row",
            "the target of a row, and its window, here pinned, in its floating form",
        ))
        .child(row_window(t))
        .child(section(
            t,
            "Live",
            "modal traps Tab, Esc closes; toasts fade after a few seconds",
        ))
        .child(live)
        .into_any_element()
}

/// The target of a row with its sign, a row with none, and the window of the first, pinned.
fn row_window(t: &Tokens) -> impl IntoElement {
    let table = |rows: &[(&str, &str, bool)]| {
        WindowValues::Table(
            rows.iter()
                .map(|(label, value, current)| WindowRow {
                    label: (*label).to_owned().into(),
                    value: (*value).to_owned().into(),
                    current: *current,
                })
                .collect(),
        )
    };
    let blocks = vec![
        WindowBlock {
            sign: Some(RowSign::Kept),
            says: Rich::new()
                .name("Panel")
                .text(" has its own value for this setting. A change here does not reach it."),
            values: table(&[("All popups", "Soft", true), ("Panel", "None", false)]),
            actions: vec![
                WindowAction::new(
                    Rich::new()
                        .text("Make ")
                        .name("Panel")
                        .text(" use this value"),
                    Icon::Undo,
                    |_, _| {},
                ),
                WindowAction::new(
                    Rich::new().text("Open in ").name("Panel"),
                    Icon::External,
                    |_, _| {},
                ),
            ],
        },
        WindowBlock {
            sign: Some(RowSign::Unsaved),
            says: Rich::plain("Changed since the last save."),
            values: WindowValues::Change {
                was: "Deep".into(),
                now: "Soft".into(),
            },
            actions: vec![WindowAction::new(
                Rich::plain("Undo"),
                Icon::Undo,
                |_, _| {},
            )],
        },
        WindowBlock {
            sign: None,
            says: Rich::plain("Uses the value of all docks."),
            values: WindowValues::None,
            actions: vec![
                WindowAction::new(
                    Rich::new()
                        .text("Make ")
                        .name("All popups")
                        .text(" use this value"),
                    Icon::ArrowUp,
                    |_, _| {},
                )
                .consequence("Panel and Overlay, which follow it, change too."),
            ],
        },
    ];
    let buttons = HeaderButtons {
        toggle: Some((WindowForm::Pane, std::rc::Rc::new(|_, _| {}))),
        on_close: std::rc::Rc::new(|_, _| {}),
    };
    let content = RowWindowContent::new("gallery-row-window", "Shadow", "Popups › All popups")
        .description(Some("The shadow under a popup."))
        .blocks(blocks)
        .buttons(Some(buttons));
    div()
        .flex()
        .items_start()
        .gap(px(32.))
        .child(
            div()
                .flex()
                .flex_col()
                .child(
                    RowTarget::new(
                        "gallery-target-kept",
                        "Shadow",
                        Some(RowSign::Kept),
                        |_, _| {},
                    )
                    .open(true),
                )
                .child(RowTarget::new(
                    "gallery-target-own",
                    "Corner radius",
                    Some(RowSign::Own),
                    |_, _| {},
                ))
                .child(RowTarget::new(
                    "gallery-target-bare",
                    "Screen",
                    None,
                    |_, _| {},
                )),
        )
        .child(floating_frame(t, "gallery-row-window-frame", content))
}
