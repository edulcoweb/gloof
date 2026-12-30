//! Carve or Settings: the mode of the one window ([`crate::frame`]).
//!
//! The [`Shell`] is the same entity in both modes, so the route, the drafts and the keyboard focus
//! survive a switch. What changes is the render branch (`chrome`) and the window's frame. Every
//! Win32 call that moves or restyles the window runs in a task, **outside any borrow of the GPUI
//! application**: `SetWindowPos` sends `WM_SIZE` to GPUI synchronously and GPUI's resize callback
//! borrows the application.
//!
//! Who asks for a mode:
//!
//! - the launch path (`--carve`, [`Shell::request_mode`]);
//! - a second instance of Settings (`control`): the running one does what it was asked itself
//!   (`launch`), Carve on the screen of the object that was clicked ([`Shell::enter_carve`]);
//! - the user, from the window: the size button of the header (`Expand` in the column,
//!   [`Shell::expand_form`]; `Compact` on the page of an object of the desktop,
//!   [`Shell::compact_form`]), `Select on desktop` from the full window (it folds the window for
//!   the time of the designation, [`Shell::select_on_desktop`]), `Search settings`, Esc, close,
//!   minimize. The size button is the only gesture that changes the form and nothing else: the page
//!   stays.
//!
//! Leaving Carve ([`Shell::leave_carve`], also what `Esc` does when Carve is not in the
//! foreground, by hotkey): with nothing to save the window is hidden (the process stays, so the
//! next Carve is instant); with unsaved drafts it never discards them, it opens the recap sheet
//! over Carve (one Save everywhere, each change uncheckable): `Discard` there leaves, and so does
//! a `Save` that leaves no draft (`carve::recap`). Pick ends whenever Carve is left, and
//! `Esc` through the hotkey while Pick is on ends Pick and nothing else.
//!
//! [`Shell::hide_editor`] (no key or button, the self-tests) minimizes the column **without
//! leaving**: the drafts, the
//! previews, the selection stay as they are, so the desktop can be seen as it is edited. The Dock
//! lists the window in both forms: a click on it, or the next request for Carve, brings the column
//! back (owner's review: a hidden column could not be called back).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use gpui::{AsyncApp, Context, Window, WindowHandle};
use loof_settings_model::carve::{Object, Selection};
use loof_settings_model::route::Element;

use crate::app::Shell;
use crate::carve::birth::{self, Dismissal};
use crate::control::Event;
use crate::form_motion;
use crate::frame::{Carry, Frame, Mode, Placement, Show, Timing};

/// The page the window shows: Carve, the editor, or a page of Settings, the one the router
/// holds. It is not the form of the window ([`Mode`]): the form says whether the window is the
/// column or the whole of Settings (`Extended`), the page says what is edited. The two are
/// independent in one direction: the column ([`Mode::Compact`]) shows Carve and nothing else, while
/// the full window shows either, so Carve is a page of the sidebar there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Page {
    /// The editor.
    Carve,
    /// A page of Settings: the router's current route.
    Settings,
}

impl Page {
    /// The page a window opens on in this form.
    pub(crate) fn of(mode: Mode) -> Self {
        match mode {
            Mode::Compact => Self::Carve,
            Mode::Full => Self::Settings,
        }
    }

    /// The page the window shows after its form went from `from` to `to`, `self` being the page
    /// before. The column is Carve. Coming out of it for the full window is a gesture that aims at a
    /// page of Settings (`⚙`, `Library`, `Go to…`), which the router already holds. A full window
    /// that stays full keeps its page: a form change is never what moves the page.
    pub(crate) fn after(self, from: Mode, to: Mode) -> Self {
        match (from, to) {
            (_, Mode::Compact) => Self::Carve,
            (Mode::Compact, Mode::Full) => Self::Settings,
            (Mode::Full, Mode::Full) => self,
        }
    }
}

/// The last switch, as the self-test reads it: the Win32 part, and the time to the first frame
/// drawn in the new mode.
#[derive(Clone, Debug, Default)]
pub struct SwitchTiming {
    pub win32: Timing,
    pub first_frame_us: Option<u64>,
}

impl Shell {
    /// The mode the window is in: its form, the column or the whole of Settings. For "is Carve what is
    /// being edited" ask [`Shell::on_carve_page`].
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// The current page is Carve, the editor. A guard that means "we are editing" reads this; one
    /// that means "the window is the column" reads [`Shell::mode`].
    pub(crate) fn on_carve_page(&self) -> bool {
        self.page == Page::Carve
    }

    /// The window is `Extended`, the full form: the sidebar is there, whatever page it shows.
    pub(crate) fn is_extended(&self) -> bool {
        self.mode == Mode::Full
    }

    /// Pick, Place and the other gestures that ask the desktop to answer belong to the page Carve, in
    /// whichever form the window has. The column folds to one line for a Place; the full
    /// window keeps its size and the line is the foot of the page ([`Shell::place_foot`]).
    pub(crate) fn can_pick(&self) -> bool {
        self.on_carve_page()
    }

    /// The size the page has to draw in: the window's, less the sidebar when the page is next to it.
    pub(crate) fn page_viewport(&self) -> (f32, f32) {
        let (width, height) = (self.viewport_width.get(), self.viewport_height.get());
        if self.is_extended() {
            (self.header_width(), height)
        } else {
            (width, height)
        }
    }

