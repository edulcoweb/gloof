//! The menu of a Theme's card in `Change Theme` (the gallery of the page `Theme` before it): a
//! right click, the Menu key
//! or `Shift+F10` on a card opens it, where the pointer was pressed or under the card, the focus on
//! its first entry from the keyboard. Its one entry is `Duplicate`
//! ([`Shell::theme_info_duplicate`]): the copy is named in the dialog the Library shares, made at
//! once, its card joins the others, and a dialog then offers to use it. The keyboard is that of the menus of an object ([`menu_key`]).

use gpui::{
    AnchoredPositionMode, AnyElement, Context, Corner, FocusHandle, IntoElement, KeyDownEvent,
    Pixels, Point, SharedString, Window, anchored, deferred, div, point, prelude::*, px,
};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::focus::{Cancel, FocusNext, FocusPrev};
use loof_gpui_kit::tokens::Tokens;

use crate::app::Shell;
use crate::carve::options::{DUPLICATE_ICON, MenuFocus, MenuKey, menu_key, menu_panel};

/// The entries of the menu: `Duplicate`.
const ENTRIES: usize = 1;

/// The menu open on a Theme's card.
#[derive(Clone, Debug)]
pub(crate) struct ThemeCardMenu {
    /// The Theme whose card opened it.
    pub theme: String,
    /// Where the pointer opened it, in the window; `None` from the keyboard: under the card.
    pub at: Option<Point<Pixels>>,
    /// The focus of the card, to give it back.
    pub card: FocusHandle,
    pub focus: MenuFocus,
}

/// Whether a key opens the menu of what has the focus, as on any object of Windows.
pub(crate) fn opens_menu(event: &KeyDownEvent) -> bool {
    let keys = &event.keystroke;
    keys.key == "menu" || (keys.key == "f10" && keys.modifiers.shift)
}

impl Shell {
    /// The focus of the card of `theme`, kept from one frame to the next.
    pub(crate) fn look_theme_card_focus(
        &mut self,
        theme: &str,
        cx: &mut Context<Self>,
    ) -> FocusHandle {
        self.look
            .theme_card_focus
            .entry(theme.to_owned())
            .or_insert_with(|| loof_gpui_kit::focus::tab_stop_handle(cx))
            .clone()
    }

    /// Opens the menu of the card of `theme`: at `at` (the pointer), or under the card with the focus
    /// on its first entry (the keyboard). Not while a Setup is tried on.
    pub(crate) fn look_open_theme_card_menu(
        &mut self,
        theme: &str,
        at: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.refuse_while_trying_on(cx) {
            return;
        }
        let card = self.look_theme_card_focus(theme, cx);
        let focus = MenuFocus::open(ENTRIES, at.is_none(), window, cx);
        self.look.theme_card_menu = Some(ThemeCardMenu {
            theme: theme.to_owned(),
            at,
            card,
            focus,
        });
        cx.notify();
    }

    /// Closes the menu; `refocus`: the focus goes back to the card.
    fn look_close_theme_card_menu(
        &mut self,
        refocus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.look.theme_card_menu.take() else {
            return;
        };
        if refocus {
            window.focus(&menu.card);
        }
        cx.notify();
    }

    fn look_theme_card_menu_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.look.theme_card_menu.as_ref() else {
            return;
        };
        let entries = menu.focus.live().to_vec();
        let current = entries.iter().position(|handle| handle.is_focused(window));
        match menu_key(&event.keystroke.key, current, entries.len()) {
            Some(MenuKey::To(next)) => window.focus(&entries[next]),
            Some(MenuKey::Close) => self.look_close_theme_card_menu(true, window, cx),
            None => return,
        }
        cx.stop_propagation();
    }

    /// The menu of the card of `theme`, if it is open: painted above everything, laid out where the
    /// card ends.
    pub(crate) fn look_theme_card_menu(
        &mut self,
        t: &Tokens,
        theme: &str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self
            .look
            .theme_card_menu
            .clone()
            .filter(|menu| menu.theme == theme)?;
        let busy = self.library.is_busy();
        let entity = cx.entity();
        let source = theme.to_owned();
        let mut duplicate = Button::new("look-theme-card-duplicate", "Duplicate")
            .ghost()
            .small()
            .icon(DUPLICATE_ICON)
            .disabled(busy)
            .tooltip(SharedString::from(
                "An editable copy, in your Themes. Created immediately, no Save needed.",
            ))
            .on_click(move |window, cx| {
                entity.update(cx, |shell, cx| {
                    shell.look_close_theme_card_menu(true, window, cx);
                    shell.theme_info_duplicate(&source, true, cx);
                });
            });
        if let Some(handle) = menu.focus.live().first() {
            duplicate = duplicate.focus_handle(handle.clone());
        }
        let panel = menu_panel(t, "look-theme-card-menu")
            .on_mouse_down_out(cx.listener(|shell, _, window, cx| {
                shell.look_close_theme_card_menu(false, window, cx);
            }))
            .on_key_down(cx.listener(|shell, event: &KeyDownEvent, window, cx| {
                shell.look_theme_card_menu_key(event, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &Cancel, window, cx| {
                shell.look_close_theme_card_menu(true, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &FocusNext, window, cx| {
                shell.look_close_theme_card_menu(true, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &FocusPrev, window, cx| {
                shell.look_close_theme_card_menu(true, window, cx);
            }))
            .child(duplicate);
        let placed = match menu.at {
            Some(at) => anchored()
                .position(at)
                .position_mode(AnchoredPositionMode::Window),
            None => anchored().offset(point(px(t.spacing.md), px(t.spacing.xxs))),
        };
        Some(
            div()
                .absolute()
                .top_full()
                .left_0()
                .size_0()
                .child(
                    deferred(
                        placed
                            .anchor(Corner::TopLeft)
                            .snap_to_window_with_margin(px(8.))
                            .child(panel),
                    )
                    .with_priority(4),
                )
                .into_any_element(),
        )
    }
}
