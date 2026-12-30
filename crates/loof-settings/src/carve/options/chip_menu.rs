//! The menus of an object that open where it is, and the keyboard every menu of an object has.
//!
//! - A chip of the band: a right click, the Menu key or `Shift+F10` on a chip opens the `⋯`
//!   of the module, the same entries ([`Shell::opt_module_entries`]), without leaving the page of the
//!   object. The module is not selected: its chip keeps a held look while the menu is open. A gesture
//!   is the one of `⋯`: the draft, the toast with `Undo`, the count at the foot; the focus follows
//!   the chip into `STANDBY`, or goes to its neighbour once it is removed.
//! - A row of a Status bar or a Dock on the root, where nothing is selected and so no `⋯`
//!   stands: the same gestures open the entries of the object's `⋯` ([`Shell::opt_object_entries`]).
//!
//! The pointer opens them where it was pressed; the keyboard anchors them on what opened them, the
//! focus on the first entry that can be used. The keyboard is [`menu_key`]'s, for these and for the
//! `⋯` itself: the arrows go from one entry to the other, Home and End to the ends, Escape and Tab
//! close the menu and give the focus back to what opened it.

use gpui::{
    AnchoredPositionMode, AnyElement, Context, Corner, Div, FocusHandle, IntoElement, KeyDownEvent,
    Pixels, Point, Stateful, Window, anchored, deferred, div, point, prelude::*, px,
};
use loof_gpui_kit::focus::{Cancel, FocusNext, FocusPrev};
use loof_gpui_kit::interaction::key;
use loof_gpui_kit::tokens::Tokens;
use loof_settings_model::carve::Object;
use loof_settings_model::objects;

use super::actions::MenuFrom;
use super::module::chip_key;
use super::strip::ChipMenu;
use crate::app::Shell;

/// The most entries the menu of a module has: `Manage applications`, the standby, `Remove`.
const ENTRIES: usize = 3;

/// The most entries the menu of an object has: `Rename`, `Duplicate`, the standby, `Remove`.
pub(crate) const OBJECT_ENTRIES: usize = 4;

/// The entries of an open menu that can take the focus, for the arrows: an entry that cannot be used
/// has none, so the arrows pass it by.
#[derive(Clone, Debug, Default)]
pub(crate) struct MenuFocus {
    /// One handle per entry the menu may draw, created when it opens.
    pub entries: Vec<FocusHandle>,
    /// How many of them the menu gave out.
    pub count: usize,
}

impl MenuFocus {
    /// `count` handles, the first focused when the keyboard opened the menu.
    pub(crate) fn open(
        count: usize,
        keyboard: bool,
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> Self {
        let entries: Vec<FocusHandle> = (0..count).map(|_| cx.focus_handle()).collect();
        if keyboard {
            window.focus(&entries[0]);
        }
        Self { entries, count }
    }

    /// The handles given out.
    pub(crate) fn live(&self) -> &[FocusHandle] {
        &self.entries[..self.count.min(self.entries.len())]
    }

    /// Whether one of the entries has the focus.
    pub(crate) fn holds_focus(&self, window: &Window) -> bool {
        self.live().iter().any(|handle| handle.is_focused(window))
    }
}

/// The menu of a row of the root: the `⋯` of an object, where it is listed.
#[derive(Clone, Debug)]
pub(crate) struct RowMenu {
    /// The Status bar or the Dock whose menu it is.
    pub object: Object,
    /// Where the pointer opened it, in the window; `None` from the keyboard: anchored on the row.
    pub at: Option<Point<Pixels>>,
    /// The focus of the row, to give it back.
    pub row: FocusHandle,
    /// Its entries.
    pub focus: MenuFocus,
}

/// What a key does in a menu of `count` entries, `current` holding the focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuKey {
    /// The focus goes to this entry.
    To(usize),
    /// The menu closes and the focus goes back to what opened it.
    Close,
}