    /// How much of the full form the window draws (`form_motion`): all of it at rest in the full
    /// window, part of it while the form changes, none in the column.
    pub(crate) fn form_fullness(&self) -> f32 {
        if self.is_extended() {
            self.form_motion.fullness()
        } else {
            0.
        }
    }

    /// The form is changing: the full window draws part of itself (`form_motion`).
    pub(crate) fn form_changing(&self) -> bool {
        self.is_extended() && self.form_motion.fullness.is_some()
    }

    /// The width the sidebar takes now: all of it at rest, the part that has come in while the form
    /// changes ([`form_motion::sidebar_shown`]).
    pub(crate) fn sidebar_shown_width(&self) -> f32 {
        let width =
            crate::nav_mode::sidebar_width_in(self.sidebar_collapsed, self.viewport_width.get());
        form_motion::sidebar_shown(width, self.form_fullness())
    }

    /// The width the header and the page have in the full window: the window's less the sidebar
    /// that shows.
    pub(crate) fn header_width(&self) -> f32 {
        (self.viewport_width.get() - self.sidebar_shown_width()).max(0.)
    }

    /// Shows the page of the editor in the full window. The form does not change.
    pub(crate) fn show_carve_page(&mut self) {
        debug_assert!(self.is_extended(), "the column is the page Carve already");
        self.page = Page::Carve;
    }

    /// Shows a page of Settings, the one the router holds. In the column nothing changes: it is
    /// Carve and the switch to the full window (`set_mode`) is what brings the page.
    pub(crate) fn show_settings_page(&mut self) {
        if self.is_extended() {
            self.page = Page::Settings;
        }
    }

    /// Changes the form of the window and, with it, the page the transition wants
    /// ([`Page::after`]). This is the only place that writes `mode`.
    pub(crate) fn set_mode(&mut self, mode: Mode) {
        self.page = self.page.after(self.mode, mode);
        self.mode = mode;
    }

    /// Changes the form of the window and nothing else: the page stays what it is, except
    /// that the column shows Carve and nothing else. The other place that writes `mode`.
    pub(crate) fn write_form(&mut self, mode: Mode) {
        if mode == Mode::Compact {
            self.page = Page::Carve;
        }
        self.mode = mode;
    }

    /// [`Shell::set_mode`] (the page follows the form) or [`Shell::write_form`] (it stays).
    pub(crate) fn write_form_for(&mut self, mode: Mode, follow: bool) {
        if follow {
            self.set_mode(mode);
        } else {
            self.write_form(mode);
        }
    }

    /// `Expand` and `Compact`: the window goes to `mode` and the page stays where it is, in a task,
    /// outside any borrow of the application. `Full` from the column is the column and the sidebar on
    /// its left (`Frame::expand`), `Compact` is the column exactly where it was (`Frame::compact`).
    /// What the page does with the change is `form_to_column` and `form_to_window`.
    pub(crate) fn set_form(&mut self, mode: Mode, show: Show, raise: bool, cx: &mut Context<Self>) {
        self.set_form_then(mode, show, raise, None, AfterSwitch::Nothing, cx);
    }

    /// [`Shell::set_form`] with the place the column takes (`placement`, against the object of the
    /// page), and what follows once the column is there (`then`).
    fn set_form_then(
        &mut self,
        mode: Mode,
        show: Show,
        raise: bool,
        placement: Option<Placement>,
        then: AfterSwitch,
        cx: &mut Context<Self>,
    ) {
        let Some(handle) = self.window.downcast::<Shell>() else {
            return;
        };
        // A second click while the window already goes there is the same request.
        if self.form_motion.playing == Some(mode) {
            return;
        }
        cx.spawn(async move |this, cx| {
            switch_play(handle, mode, show, raise, placement, PageRule::Keep, cx).await;
            match then {
                AfterSwitch::Nothing => {}
                AfterSwitch::Select => {
                    let _ = this.update(cx, |shell, cx| shell.begin_select(cx));
                }
                AfterSwitch::Carry(module_type) => {
                    let _ = handle.update(cx, |shell, window, cx| {
                        shell.begin_select(cx);
                        shell.add_carry_folded(&module_type, window, cx);
                    });
                }
            }
        })
        .detach();
    }

    /// A module of `Add a module` dragged in the full window: the window folds to the column for
    /// the time of the carry, `Select on desktop` on, and the carry starts once the column is there;
    /// the end of the carry gives the full window back ([`Shell::end_select`]).
    pub(crate) fn fold_for_carry(&mut self, module_type: String, cx: &mut Context<Self>) {
        if self.mode != Mode::Full || self.picking.active || self.refuse_while_trying_on(cx) {
            return;
        }
        self.select_return = Some(SelectReturn {
            form: Mode::Full,
            designated: false,
        });
        let placement = self
            .page_is_anchored()
            .then(|| self.anchor_of_page())
            .flatten();
        self.set_form_then(
            Mode::Compact,
            Show::Keep,
            true,
            placement,
            AfterSwitch::Carry(module_type),
            cx,
        );
    }

