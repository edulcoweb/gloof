//! The one history of the window, on the shell's side. The rules are
//! `loof_settings_model::history` (pure, tested without GPUI); this module hands them the place the
//! window is in, and does what they decide: takes a layer away, or puts the window back on a place.
//!
//! The place is noted once per frame and before every navigation ([`Shell::note_history`]), so no
//! gesture has to report itself: a row of Carve, a crumb, Pick, a link of Home, `Go to…`, all leave
//! a place behind them. What replaces the history of Carve (`carve::History`), the history of the
//! router and the `‹` that led back to the Library (`library_return`) is in here.
//!
//! The form of the window is never in a place. A place that does not exist in the form the window
//! has *extends* it: `Previous` from the column to a page of Settings widens the window first
//! ([`Shell::request_mode`], the way `⚙` does), and the page appears in it.

use std::time::{Duration, Instant};

use gpui::{App, Context, ScrollHandle, Window, point, px};
use loof_settings_model::carve::{Object, Selection};
use loof_settings_model::history::{
    Back, Form, Forward, Layer, Layers, LibraryView, Page, Situation, Stop,
};
use loof_settings_model::nav::object_instances;
use loof_settings_model::objects::occurrence_at;
use serde_json::Value;

use crate::app::Shell;
use crate::frame::{Mode, Show};

/// How long a switch of the window may take before the history stops waiting for it. The column
/// widens in a task: until it has, the shell still shows Carve, which is not the place the history
/// has already moved to.
const SWITCH_PATIENCE: Duration = Duration::from_secs(2);

/// The form the rules know, for the mode the window is in.
pub(crate) fn form_of(mode: Mode) -> Form {
    match mode {
        Mode::Compact => Form::Compact,
        Mode::Full => Form::Extended,
    }
}

/// Whether what Carve edits still exists in `config`: an object that was added and discarded is
/// gone, so is a module placed and thrown away. The root and what exists once always do.
pub(crate) fn selection_exists(config: &Value, selection: &Selection) -> bool {
    match selection.object() {
        Object::Instance { kind, name } => object_instances(config, *kind).contains(name),
        Object::Module {
            kind,
            instance,
            zone,
            index,
            module_type,
        } => occurrence_at(config, *kind, instance, *zone, *index)
            .is_some_and(|found| found.module_type == *module_type),
        _ => true,
    }
}

/// The id of the main scrolling area of a place, when the history gives its scroll back: the page
/// Home, a list or a sheet of the Library (page or panel), the editor. The areas of Updates and
/// System keep their own handles.
pub(crate) fn scroll_key_of(stop: &Stop) -> Option<String> {
    let library = |route: &loof_settings_model::route::Route| match route.element() {
        loof_settings_model::route::Element::Library { tab, item } => Some(format!(
            "library-{}-{}",
            if item.is_some() { "sheet" } else { "list" },
            tab.label().to_lowercase()
        )),
        _ => None,
    };
    if stop.panel {
        return library(&stop.route);
    }
    match stop.page {
        Page::Carve => Some("carve-scroll".to_owned()),
        Page::Settings => match stop.route.element() {
            loof_settings_model::route::Element::Overview => Some("home".to_owned()),
            _ => library(&stop.route),
        },
    }
}

impl Shell {
    /// The handle of the scrolling area `key`, the same one every frame: what the history reads the
    /// scroll from and gives it back to. A list or a sheet of the Library, Home and the editor take
    /// theirs from here (`ScrollArea::track_scroll`).
    pub(crate) fn scroll_handle(&self, key: &str) -> ScrollHandle {
        self.scrolls
            .borrow_mut()
            .entry(key.to_owned())
            .or_default()
            .clone()
    }

    /// The form of the window, as the rules of the history read it.
    pub(crate) fn form(&self) -> Form {
        form_of(self.mode)
    }

    /// The place the window is in.
    pub(crate) fn current_stop(&self, cx: &App) -> Stop {
        let page = if self.on_carve_page() {
            Page::Carve
        } else {
            Page::Settings
        };
        let mut stop = Stop::new(
            page,
            self.settings.router().current().clone(),
            self.carve.selection().clone(),
        );
        // The panel is the column's: in the full window the Library is a page.
        stop.panel = self.carve.library && !self.is_extended();
        stop.view = LibraryView {
            usage: self.library.usage,
            search: self.library.search.read(cx).value().to_owned(),
        };
        if let Some(key) = scroll_key_of(&stop) {
            stop.scroll = -f32::from(self.scroll_handle(&key).offset().y);
        }
        // The window of a row is the page's: the place keeps which one was pinned open. A preview
        // goes with the pointer, unless a link is followed from it (`History::link_followed`).
        if page == Page::Carve {
            stop.row = self.row_window_pinned_id();
            stop.place = self.carve.place.on(self.carve.selection());
        }
        stop
    }

