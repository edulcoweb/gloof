//! Focus, Tab order and action keys: the **sole** keyboard infrastructure of the kit
//! (prerequisite 2).
//!
//! Everything goes through GPUI's actions and `KeyBinding`s: no Win32 subclassing (the host's,
//! in `native.rs`, only serves the shell's popups). Tab and Shift+Tab call
//! `Window::focus_next` / `focus_prev`; the order is GPUI's: first increasing `tab_index`,
//! then tree order. A screen whose controls are written in visual order (top to
//! bottom, left to right) therefore needs no `tab_index`.
//!
//! Setup, once per application: [`bind_keys`] (or [`crate::init`], which also binds the
//! keys of the text field and of the virtualized list); and on the root element of each window:
//! [`tab_navigation`].
//!
//! | Action     | Keys                   | Where                                           |
//! | ---------- | ---------------------- | ----------------------------------------------- |
//! | `FocusNext`| Tab                    | everywhere                                      |
//! | `FocusPrev`| Shift+Tab              | everywhere                                      |
//! | `Activate` | Enter, Space           | elements of context [`ACTIVATABLE_CONTEXT`]     |
//! | `Confirm`  | Enter                  | everywhere (text field)                         |
//! | `Cancel`   | Escape                 | everywhere (text field)                         |
//!
//! GPUI handles **actions before** the `on_key_down` listeners, and an action without a listener
//! lets the key through to the listeners: the kit controls that read their keys themselves
//! (buttons, cards, tabs, dialog) are therefore not bothered by `Confirm` and `Cancel`.
//!
//! # A single infrastructure
//!
//! The text field, the list and the gates on one side, the menus on the other (former `actions`
//! module and its function
//! `focus_root`) each had their own; the merge kept this one, which is a superset
//! (Activate, Confirm, Cancel). The roles are now separated without overlap:
//!
//! - **here**: the global actions and the Tab loop ([`tab_navigation`]);
//! - [`crate::roving`]: a single Tab stop per single-selection group (cards, segments,
//!   tabs), arrow keys moving the focus;
//! - [`crate::interaction`]: the pure key logic (Enter, Space, arrows) and the look of
//!   each state, including the focus ring ([`crate::interaction::Looks`]); [`focus_ring`] is
//!   only the shortcut for an element that has no `Looks`.
//!
//! The focus ring is visible as soon as the element has focus, by keyboard as by mouse: GPUI
//! 0.2.2 has no `:focus-visible` (the keyboard/mouse distinction is a known limitation).

use std::rc::Rc;

use gpui::{
    App, Div, FocusHandle, InteractiveElement, KeyBinding, Stateful, StatefulInteractiveElement,
    Styled, Window, actions,
};

use crate::interaction::{event_is_activation, ring};
use crate::tokens::Tokens;
use crate::virtual_list::{TabDirection, tab_step};

actions!(
    loof_focus,
    [FocusNext, FocusPrev, Activate, Confirm, Cancel]
);

/// Keyboard context of the elements that Enter and Space activate (button, checkbox, list row).
pub const ACTIVATABLE_CONTEXT: &str = "LoofActivatable";

/// Key bindings of the focus; to be called once at application startup.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", FocusNext, None),
        KeyBinding::new("shift-tab", FocusPrev, None),
        KeyBinding::new("enter", Confirm, None),
        KeyBinding::new("escape", Cancel, None),
        KeyBinding::new("enter", Activate, Some(ACTIVATABLE_CONTEXT)),
        KeyBinding::new("space", Activate, Some(ACTIVATABLE_CONTEXT)),
    ]);
}

/// A Tab stop. To force a place outside the tree order, `.tab_index(n)` on the
/// handle (to be avoided: the tree order is the visual order).
pub fn tab_stop_handle(cx: &App) -> FocusHandle {
    cx.focus_handle().tab_stop(true)
}

/// Tab and Shift+Tab on the root element of a window: the focus moves to the next or
/// previous stop, in a loop. Components that trap the focus further down the tree (dialog)
/// take precedence.
///
/// Virtualized lists (`gpui::list`, see [`crate::virtual_list::ListTabs`]) only have stops for their
/// painted rows: after each step, [`tab_step`] scrolls them at the window's edge, so the tour follows
/// the rows' order whatever the scroll, and brings the row that takes the focus into the window.
pub fn tab_navigation<E: InteractiveElement>(element: E) -> E {
    element
        .on_action(|_: &FocusNext, window: &mut Window, cx: &mut App| {
            tab_step(window, cx, TabDirection::Forward);
        })
        .on_action(|_: &FocusPrev, window: &mut Window, cx: &mut App| {
            tab_step(window, cx, TabDirection::Backward);
        })
}

/// A clickable row or card that is also a Tab stop: click, Enter or Space call
/// `on_activate`, and the focus is visible (token ring). The element must have an identifier and a
/// border (`border_1`); without a border the ring is not visible, but the Tab stop remains.
///
/// Settings' object and default lists make them rows: without this, the keyboard does not
/// reach them (parity acceptance test).
pub fn activatable_row(
    element: Stateful<Div>,
    tokens: &Tokens,
    on_activate: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let on_activate = Rc::new(on_activate);
    let on_key = on_activate.clone();
    focus_ring(element, tokens)
        .tab_index(0)
        .cursor_pointer()
        .on_click(move |_, window, cx| on_activate(window, cx))
        .on_key_down(move |event, window, cx| {
            if event_is_activation(event) {
                on_key(window, cx);
                cx.stop_propagation();
            }
        })
}

/// Token focus ring (orchid border and halo, like the `focus` states of
/// [`crate::interaction::Looks`]) for an element without `Looks`. It must have a border
/// (`border_1`) and follow the focus (`track_focus`).
pub fn focus_ring<E: InteractiveElement + Styled>(element: E, tokens: &Tokens) -> E {
    let border = tokens.colors.primary_600;
    let halo = ring(tokens.colors.focus_ring);
    element.focus(move |style| style.border_color(border).shadow(vec![halo]))
}