    /// The change of form under the size button, whatever the page: `Compact` in the whole window,
    /// `Expand` in the column, the column where it was. The header offers it by its rules
    /// ([`Shell::expand_form`], [`Shell::compact_form`]); the self-test of the forms drives it
    /// directly, on every page.
    pub(crate) fn toggle_form(&mut self, cx: &mut Context<Self>) {
        let target = match self.mode {
            Mode::Full => Mode::Compact,
            Mode::Compact => Mode::Full,
        };
        self.set_form(target, Show::Keep, true, cx);
    }

    /// The size button of the header in the column: `Expand`. The same page in the whole window, its
    /// scope, its scroll and the unsaved changes kept. Not while selecting on the desktop.
    pub(crate) fn expand_form(&mut self, cx: &mut Context<Self>) {
        if self.mode == Mode::Compact && !self.picking.active {
            self.set_form(Mode::Full, Show::Keep, true, cx);
        }
    }

    /// The size button of the header in the full window: `Compact`, offered on the page of an object
    /// of the desktop. The column stands against that object where the desktop last told where
    /// it is ([`Shell::anchor_of_page`]); otherwise it is the column where it was.
    pub(crate) fn compact_form(&mut self, cx: &mut Context<Self>) {
        if self.mode != Mode::Full || !self.page_is_anchored() {
            return;
        }
        // `All settings` lives in the full window: `Compact` goes back to the page it was
        // opened from, against its object.
        if self.all_is_open() {
            self.all_back(cx);
        }
        let placement = self.anchor_of_page();
        self.set_form_then(
            Mode::Compact,
            Show::Keep,
            true,
            placement,
            AfterSwitch::Nothing,
            cx,
        );
    }

    /// Where the object of the page stands, as the desktop last said it opening the editor on it:
    /// a Bar or a Dock, or the one a module is placed in.
    pub(crate) fn anchor_of_page(&self) -> Option<Placement> {
        let host = match self.carve.selection().object() {
            Object::Instance { name, .. } | Object::Module { instance: name, .. } => name,
            _ => return None,
        };
        self.entry_anchors.get(host).copied()
    }

    /// Remembers where the desktop opened the editor on `selection` (`placement`): the object a
    /// later `Compact` stands against.
    pub(crate) fn note_entry_anchor(&mut self, selection: &Selection, placement: &Placement) {
        let host = match selection.object() {
            Object::Instance { name, .. } | Object::Module { instance: name, .. } => name,
            _ => return,
        };
        if placement.anchor.is_some() {
            self.entry_anchors.insert(host.clone(), *placement);
        }
    }

    /// `Select on desktop` of the header: on, or `Done`. From the full window the window folds
    /// to the column for the time of the designation, and `Done` gives the full window back unless an
    /// object was designated meanwhile ([`crate::header_rules::form_after_select`]).
    pub(crate) fn select_on_desktop(&mut self, cx: &mut Context<Self>) {
        if self.picking.active {
            self.end_select(cx);
            return;
        }
        if self.refuse_while_trying_on(cx) {
            return;
        }
        // Designating on the desktop leaves `All settings` for its page.
        if self.all_is_open() {
            self.all_back(cx);
        }
        match self.mode {
            Mode::Compact => self.begin_select(cx),
            Mode::Full => {
                self.select_return = Some(SelectReturn {
                    form: Mode::Full,
                    designated: false,
                });
                let placement = self
                    .page_is_anchored()
                    .then(|| self.anchor_of_page())
                    .flatten();
                self.set_form_then(
                    Mode::Compact,
                    Show::Keep,
                    true,
                    placement,
                    AfterSwitch::Select,
                    cx,
                );
            }
        }
    }

    /// `Done`, or `Esc` while selecting: Pick ends, and the form it was started from comes back.
    pub(crate) fn end_select(&mut self, cx: &mut Context<Self>) {
        let back = self.select_return.take();
        self.end_pick(cx);
        let form = back.map_or(self.mode, |back| {
            crate::header_rules::form_after_select(back.form, back.designated)
        });
        if form == Mode::Full && self.mode == Mode::Compact {
            self.set_form(Mode::Full, Show::Keep, true, cx);
        }
    }

    /// An object was designated on the desktop while selecting: its page stays in the column.
    pub(crate) fn note_designation(&mut self) {
        if let Some(back) = self.select_return.as_mut() {
            back.designated = true;
        }
    }

    /// The whole window becomes the column (`Compact`), in the closure of the switch, where the shell
    /// is not drawn between this and the change of form. Pick and a Place end: they were the whole
    /// window's. The column shows Carve and nothing else: on the page Carve it is the same target; on
    /// `Home`, `Updates` and `System` it is the last target of Carve; on the Library it is the panel,
    /// on the same tab and the same sheet. What was shown is kept to give back to the next `Expand`
    /// ([`FormReturn`]).
    pub(crate) fn form_to_column(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.end_gestures(cx);
        self.note_history(cx);
        let history = self.history.clone();
        self.dev = None;
        if !self.on_carve_page() {
            let library = matches!(
                self.settings.router().current().element(),
                Element::Library { .. }
            );
            let target = self.carve.reopen_target();
            self.carve.select(target);
            // `select` puts the panel away; the Library page goes to the panel, tab and sheet kept.
            self.carve.library = library;
        }
        self.write_form(Mode::Compact);
        self.note_history(cx);
        self.form_return = Some(FormReturn {
            after: self.history.here().clone(),
            lens: (self.history.back_len(), self.history.forward_len()),
            history,
        });
        window.focus(&self.root_focus);
        self.look_wallpaper_refresh(cx);
    }