    /// Notes the place the window is in. Run at the head of every frame and of every navigation: a
    /// place that is not the one noted before pushes it (`History::note`). Nothing is noted while a
    /// switch of the form is under way, nor on a development page (an overlay, not a place).
    pub(crate) fn note_history(&mut self, cx: &App) {
        if let Some((target, since)) = self.history_hold {
            if self.mode != target && since.elapsed() < SWITCH_PATIENCE {
                return;
            }
            self.history_hold = None;
        }
        // `All settings` is a screen over a page, not a place (owner's review of 26 Nov): while it
        // is open nothing is noted, so that the places it walks through are not left in the history
        // as pages of their own, and `Previous` after it goes back to the page before its own.
        if self.dev.is_some() || self.all_is_open() {
            return;
        }
        let stop = self.current_stop(cx);
        let key = scroll_key_of(&stop);
        // A place that is new (a link, a row, a click in the sidebar) opens at the top; the places
        // the history gives back are already the place, and keep theirs.
        if self.history.note(stop)
            && let Some(key) = key
        {
            self.scroll_handle(&key).set_offset(point(px(0.), px(0.)));
        }
        // What does not survive is skipped: an object or a module `Discard` threw away.
        let config = self.settings.config().draft();
        self.history
            .sanitize(&|selection| selection_exists(config, selection));
    }

    /// The selection of Carve goes down to what exists: a module that is gone to its object, an
    /// object that is gone to the root.
    pub(crate) fn sanitize_selection(&mut self) {
        let config = self.settings.config().draft();
        let mut selection = self.carve.selection().clone();
        let before = selection.clone();
        while !selection_exists(config, &selection) && selection.up() {}
        if selection != before {
            *self.carve.selection_mut() = selection;
        }
    }

    /// A modal layer has the keyboard: the recap sheet, a dialog, `Go to…`. `Previous`
    /// and `Next` do nothing behind it; `Esc` closes it (that is its own chain).
    pub(crate) fn modal_open(&self) -> bool {
        self.changes_open
            || self.goto.is_some()
            || self.updates.confirm.is_some()
            || self.objects.manage.is_some()
            || self.carve.options.add.is_some()
            || self.advanced.system.reset_confirm.is_some()
            || self.advanced.system.repair_dialog.is_some()
            || self.advanced.activity.open
            || self.perf.confirm
            || self.library.try_on_ask.is_some()
            // The dialogs: a name being typed, a copy or a file waiting.
            || self.library.theme_info.is_some()
            || self.library.copy_offer.is_some()
            || self.library.file_offer.is_some()
            // The modals `Previous` used to walk behind (audit of 26 Nov): the icon pickers, the
            // `Reset` sheet of `Your changes`, `Add a new dock`.
            || self.look.icons.is_some()
            || self.look.module_icons.is_some()
            || self.your_changes_reset_is_open()
            || self.column.add.is_some()
    }

    /// What stands over the place: menus, Place, Pick, the list under `▾`, the Library panel.
    pub(crate) fn history_layers(&self) -> Layers {
        if !self.on_carve_page() {
            return Layers::default();
        }
        let panel = self.carve.library && !self.is_extended();
        Layers {
            // Everything `Esc` closes before it steps up is a layer here too: a step never moves the
            // page under something that is still open (audit of 26 Nov).
            menu: self.carve.options.menu
                || self.carve.options.row_menu.is_some()
                || self.look.layer_popup.is_some()
                || self.look.level_prompt
                || self.look.every.only.is_some(),
            place: self.picking.placing.is_some() || self.picking.placing_object.is_some(),
            pick: self.picking.active,
            list: self.look.crumb_menu,
            all: self.all_is_open(),
            panel,
            panel_sheet: panel && self.library_position().1.is_some(),
        }
    }

    /// What the rules read of the window.
    pub(crate) fn history_situation(&self) -> Situation {
        Situation {
            form: self.form(),
            // A window drawn off screen for a self-test is never shown to the system: its
            // history answers as the column on the screen does.
            shown: self.is_extended() || self.frame.is_visible() || crate::offscreen::requested(),
            modal: self.modal_open(),
            layers: self.history_layers(),
        }
    }

    /// Brings the history up to date with the window before it is read.
    fn settle_history(&mut self, cx: &App) {
        self.note_history(cx);
        if self.history_hold.is_none() {
            self.sanitize_selection();
        }
    }

    /// `Previous`: takes the top layer away, otherwise goes back one place. `true` if it did
    /// something. Leaves a development page first, as its header arrow does.
    pub(crate) fn previous(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.dev.is_some() {
            if self.is_extended() {
                self.leave_dev(window, cx);
                return true;
            }
            return false;
        }
        // A single licenses page shows the list after the detail before it leaves.
        if self.licenses_close_detail(cx) {
            return true;
        }
        self.settle_history(cx);
        match self.history.plan_back(&self.history_situation()) {
            Back::Idle(_) => false,
            Back::Layer(layer) => {
                self.take_layer(layer, window, cx);
                cx.notify();
                true
            }
            Back::Go { extends, .. } => {
                let form = self.form();
                let Some(to) = self.history.go_back(form) else {
                    return false;
                };
                self.restore_stop(&to, extends, window, cx);
                true
            }
        }
    }