/// The keyboard of a menu of an object: `Down` and `Up` go round, `Home` and `End` reach the ends,
/// `Escape` closes. Any other key is not the menu's.
pub(crate) fn menu_key(name: &str, current: Option<usize>, count: usize) -> Option<MenuKey> {
    if name == key::ESCAPE {
        return Some(MenuKey::Close);
    }
    let last = count.checked_sub(1)?;
    let to = match name {
        key::DOWN => current.map_or(0, |at| if at >= last { 0 } else { at + 1 }),
        key::UP => current.map_or(last, |at| if at == 0 { last } else { at - 1 }),
        key::HOME => 0,
        key::END => last,
        _ => return None,
    };
    Some(MenuKey::To(to))
}

/// The panel of a menu of an object: over the window, its entries in a column.
pub(crate) fn menu_panel(t: &Tokens, id: &'static str) -> Stateful<Div> {
    let c = &t.colors;
    div()
        .id(id)
        .occlude()
        .flex()
        .flex_col()
        .items_start()
        .gap(px(2.))
        .p(px(6.))
        .border_1()
        .border_color(c.border)
        .rounded(px(t.radii.md))
        .bg(c.overlay)
        .shadow(vec![t.shadows.overlay.clone()])
}

impl Shell {
    /// Opens the menu of `module` on its chip `chip`: at `at` (the pointer), or anchored on the chip
    /// with the focus on its first entry (the keyboard). The `⋯` of the page closes.
    pub(crate) fn opt_open_chip_menu(
        &mut self,
        module: Object,
        chip: String,
        at: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let entries: Vec<FocusHandle> = (0..ENTRIES).map(|_| cx.focus_handle()).collect();
        if at.is_none() {
            window.focus(&entries[0]);
        }
        let ui = &mut self.carve.options;
        ui.menu = false;
        ui.armed = None;
        ui.armed_at = None;
        ui.band.menu = Some(ChipMenu {
            module,
            chip,
            at,
            entries,
            count: ENTRIES,
        });
        cx.notify();
    }

    /// Closes the menu of a chip; `refocus`: the focus goes back to the chip.
    pub(crate) fn opt_close_chip_menu(
        &mut self,
        refocus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.carve.options.band.menu.take() else {
            return;
        };
        if self.carve.options.armed.as_ref() == Some(&menu.module) {
            self.carve.options.armed = None;
            self.carve.options.armed_at = None;
        }
        if refocus && let Some(handle) = self.carve.options.band.focus.get(&menu.chip) {
            window.focus(handle);
        }
        cx.notify();
    }

    /// `Put in standby` or `Back on the bar` from the menu of a chip: the page of the object stays,
    /// and the focus follows the chip, which keeps its key in `STANDBY`.
    pub(crate) fn opt_chip_standby(
        &mut self,
        module: Object,
        standby: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keyboard = self.chip_menu_by_keyboard();
        self.opt_close_chip_menu(false, window, cx);
        self.opt_standby_from(module.clone(), standby, true, cx);
        if keyboard {
            self.opt_focus_chip_near(&module, window);
        }
    }

    /// `Remove …` from the menu of a chip: the first press arms it, a second one removes the module,
    /// the page of the object staying; the focus goes to the neighbour.
    pub(crate) fn opt_chip_press_remove(
        &mut self,
        module: Object,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let options = &self.carve.options;
        let armed = options.armed.as_ref() == Some(&module);
        if armed && !super::actions::confirms(options.armed_at, std::time::Instant::now()) {
            return;
        }
        if !armed {
            self.opt_remove_from(module, true, cx);
            return;
        }
        let keyboard = self.chip_menu_by_keyboard();
        self.carve.options.band.menu = None;
        self.opt_remove_from(module.clone(), true, cx);
        if keyboard {
            self.opt_focus_chip_near(&module, window);
        }
    }

    fn chip_menu_by_keyboard(&self) -> bool {
        self.carve
            .options
            .band
            .menu
            .as_ref()
            .is_some_and(|menu| menu.at.is_none())
    }