    /// The column becomes the whole window (`Expand`), in the closure of the switch. Over the Library
    /// panel the page is the Library, on the same tab and the same sheet, and `Previous` leads back to
    /// Carve (`History::expand_from_panel`). Otherwise the page is Carve where it is, unless nothing
    /// happened since the last `Compact`: then it is the page the window had, as it was, and the history
    /// with it (two clicks, nothing changed).
    pub(crate) fn form_to_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.end_gestures(cx);
        self.note_history(cx);
        let undo = self
            .form_return
            .take()
            .filter(|back| self.unchanged_since(back));
        if let Some(back) = undo {
            self.history = back.history;
            let before = self.history.here().clone();
            // Not `write_form`: the form Carve is remembered in is the one chosen on its page, and
            // the page is the one before (`put_back`).
            self.mode = Mode::Full;
            self.put_back(&before, window, cx);
            return;
        }
        if self.carve.library {
            self.history.expand_from_panel();
            self.carve.library = false;
            self.write_form(Mode::Full);
            self.show_settings_page();
            window.focus(&self.body_focus);
            return;
        }
        self.write_form(Mode::Full);
    }

    /// Nothing but time has passed since `Compact` put the window in the column: the place, the length
    /// of the history and the panel are the ones it left.
    fn unchanged_since(&self, back: &FormReturn) -> bool {
        let here = self.history.here();
        here.same_place(&back.after)
            && here.panel == back.after.panel
            && (self.history.back_len(), self.history.forward_len()) == back.lens
    }

    /// Shows the place `stop` after a form change that undoes `Compact`: the route, the selection, the
    /// panel and the scroll as they were, the page it was on.
    fn put_back(
        &mut self,
        stop: &loof_settings_model::history::Stop,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings.router_mut().replace(stop.route.clone());
        self.carve.select(stop.selection.clone());
        self.carve.library = false;
        match stop.page {
            loof_settings_model::history::Page::Carve => {
                self.show_carve_page();
                window.focus(&self.root_focus);
            }
            loof_settings_model::history::Page::Settings => {
                self.show_settings_page();
                window.focus(&self.body_focus);
            }
        }
        if let Some(key) = crate::window_history::scroll_key_of(stop) {
            self.scroll_handle(&key)
                .set_offset(gpui::point(gpui::px(0.), gpui::px(-stop.scroll)));
        }
        cx.notify();
    }

    /// Switches the window to `mode`, in a task. `show`: reveal the window, which was hidden.
    /// `raise`: take the foreground (the user asked for the window from outside).
    pub(crate) fn request_mode(
        &mut self,
        mode: Mode,
        show: Show,
        raise: bool,
        cx: &mut Context<Self>,
    ) {
        self.request_mode_placed(mode, show, raise, None, cx);
    }

    /// [`Shell::request_mode`] for Carve asked for by an entry: it opens in its column on the screen
    /// of the call, clear of the object `placement` names (`Frame::apply`, `Frame::place`).
    pub(crate) fn request_mode_placed(
        &mut self,
        mode: Mode,
        show: Show,
        raise: bool,
        placement: Option<Placement>,
        cx: &mut Context<Self>,
    ) {
        self.request_mode_on(mode, show, raise, placement, PageRule::Follow, cx);
    }

    /// [`Shell::request_mode_placed`] with the rule for the page.
    pub(crate) fn request_mode_on(
        &mut self,
        mode: Mode,
        show: Show,
        raise: bool,
        placement: Option<Placement>,
        page: PageRule,
        cx: &mut Context<Self>,
    ) {
        let Some(handle) = self.window.downcast::<Shell>() else {
            return;
        };
        // An entry to Carve is a sweep and a birth (`birth`); anything else is the plain switch.
        let mut placement = placement;
        let plan = self.plan_entry(mode, show, &mut placement, cx);
        let hwnd = self.frame.hwnd();
        cx.spawn(async move |_, cx| {
            let before = crate::presentation::frames_presented(handle, cx);
            match plan {
                Some(plan) => birth::enter(handle, show, raise, placement, plan, cx).await,
                None => {
                    // No birth sets the pose of this reveal: it shows as it is drawn.
                    if show == Show::Reveal {
                        crate::presentation::settle_pose_before_reveal(hwnd);
                    }
                    switch_play(handle, mode, show, raise, placement, page, cx).await;
                }
            }
            // A window that shows must present a frame.
            if show == Show::Reveal {
                crate::presentation::watch_reveal(handle, before, cx).await;
            }
        })
        .detach();
    }

    /// Carve for an entry (the menu of a Dock or a Bar, the tray, the Launcher, an old route): on
    /// `selection` (`None`: the one it has), on the screen `placement` names. The drafts and
    /// the previews are untouched either way: a selection is a view, never a reset. The window
    /// shows itself if it was hidden, without taking the keyboard; a Carve already shown moves
    /// only if it covers the object or is on another screen.
    pub(crate) fn enter_carve(
        &mut self,
        selection: Option<Selection>,
        placement: Placement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(selection) = selection {
            self.note_entry_anchor(&selection, &placement);
            self.carve.select(selection);
        }
        if self.on_carve_page() {
            window.focus(&self.root_focus);
        }
        self.look_wallpaper_refresh(cx);
        // `Customize …` always opens the compact form, against the object or the point of the call,
        // whatever form the window was last in, shown or hidden.
        // A window already shown, perhaps behind another one, or minimized, comes to the front: the
        // desktop asked for it, and a Carve that stays behind looks like a request that did
        // nothing. A hidden window is born where it is called, without taking the keyboard.
        let raise = self.frame.is_visible();
        self.request_mode_on(
            Mode::Compact,
            self.reveal(),
            raise,
            Some(placement),
            PageRule::Follow,
            cx,
        );
        cx.notify();
    }

    /// The column's `-` (`H`): the window minimizes and nothing else changes. The drafts, the
    /// previews and the selection stay; Pick, which needs the editor to answer it, ends; a held
    /// `Compare` is released; the object brought out and the outline go with the window and come back
    /// with it ([`Shell::on_restored`]). The Dock lists the window: a click on it brings it back.
    pub(crate) fn hide_editor(&mut self, cx: &mut Context<Self>) {
        if self.mode != Mode::Compact || !self.frame.is_visible() || self.frame.is_minimized() {
            return;
        }
        self.end_pick(cx);
        // Before the release: the quiet outline does not come back for a window that is going.
        self.carve.entry.minimized = true;
        self.release_compare(cx);
        self.release_focus(cx);
        self.set_quiet_outline(false, cx);
        let hwnd = self.frame.hwnd();
        // `ShowWindow` sends `WM_SIZE` to GPUI at once: outside this borrow.
        cx.spawn(async move |_, _| crate::frame::Frame::minimize(hwnd))
            .detach();
    }

    /// The column minimized by `-` is shown again (the Dock, Alt+Tab, an entry): its outline comes back.
    pub(crate) fn on_restored(&mut self, cx: &mut Context<Self>) {
        if !self.carve.entry.minimized || self.frame.is_minimized() || !self.frame.is_visible() {
            return;
        }
        self.carve.entry.minimized = false;
        if self.mode == Mode::Compact && !self.carve.entry.exiting {
            self.set_quiet_outline(true, cx);
        }
    }

    /// Leaves Carve: hides the window, or, with unsaved drafts, opens the recap sheet in Carve (the
    /// window comes to the foreground, so the sheet can be answered). Pick ends either way: it needs
    /// the editor to answer it.
    pub(crate) fn leave_carve(&mut self, cx: &mut Context<Self>) {
        if self.mode != Mode::Compact {
            return;
        }
        self.end_pick(cx);
        if self.settings.has_pending_changes() && self.begin_recap(true, cx) {
            self.request_mode(Mode::Compact, Show::Keep, true, cx);
            return;
        }
        self.hide_carve(cx);
    }

    /// Leaves: the window goes back to the call point and hides, in a task (`birth`). The process
    /// stays: the next Carve is instant.
    pub(crate) fn hide_carve(&mut self, cx: &mut Context<Self>) {
        // The column that is dismissed forgets what it lived: the next entry starts afresh.
        self.clear_history(cx);
        self.dismiss(Dismissal::Exit, cx);
    }

    /// `Esc` reaches the compact window while another application has the keyboard only through a
    /// hotkey, registered while Carve is shown and not in the foreground, released otherwise. The
    /// foreground, not GPUI's activation: `SetWindowPos` without `SWP_NOACTIVATE` makes the window
    /// active in its thread without giving it the keyboard.
    ///
    /// The full window has a use for it too, but only while Pick is on: `Esc` then ends
    /// Pick (or the Place) even when the desktop has the keyboard, since a click on a Dock or on the
    /// desktop takes it from the window. Otherwise the full window leaves `Esc` to whoever has it.
    pub(crate) fn sync_hotkey(&mut self) {
        let behind = self.frame.is_visible() && !self.frame.is_foreground();
        let wanted =
            behind && escape_answered(self.mode, self.on_carve_page(), self.picking.active);
        if let Some(control) = self.control.as_mut() {
            control.set_hotkey(wanted);
        }
    }

    /// What the control window says: `Esc` while Carve is not in the foreground, or a second
    /// instance asking for a mode, and what its build means for this window.
    pub(crate) fn on_control(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::Escape => {
                // The column answers it always; the full window only for Pick (its hotkey is
                // registered for nothing else), and it never leaves Carve by it.
                let answers = escape_answered(self.mode, self.on_carve_page(), self.picking.active);
                if answers && self.frame.is_visible() {
                    // While Pick is on, `Esc` ends it and nothing else, as it does in the window: the
                    // Place first, if there is one, then Pick.
                    if self.picking.placing.is_some() {
                        self.end_place(cx);
                    } else if self.picking.placing_object.is_some() {
                        self.end_object_place(cx);
                    } else if self.goto.is_some() {
                        // The search open over the header folds first.
                        if let Some(handle) = self.window.downcast::<Shell>() {
                            cx.spawn(async move |_, cx| {
                                let _ = handle
                                    .update(cx, |shell, window, cx| shell.close_goto(window, cx));
                            })
                            .detach();
                        }
                    } else if self.picking.active {
                        self.end_select(cx);
                    } else if self.objects.manage.is_some() {
                        // The dialog first, as in the window; the focus goes back with it.
                        self.obj_manage_discard(cx);
                        cx.notify();
                    } else if !self.changes_open && self.carve_escape(cx) {
                        // One step of the editor, as `Esc` does in the window.
                        cx.notify();
                    } else {
                        self.leave_carve(cx);
                    }
                }
            }
            // Carve, or Settings on a page: what the second instance was asked (`launch`).
            // Settings asked for from outside comes to the front, and is restored if it was
            // minimized; Carve never takes the foreground by itself.
            Event::Open(request) => self.receive_open(request, cx),
            // A Settings of another build asked: with nothing unsaved this one makes room,
            // otherwise its banner offers `Restart Settings`.
            Event::Yield(other) => {
                eprintln!(
                    "[loof-settings] a Settings of another build asked, nothing is unsaved: this \
                     one closes"
                );
                self.yield_to(other, cx)
            }
            Event::OtherBuild(other) => {
                eprintln!(
                    "[loof-settings] a Settings of another build asked, changes are unsaved: this \
                     one stays, with its banner"
                );
                self.other_build = Some(other);
                cx.notify();
            }
        }
    }

    /// Whether a switch must show the window.
    pub(crate) fn reveal(&self) -> Show {
        if self.frame.is_visible() {
            Show::Keep
        } else {
            Show::Reveal
        }
    }
}