    /// `Next`: goes to the place `Previous` has just left.
    pub(crate) fn next(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.dev.is_some() {
            return false;
        }
        self.settle_history(cx);
        match self.history.plan_forward(&self.history_situation()) {
            Forward::Idle(_) => false,
            Forward::Go { extends, .. } => {
                let form = self.form();
                let Some(to) = self.history.go_forward(form) else {
                    return false;
                };
                self.restore_stop(&to, extends, window, cx);
                true
            }
        }
    }

    /// Whether `Next` has a place to go to (the self-tests read it).
    pub(crate) fn can_go_forward(&self) -> bool {
        self.history.forward_len() > 0
    }

    /// What `Previous` would do, in words, for a tooltip: `Previous: Home`, `Previous: Home, and
    /// expand` when the column has to widen for it, `None` when it would do nothing or only take a
    /// layer away.
    pub(crate) fn previous_words(&self) -> Option<String> {
        let situation = self.history_situation();
        let Back::Go { to, extends } = self.history.plan_back(&situation) else {
            return None;
        };
        let label = to.label(situation.form, &|selection| {
            self.carve_selection_title(selection)
        });
        Some(if extends {
            format!("Previous: {label}, and expand")
        } else {
            format!("Previous: {label}")
        })
    }

    /// Takes a layer away: the same thing `Esc` does for it.
    fn take_layer(&mut self, layer: Layer, window: &mut Window, cx: &mut Context<Self>) {
        match layer {
            Layer::Menu => {
                if self.carve.options.menu {
                    self.carve.options.menu = false;
                } else if self.carve.options.row_menu.is_some() {
                    self.opt_close_row_menu(false, window, cx);
                } else if self.look.layer_popup.is_some() {
                    self.look_close_layer_popup(cx);
                } else if std::mem::take(&mut self.look.level_prompt) {
                    cx.notify();
                } else if self.look.every.only.take().is_some() {
                    self.look.every.open = None;
                }
            }
            Layer::Place => {
                if self.picking.placing.is_some() {
                    self.end_place(cx);
                } else {
                    self.end_object_place(cx);
                }
            }
            // As `Esc` while selecting: Pick ends and the form it was started from comes back.
            Layer::Pick => self.end_select(cx),
            Layer::List => self.look.crumb_menu = false,
            Layer::All => self.all_back(cx),
            Layer::PanelSheet | Layer::Panel => self.carve_library_back(cx),
        }
        window.focus(&self.root_focus);
    }

    /// Puts the window on `to`, the place the history has just moved to. The route, the selection,
    /// the Library panel, the filter and the search are given back as they were; the page is shown;
    /// when the column has no such page (`extends`) the window widens first. The focus goes to the
    /// head of the page: no control is known to have led away from it.
    fn restore_stop(
        &mut self,
        to: &Stop,
        extends: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.launcher.leave();
        self.dev = None;
        self.library.armed = None;
        self.library.arm_timer = None;
        self.library.usage = to.view.usage;
        if self.library.search.read(cx).value() != to.view.search {
            let search = self.library.search.clone();
            let text = to.view.search.clone();
            search.update(cx, |input, cx| input.set_value_at_start(&text, cx));
        }
        self.settings.router_mut().replace(to.route.clone());
        self.carve.select(to.selection.clone());
        // What the page stood for comes back with it.
        self.carve.place = to.place.on(&to.selection);
        self.carve.library = to.panel;
        // The row whose window was open there has it again, once its page is drawn; a
        // place left with none open has none.
        match &to.row {
            Some(row) => self.row_window_follow(row.clone().into()),
            None => {
                self.row_window_close(window, cx);
            }
        }
        if let Some(key) = scroll_key_of(to) {
            self.scroll_handle(&key)
                .set_offset(point(px(0.), px(-to.scroll)));
        }
        match to.page {
            Page::Carve => {
                if self.is_extended() {
                    self.show_carve_page();
                }
                window.focus(&self.root_focus);
            }
            Page::Settings => {
                if self.is_extended() {
                    self.show_settings_page();
                    window.focus(&self.body_focus);
                } else if extends && !crate::inert::is_on() {
                    // The column widens and the page comes with it (`Page::after`); until it has,
                    // the history does not read the window.
                    self.history_hold = Some((Mode::Full, Instant::now()));
                    self.request_mode(Mode::Full, Show::Keep, true, cx);
                }
            }
        }
        self.look_wallpaper_refresh(cx);
        cx.notify();
    }

    /// The column was dismissed: what it lived is forgotten, the next entry starts afresh.
    pub(crate) fn clear_history(&mut self, cx: &App) {
        let here = self.current_stop(cx);
        self.history.clear(here);
    }
}