    /// Gives the focus to the chip at the place of `module`, else to the one before it in its zone:
    /// the chip itself after a standby, its neighbour after a Remove.
    fn opt_focus_chip_near(&mut self, module: &Object, window: &mut Window) {
        let Object::Module {
            kind,
            instance,
            zone,
            index,
            ..
        } = module
        else {
            return;
        };
        let draft = self.settings.config().draft();
        let at = |index: usize| objects::occurrence_at(draft, *kind, instance, *zone, index);
        let target = if at(*index).is_some() {
            Some(*index)
        } else {
            index.checked_sub(1).filter(|before| at(*before).is_some())
        };
        let Some(target) = target else {
            return;
        };
        let key = chip_key(*zone, target);
        if let Some(handle) = self.carve.options.band.focus.get(&key) {
            window.focus(handle);
        }
    }

    /// The arrows, Home and End move the focus from one entry to the other; Escape closes.
    fn opt_chip_menu_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.carve.options.band.menu.as_ref() else {
            return;
        };
        let entries = menu.entries[..menu.count.min(menu.entries.len())].to_vec();
        match step(&entries, event, window) {
            Some(MenuKey::To(next)) => window.focus(&entries[next]),
            Some(MenuKey::Close) => self.opt_close_chip_menu(true, window, cx),
            None => return,
        }
        cx.stop_propagation();
    }

    /// The menu of a chip, painted above everything: its entries are those of `⋯`.
    pub(super) fn opt_chip_menu(
        &mut self,
        t: &Tokens,
        menu: &ChipMenu,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let armed = self.carve.options.armed.as_ref() == Some(&menu.module);
        let items = self.opt_module_entries(&menu.module, armed, true, &menu.entries, cx);
        if let Some(open) = self.carve.options.band.menu.as_mut() {
            open.count = items.len();
        }
        let panel = menu_panel(t, "opt-chip-menu")
            .on_mouse_down_out(cx.listener(|shell, _, window, cx| {
                shell.opt_close_chip_menu(false, window, cx);
            }))
            .on_key_down(cx.listener(|shell, event: &KeyDownEvent, window, cx| {
                shell.opt_chip_menu_key(event, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &Cancel, window, cx| {
                shell.opt_close_chip_menu(true, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &FocusNext, window, cx| {
                shell.opt_close_chip_menu(true, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &FocusPrev, window, cx| {
                shell.opt_close_chip_menu(true, window, cx);
            }))
            .children(items);
        // Above the chip, where the band leaves room: the pointer's point, or the chip's corner.
        let placed = match menu.at {
            Some(at) => anchored()
                .position(at)
                .position_mode(AnchoredPositionMode::Window),
            None => anchored().offset(point(px(0.), px(-4.))),
        };
        deferred(
            placed
                .anchor(Corner::BottomLeft)
                .snap_to_window_with_margin(px(8.))
                .child(panel),
        )
        .with_priority(4)
        .into_any_element()
    }
}

/// The entry a key moves the focus to among `entries`, or `Close`.
fn step(entries: &[FocusHandle], event: &KeyDownEvent, window: &Window) -> Option<MenuKey> {
    let current = entries.iter().position(|handle| handle.is_focused(window));
    menu_key(&event.keystroke.key, current, entries.len())
}

impl Shell {
    // -----------------------------------------------------------------------------------------
    // `⋯`
    // -----------------------------------------------------------------------------------------

    /// Opens the `⋯` menu of the selection, the focus where it is (the keyboard moves it in once its
    /// key is up, [`Self::opt_more_key_up`]). Any other menu of an object closes.
    pub(super) fn opt_open_more(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = MenuFocus::open(OBJECT_ENTRIES, false, window, cx);
        let ui = &mut self.carve.options;
        ui.menu = true;
        ui.armed = None;
        ui.armed_at = None;
        ui.band.menu = None;
        ui.row_menu = None;
        ui.menu_focus = focus;
        ui.more_focus_on_release = false;
        cx.notify();
    }

    /// Closes the `⋯` menu, disarming its `Remove`; `refocus`: the focus goes back to the `⋯`.
    pub(super) fn opt_close_more(
        &mut self,
        refocus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ui = &mut self.carve.options;
        ui.menu = false;
        ui.armed = None;
        ui.armed_at = None;
        if refocus && let Some(handle) = ui.more_focus.as_ref() {
            window.focus(handle);
        }
        cx.notify();
    }

    /// A key on the `⋯` itself: Enter and Space open the menu with the focus in it (or close it), and
    /// while it is open the arrows go into it.
    pub(super) fn opt_more_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ui = &self.carve.options;
        if !ui
            .more_focus
            .as_ref()
            .is_some_and(|handle| handle.is_focused(window))
        {
            return;
        }
        if loof_gpui_kit::interaction::event_is_activation(event) {
            if ui.menu {
                self.opt_close_more(false, window, cx);
            } else {
                // The focus goes in when the key is released: GPUI clicks the focused element on
                // the release of Enter and Space, which would be the first entry.
                self.opt_open_more(window, cx);
                self.carve.options.more_focus_on_release = true;
            }
            cx.stop_propagation();
            return;
        }
        if !ui.menu {
            return;
        }
        let entries = ui.menu_focus.live().to_vec();
        if let Some(MenuKey::To(next)) = step(&entries, event, window) {
            window.focus(&entries[next]);
            cx.stop_propagation();
        }
    }

    /// The release of the key that opened the `⋯` menu: the focus goes to its first entry.
    pub(super) fn opt_more_key_up(
        &mut self,
        event: &gpui::KeyUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ui = &mut self.carve.options;
        if !ui.more_focus_on_release || !loof_gpui_kit::interaction::is_activation(&event.keystroke)
        {
            return;
        }
        ui.more_focus_on_release = false;
        if ui.menu
            && let Some(first) = ui.menu_focus.live().first()
        {
            window.focus(first);
            cx.stop_propagation();
        }
    }

    /// A key in the `⋯` menu.
    pub(super) fn opt_more_menu_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let entries = self.carve.options.menu_focus.live().to_vec();
        match step(&entries, event, window) {
            Some(MenuKey::To(next)) => window.focus(&entries[next]),
            Some(MenuKey::Close) => self.opt_close_more(true, window, cx),
            None => return,
        }
        cx.stop_propagation();
    }

    /// Runs `gesture`, an entry of the `⋯` menu or of a row's: once it has shut the menu, the focus
    /// that was in it goes back to what opened it, the `⋯` or the row.
    pub(super) fn opt_menu_gesture(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        gesture: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>),
    ) {
        let ui = &self.carve.options;
        let (opener, inside) = match &ui.row_menu {
            Some(menu) => (Some(menu.row.clone()), menu.focus.holds_focus(window)),
            None => (ui.more_focus.clone(), ui.menu_focus.holds_focus(window)),
        };
        gesture(self, window, cx);
        let ui = &self.carve.options;
        if inside
            && !ui.menu
            && ui.row_menu.is_none()
            && let Some(opener) = opener
        {
            window.focus(&opener);
        }
    }

    // -----------------------------------------------------------------------------------------
    // A row of the root
    // -----------------------------------------------------------------------------------------

    /// The focus of the row of `object` on the root, kept from one frame to the next.
    pub(crate) fn opt_row_focus(&mut self, object: &Object, cx: &mut Context<Self>) -> FocusHandle {
        self.carve
            .options
            .row_focus
            .entry(object.clone())
            .or_insert_with(|| loof_gpui_kit::focus::tab_stop_handle(cx))
            .clone()
    }

    /// Opens the menu of `object` on its row of the root: at `at` (the pointer), or anchored on the row
    /// with the focus on its first entry (the keyboard). Not while a Setup is tried on.
    pub(crate) fn opt_open_row_menu(
        &mut self,
        object: Object,
        at: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.refuse_while_trying_on(cx) {
            return;
        }
        let row = self.opt_row_focus(&object, cx);
        let focus = MenuFocus::open(OBJECT_ENTRIES, at.is_none(), window, cx);
        let ui = &mut self.carve.options;
        ui.menu = false;
        ui.armed = None;
        ui.armed_at = None;
        ui.band.menu = None;
        ui.row_menu = Some(RowMenu {
            object,
            at,
            row,
            focus,
        });
        cx.notify();
    }

    /// Closes the menu of a row; `refocus`: the focus goes back to the row.
    pub(crate) fn opt_close_row_menu(
        &mut self,
        refocus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.carve.options.row_menu.take() else {
            return;
        };
        if self.carve.options.armed.as_ref() == Some(&menu.object) {
            self.carve.options.armed = None;
            self.carve.options.armed_at = None;
        }
        if refocus {
            window.focus(&menu.row);
        }
        cx.notify();
    }

    /// A key in the menu of a row.
    fn opt_row_menu_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.carve.options.row_menu.as_ref() else {
            return;
        };
        let entries = menu.focus.live().to_vec();
        match step(&entries, event, window) {
            Some(MenuKey::To(next)) => window.focus(&entries[next]),
            Some(MenuKey::Close) => self.opt_close_row_menu(true, window, cx),
            None => return,
        }
        cx.stop_propagation();
    }

    /// The menu of the row of `object`, if it is open: painted above everything, its top left corner
    /// under the row (the keyboard) or on the pointer. Laid out where the row ends.
    pub(crate) fn opt_row_menu(
        &mut self,
        t: &Tokens,
        object: &Object,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self
            .carve
            .options
            .row_menu
            .clone()
            .filter(|menu| menu.object == *object)?;
        let (items, count) =
            self.opt_object_entries(object, MenuFrom::Row, &menu.focus.entries, cx);
        if let Some(open) = self.carve.options.row_menu.as_mut() {
            open.focus.count = count;
        }
        let panel = menu_panel(t, "opt-row-menu")
            .on_mouse_down_out(cx.listener(|shell, _, window, cx| {
                shell.opt_close_row_menu(false, window, cx);
            }))
            .on_key_down(cx.listener(|shell, event: &KeyDownEvent, window, cx| {
                shell.opt_row_menu_key(event, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &Cancel, window, cx| {
                shell.opt_close_row_menu(true, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &FocusNext, window, cx| {
                shell.opt_close_row_menu(true, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &FocusPrev, window, cx| {
                shell.opt_close_row_menu(true, window, cx);
            }))
            .children(items);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arrows_go_round_the_entries_and_home_and_end_reach_the_ends() {
        assert_eq!(menu_key("down", None, 4), Some(MenuKey::To(0)));
        assert_eq!(menu_key("down", Some(1), 4), Some(MenuKey::To(2)));
        assert_eq!(menu_key("down", Some(3), 4), Some(MenuKey::To(0)));
        assert_eq!(menu_key("up", None, 4), Some(MenuKey::To(3)));
        assert_eq!(menu_key("up", Some(0), 4), Some(MenuKey::To(3)));
        assert_eq!(menu_key("home", Some(2), 4), Some(MenuKey::To(0)));
        assert_eq!(menu_key("end", Some(0), 4), Some(MenuKey::To(3)));
    }

    #[test]
    fn escape_closes_and_other_keys_are_not_the_menus() {
        assert_eq!(menu_key("escape", Some(1), 4), Some(MenuKey::Close));
        assert_eq!(menu_key("escape", None, 0), Some(MenuKey::Close));
        assert_eq!(menu_key("a", Some(1), 4), None);
        assert_eq!(
            menu_key("enter", Some(1), 4),
            None,
            "Enter is the entry's own"
        );
        assert_eq!(menu_key("down", None, 0), None, "no entry to go to");
    }
}