/// Whether `Esc` is the window's when the desktop has the keyboard (the hotkey of `control`): always
/// for the column, which `Esc` leaves, and for the full window only while Pick is on the page Carve,
/// where it ends Pick or the Place and nothing else.
pub(crate) fn escape_answered(mode: Mode, carve_page: bool, picking: bool) -> bool {
    match mode {
        Mode::Compact => true,
        Mode::Full => carve_page && picking,
    }
}

/// The switch itself: the mode changes first (no frame is drawn before this task yields), then the
/// frame, so the next frame draws the new mode at its new size.
pub(crate) fn switch(
    handle: WindowHandle<Shell>,
    target: Mode,
    show: Show,
    raise: bool,
    cx: &mut AsyncApp,
) -> Option<Rc<RefCell<SwitchTiming>>> {
    switch_placed(handle, target, show, raise, None, cx)
}

/// [`switch`] with the place an entry asked Carve to open at.
pub(crate) fn switch_placed(
    handle: WindowHandle<Shell>,
    target: Mode,
    show: Show,
    raise: bool,
    placement: Option<Placement>,
    cx: &mut AsyncApp,
) -> Option<Rc<RefCell<SwitchTiming>>> {
    switch_form(handle, target, show, raise, placement, PageRule::Follow, cx)
}

/// What a change of form does to the page.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PageRule {
    /// The page goes with the form: `Compact` is Carve, `Full` is Settings.
    Follow,
    /// The page stays: the form is only the shape of the window. The toggle of the header
    /// (`form_to_column`, `form_to_window`).
    Keep,
}

/// What follows a change of form once the window has its new shape ([`Shell::set_form_then`]).
enum AfterSwitch {
    Nothing,
    /// `Select on desktop`.
    Select,
    /// `Select on desktop`, then the carry of a module of `Add a module` that the full window
    /// started ([`Shell::fold_for_carry`]).
    Carry(String),
}

/// `Select on desktop` started in `form`, and whether an object was designated since.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SelectReturn {
    pub(crate) form: Mode,
    pub(crate) designated: bool,
}

/// What the toggle keeps of the window it folded into the column, to give it back to the next
/// `Expand` when nothing happened in between: the history as it was (its `here` is the place), the
/// place the column was put in, and the length of the history after that.
#[derive(Clone, Debug)]
pub(crate) struct FormReturn {
    history: loof_settings_model::history::History,
    after: loof_settings_model::history::Stop,
    lens: (usize, usize),
}

/// Whether a change of form may be played (`form_motion`). The immediate switch is for the entries
/// that show the window (it is hidden, so nothing moves) and for the tests that read the window
/// right after the call.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Motion {
    Still,
    Play,
}

/// What the first half of a switch decided.
struct Begun {
    frame: Frame,
    carry: Carry,
    epoch: u64,
}

/// [`switch_placed`] with the rule for the page ([`Shell::set_form`] keeps it). Immediate: the window
/// is on its new rectangle when this returns.
pub(crate) fn switch_form(
    handle: WindowHandle<Shell>,
    target: Mode,
    show: Show,
    raise: bool,
    placement: Option<Placement>,
    page: PageRule,
    cx: &mut AsyncApp,
) -> Option<Rc<RefCell<SwitchTiming>>> {
    let started = Instant::now();
    let Begun { mut frame, .. } = begin_switch(handle, target, show, page, Motion::Still, cx)?;
    let win32 = land(&mut frame, target, show, placement.as_ref());
    finish_switch(handle, frame, win32, target, raise, started, cx)
}

/// [`switch_form`] that plays the change when it can (`form_motion`), both ways and for every gesture
/// that changes the form (`Expand`, `Compact`, `Select` folding the full window and giving it back,
/// an entry from the desktop while the window is shown): the window's rectangle goes
/// from where it is to the other form's, step by step, while the full form it draws all along comes
/// in or goes out with it (the sidebar, what one form has alone). Returns when the motion is over.
/// `None` when a later request took over, or the window is gone.
pub(crate) async fn switch_play(
    handle: WindowHandle<Shell>,
    target: Mode,
    show: Show,
    raise: bool,
    placement: Option<Placement>,
    page: PageRule,
    cx: &mut AsyncApp,
) -> Option<Rc<RefCell<SwitchTiming>>> {
    let started = Instant::now();
    let Begun {
        mut frame,
        carry,
        epoch,
    } = begin_switch(handle, target, show, page, Motion::Play, cx)?;
    let follow = page == PageRule::Follow;
    let prepared = Instant::now();
    let morph = match carry {
        Carry::Morph => frame.begin_morph(target, show, placement.as_ref()),
        Carry::Still => None,
    };
    let Some(morph) = morph else {
        if carry == Carry::Morph {
            // Nothing could be played after all (the other form on another screen): the form the
            // motion was holding back is the one asked for, at once.
            let _ = handle.update(cx, |shell, _, cx| {
                shell.form_motion.playing = None;
                shell.form_motion.fullness = None;
                if target == Mode::Compact {
                    shell.write_form_for(target, follow);
                }
                cx.notify();
            });
        }
        let win32 = land(&mut frame, target, show, placement.as_ref());
        return finish_switch(handle, frame, win32, target, raise, started, cx);
    };
    let start_us = prepared.elapsed().as_micros() as u64;
    let _ = handle.update(cx, |shell, _, _| {
        shell.frame = frame;
        let mut log = shell.form_motion.log.borrow_mut();
        log.asked_ms = morph.duration_ms();
        log.start_us = start_us;
    });
    let began = Instant::now();
    let mut last_step = began;
    loop {
        let linear =
            form_motion::progress(began.elapsed().as_secs_f32() * 1000., morph.duration_ms());
        let eased = form_motion::EASE.at(linear);
        // The fullness first, then the rectangle: GPUI draws the window once, at the new size, with
        // what it holds of the form.
        let current = handle
            .update(cx, |shell, _, cx| {
                if !shell.form_motion.is_current(epoch) {
                    return false;
                }
                shell.form_motion.fullness = Some(form_motion::fullness(target, eased));
                let now = Instant::now();
                let mut log = shell.form_motion.log.borrow_mut();
                if log.began.is_none() {
                    log.began = Some(now);
                } else {
                    let interval = now.duration_since(last_step).as_secs_f32() * 1000.;
                    log.longest_step_ms = log.longest_step_ms.max(interval);
                }
                log.steps += 1;
                last_step = now;
                cx.notify();
                true
            })
            .unwrap_or(false);
        if !current {
            return None;
        }
        morph.apply(eased);
        if linear >= 1. {
            break;
        }
        cx.background_executor().timer(form_motion::STEP).await;
    }
    let current = handle
        .update(cx, |shell, _, cx| {
            if !shell.form_motion.is_current(epoch) {
                return false;
            }
            shell.form_motion.playing = None;
            shell.form_motion.fullness = None;
            shell.form_motion.log.borrow_mut().ended = Some(Instant::now());
            if target == Mode::Compact {
                // The full form, drawn with nothing of the sidebar, becomes the column, which looks
                // the same; its styles follow on the same pixels.
                shell.write_form_for(target, follow);
            }
            cx.notify();
            true
        })
        .unwrap_or(false);
    if !current {
        return None;
    }
    let win32 = frame.end_morph(&morph);
    finish_switch(handle, frame, win32, target, raise, started, cx)
}

/// The first half of a switch, inside the application: what the form leaving and the form arriving
/// do to the rest of Settings, and the mode (which waits for the end of a slide that closes).
fn begin_switch(
    handle: WindowHandle<Shell>,
    target: Mode,
    show: Show,
    page: PageRule,
    motion: Motion,
    cx: &mut AsyncApp,
) -> Option<Begun> {
    let follow = page == PageRule::Follow;
    handle
        .update(cx, |shell, window, cx| {
            // A motion still playing is replaced by this request: it stops at its next step, and this
            // one goes on from where the window is.
            let epoch = shell.form_motion.next_epoch();
            let carry =
                if form_motion::plays(motion == Motion::Play, crate::motion::reduced_motion()) {
                    shell.frame.carry(target, show)
                } else {
                    Carry::Still
                };
            shell.form_motion.playing = (carry == Carry::Morph).then_some(target);
            // The window draws the full form for the whole motion: from the compact look for
            // `Expand`, from the full one for `Compact`. At rest, all of it.
            shell.form_motion.fullness =
                (carry == Carry::Morph).then(|| form_motion::fullness(target, 0.));
            // The duration is known once the destination is (`switch_play`).
            *shell.form_motion.log.borrow_mut() = form_motion::Log::new(carry, 0.);
            let entering_carve =
                follow && target == Mode::Compact && shell.frame.mode() == Mode::Full;
            if entering_carve {
                // The focus of full Settings is kept to give it back; Carve's keys (Esc) need the
                // root of its own view, which is always drawn.
                shell.full_focus = window.focused(cx);
                window.focus(&shell.root_focus);
                // The recap sheet of full Settings is not Carve's.
                shell.changes_open = false;
                shell.recap.leaving = false;
            }
            // "Manage applications" does not outlive a switch of mode: the dialog of full Settings
            // is not Carve's, nor the other way round. One asked for while Settings was shown opens
            // as Carve arrives.
            if follow && shell.mode != target {
                shell.obj_manage_discard(cx);
                shell.end_tier_preview(cx);
            }
            // Carve's selection goes to full Settings with the window, and is there when it comes
            // back.
            if follow && target == Mode::Compact && shell.mode == Mode::Full {
                shell.carve.back_in_carve();
            } else if follow && target == Mode::Full && shell.mode == Mode::Compact {
                // Pick needs the editor to answer it: full Settings is not that.
                shell.end_pick(cx);
                shell.carve.left_for_full();
            }
            if carry == Carry::Morph && target == Mode::Compact {
                // The window is still the full one while the sidebar goes out: the page of the
                // column is on it from the start (for the toggle, what `form_to_column` chooses), and
                // the mode follows when the motion is over (`switch_play`).
                if page == PageRule::Keep && shell.mode == Mode::Full {
                    shell.form_to_column(window, cx);
                    shell.mode = Mode::Full;
                }
                shell.page = Page::Carve;
            } else if page != PageRule::Keep {
                shell.set_mode(target);
            } else if target == Mode::Compact && shell.mode == Mode::Full {
                shell.form_to_column(window, cx);
            } else if target == Mode::Full && shell.mode == Mode::Compact {
                shell.form_to_window(window, cx);
            } else {
                shell.write_form(target);
            }
            if entering_carve && let Some(surface) = shell.objects.manage_pending.take() {
                shell.obj_open_manage(&surface, window, cx);
            }
            cx.notify();
            Begun {
                frame: shell.frame,
                carry,
                epoch,
            }
        })
        .ok()
}

/// The Win32 half of an immediate switch. Asking for the mode the window is in, and shown, moves
/// nothing (it only comes forward), except to leave the object an entry names uncovered.
fn land(frame: &mut Frame, target: Mode, show: Show, placement: Option<&Placement>) -> Timing {
    if frame.mode() == target && frame.is_visible() {
        if let (Mode::Compact, Some(placement)) = (target, placement) {
            frame.place(placement);
        }
        Timing::default()
    } else if target == Mode::Full {
        frame.expand(show)
    } else {
        frame.compact(show, placement)
    }
}

/// The second half of a switch, inside the application: the window the switch moved, the focus it
/// gives back, the timing the self-test reads.
fn finish_switch(
    handle: WindowHandle<Shell>,
    frame: Frame,
    win32: Timing,
    target: Mode,
    raise: bool,
    started: Instant,
    cx: &mut AsyncApp,
) -> Option<Rc<RefCell<SwitchTiming>>> {
    if raise {
        frame.raise();
    }
    // Once the motion is over, GPUI must lay out the client area the form gave the window.
    cx.spawn(async move |cx| crate::presentation::watch_form(handle, cx).await)
        .detach();
    handle
        .update(cx, |shell, window, cx| {
            shell.frame = frame;
            if target == Mode::Full
                && let Some(focus) = shell.full_focus.take()
            {
                window.focus(&focus);
            }
            let timing = Rc::new(RefCell::new(SwitchTiming {
                win32,
                first_frame_us: None,
            }));
            shell.last_switch = timing.clone();
            let entity = cx.entity();
            let tracked = timing.clone();
            window.on_next_frame(move |_, cx| {
                tracked.borrow_mut().first_frame_us = Some(started.elapsed().as_micros() as u64);
                entity.update(cx, |_, cx| cx.notify());
            });
            shell.sync_hotkey();
            cx.notify();
            timing
        })
        .ok()
}

/// Hides the window (Carve left with nothing to save), outside any borrow of the application.
pub(crate) fn hide(handle: WindowHandle<Shell>, cx: &mut AsyncApp) {
    let Ok(mut frame) = handle.update(cx, |shell, _, _| shell.frame) else {
        return;
    };
    frame.hide();
    let _ = handle.update(cx, |shell, _, cx| {
        shell.frame = frame;
        shell.sync_hotkey();
        cx.notify();
    });
}

/// The window opened in `Full` with the rectangle of the last session: put it back there (and
/// maximized if it was), in a task, outside any borrow of the application. Nothing for a window that
/// opens compact, nor when the last session left nothing usable (`form_memory`).
pub(crate) fn restore_start_frame(handle: WindowHandle<Shell>, cx: &mut gpui::App) {
    cx.spawn(async move |cx| {
        let Ok(frame) = handle.update(cx, |shell, _, _| shell.frame) else {
            return;
        };
        frame.restore_full_start();
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_column_is_always_carve() {
        for from in [Mode::Compact, Mode::Full] {
            for page in [Page::Carve, Page::Settings] {
                assert_eq!(page.after(from, Mode::Compact), Page::Carve);
            }
        }
    }

    #[test]
    fn leaving_the_column_for_the_full_window_lands_on_settings() {
        assert_eq!(Page::Carve.after(Mode::Compact, Mode::Full), Page::Settings);
    }

    #[test]
    fn a_full_window_that_stays_full_keeps_its_page() {
        // The form never moves the page: Carve in the full window stays Carve, a page of
        // Settings stays one.
        assert_eq!(Page::Carve.after(Mode::Full, Mode::Full), Page::Carve);
        assert_eq!(Page::Settings.after(Mode::Full, Mode::Full), Page::Settings);
    }

    #[test]
    fn a_window_opens_on_the_page_of_its_form() {
        assert_eq!(Page::of(Mode::Compact), Page::Carve);
        assert_eq!(Page::of(Mode::Full), Page::Settings);
    }
}
