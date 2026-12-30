//! Carve, gloof's first editor: the compact mode of the one Settings window and a
//! page of its full form.
//!
//! This is the root view the [`Shell`] renders while the window is compact (`mode`), and next to the
//! sidebar while the full window shows the page Carve (`page`): the same entity as the pages of
//! Settings, so the route, the drafts and the focus are the ones the user left. In the full window the
//! head is the window's one header (`caption`: `Go to…`, `Pick`, the toggle of the form and the buttons of
//! the window, minimize and close in the column) and the sidebar and Library are there, the root has no field and no `Library` or `Composition` button, and the page
//! has the width and the margins of every other page ([`crate::layout::PAGE_MAX_WIDTH`], owner's
//! review: one layout for all the pages of the full window).
//!
//! ```text
//! [⌕ Ctrl K]     [Select on desktop] [⤢] [ ⇥ ][ x ]          header: the functions (`caption`)
//! Carve                                                   the title of the page, under it
//! Foundations                                             the root, one page, no tabs: what applies
//!   Accent color   Frame   Density   Glass                everywhere, then the tree of the objects
//! Objects                                                +      the one `Add` sheet
//!   Status bars    All ›   main ›
//!   Docks          All ›   dock-main ›
//!   Modules ›                                              a page of its own: the types, where they stand
//! Components                                              what exists once (no `+`)
//!   Launcher ›   Popups ›
//! [   Library   ] [   Composition   ]                    a fixed row above the footer ([`library`], [`composition`])
//!
//! < dock-main v ⋯                                         a selected object: the way up, its name,
//!                                                         its neighbours, its `⋯`;
//!                                                         a placed module's `v` lists the other
//!                                                         modules of its object
//! [All docks|This dock only] Changes apply to all docks.  the one scope of the page of a Bar, a Dock
//!                                                         or a module (`options::scope`)
//! v Position · v Visibility · > Size · > Appearance …     its sections (`options::page`): only this
//!                                                         scrolls
//! 2 changes                                  [ Save ]     footer: the one Save (the recap sheet)
//! ```
//!
//! Nothing here depends on the viewport: the window is resizable between its minimum and the
//! screen, the body scrolls, every size comes from the kit tokens (so the Theme styles it like the
//! rest of Settings). The header's drag area starts the system move loop ([`crate::frame`]): GPUI's
//! own drag areas only work with a title bar drawn by GPUI. The column's `Expand` widens the window
//! to the whole of Settings without changing the page ([`Shell::expand_form`]); the header is the same
//! line in both forms (`caption`).
//!
//! What Carve edits is a [`CarveSession`] of the model, kept in the [`State`] of the
//! [`Shell`]: the selection (object, part, state, face) and the mode. A trip through full Settings
//! brings back the selection ([`State::left_for_full`], [`State::back_in_carve`]).
//!
//! A Bar, a Dock, a placed module and their pages of all of a kind have one page
//! ([`Shell::opt_object_page`]): behaviour and appearance together, under one scope; the parts of
//! their appearance are pages of the Look face. What keeps faces (the Launcher, an Effect, the
//! Popups) has two extension points, [`Shell::render_look_face`] and
//! [`Shell::render_options_face`]; they receive the selection and draw its body. The Look face
//! ([`look`]) answers with a [`look::Body`]: a body that scrolls in the window's scroll area, with
//! the Effects of an object glued under it, or one that fills the window and scrolls by itself (the
//! table of `All`): only this shell draws the way up and the reach.
//! The root, the list of the modules (`Modules`) and the composition (`Composition`:
//! the base Theme and the layers) are pages with no tabs: each is one page whatever the face,
//! which the object then opened keeps. `Esc` closes one thing at a time
//! ([`Shell::carve_escape`]) before it leaves. The one Save opens the recap sheet ([`recap`]). The
//! toggle of the header opens the whole window on the page Carve where it is, and `Go to…` a page of
//! Settings in it: the pages of the objects and of the Theme are Carve's now.
//! `Manage applications` of a Dock is a dialog over the column ([`crate::objects`]), no page.

pub(crate) mod anchor;
pub(crate) mod arrival;
pub(crate) mod birth;
pub(crate) mod compare;
pub(crate) mod composition;
pub mod demo;
pub(crate) mod hide;
pub(crate) mod library;
pub(crate) mod look;
pub(crate) mod options;
pub(crate) mod pick;
pub mod recap;
pub(crate) mod row_window;
pub(crate) mod try_on;
pub(crate) mod update_mark;

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, MouseButton,
    NavigationDirection, ParentElement, SharedString, StatefulInteractiveElement, Styled, Window,
    div, prelude::*, px,
};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::ellipsis::Ellipsis;
use loof_gpui_kit::focus::{self, Cancel, focus_ring};
use loof_gpui_kit::icons::Icon;
use loof_gpui_kit::interaction::event_is_activation;
use loof_gpui_kit::scroll_area::ScrollArea;
use loof_gpui_kit::toast::ToastPlace;
use loof_gpui_kit::tokens::{Tokens, tokens};
use loof_gpui_kit::tooltip::tooltip_text;
use loof_settings_model::carve::{CarveSession, Face, Object, Selection};
use loof_settings_model::catalog;
use loof_settings_model::modules_list;
use loof_settings_model::nav::{self, ObjectKind};
use loof_settings_model::route::{Element, LibraryTab, Route};
use loof_settings_model::theme_editor::hierarchy;
use loof_settings_model::theme_editor::look::part_label;

use crate::app::Shell;
use crate::frame::{self, Mode, Show};

/// What Carve remembers between two frames; it lives in the [`Shell`], so a round trip through
/// full Settings loses nothing.
#[derive(Debug, Default)]
pub struct State {
    session: CarveSession,
    /// What the configuration keeps between two frames and the model does not carry (the `⋯` menu,
    /// the Add sheet, the rename field): per window, like the selection.
    pub(crate) options: options::Ui,
    /// What the page of an object keeps: the sections unfolded per kind, a section to reveal.
    pub(crate) page: options::page::PageUi,
    /// `Compare` held: the previews are suspended (`compare`).
    pub(crate) compare: compare::Hold,
    /// How Carve came and where it was called from: the sweep, the birth, the exit, `H` (`birth`).
    pub(crate) entry: birth::Entry,
    /// The Library is open in Carve's column, in place of the selection's face (`library`).
    pub(crate) library: bool,
    /// What the `Composition` page keeps between two frames: the open menu, the armed removal.
    pub(crate) composition: composition::CompositionUi,
    /// The last selection that was not the `Composition` page: what the sidebar's `Carve` entry
    /// reopens when the composition is what is shown.
    last_beyond_composition: Option<Selection>,
    /// What the page stands for beside its selection: the history keeps it with each place.
    pub(crate) place: loof_settings_model::history::PagePlace,
    /// `Discard` has been pressed once and asks.
    pub(crate) discard_armed: bool,
}

impl State {
    pub fn selection(&self) -> &Selection {
        self.session.selection()
    }

    pub fn selection_mut(&mut self) -> &mut Selection {
        self.session.selection_mut()
    }

    /// Replaces what Carve edits. The Library panel closes: a selection is a thing to edit.
    pub fn select(&mut self, selection: Selection) {
        *self.session.selection_mut() = selection;
        self.library = false;
    }

    /// The selection one step up, if there is one, and the form of the window lets it: the page of an
    /// Effect leads back to what opened it, a placed module to its object, the rest one level at a
    /// time to the root, which has none. In the full window the `Composition` page is a root of its
    /// own (an entry of the sidebar) and has none either (`history::up_of`). `‹` and `Esc` both
    /// read this; going to another page is `Previous`, never a step up.
    pub(crate) fn up_target(&self, extended: bool) -> Option<Selection> {
        let current = self.session.selection();
        if matches!(current.object(), Object::Effect { .. })
            && let Some(back) = &self.place.effect_return
        {
            return Some(back.clone());
        }
        let form = if extended {
            loof_settings_model::history::Form::Extended
        } else {
            loof_settings_model::history::Form::Compact
        };
        loof_settings_model::history::up_of(form, current)
    }

    /// One step up ([`State::up_target`]). `false` when there is none.
    pub(crate) fn go_up(&mut self, extended: bool) -> bool {
        let Some(up) = self.up_target(extended) else {
            return false;
        };
        if matches!(self.session.selection().object(), Object::Effect { .. }) {
            self.place = loof_settings_model::history::PagePlace::default();
        }
        *self.session.selection_mut() = up;
        true
    }

    /// Notes what the selection of this frame says: the last target that is not the composition, and the ways back that last as long as the page that has them. The
    /// places the window has been in are the history's (`window_history`).
    pub(crate) fn note_selection(&mut self) {
        let current = self.session.selection();
        if !matches!(current.object(), Object::Composition)
            && self.last_beyond_composition.as_ref() != Some(current)
        {
            self.last_beyond_composition = Some(current.clone());
        }
        // The way back and the level of an Effect last as long as its page.
        if !matches!(current.object(), Object::Effect { .. }) {
            self.place = loof_settings_model::history::PagePlace::default();
            self.options.effect_open = None;
            self.options.motion = Default::default();
        }
    }

    /// What a click on `Carve` in the sidebar shows: the selection if it is not the `Composition`
    /// page, otherwise the last one that was not (the root when there was none).
    pub(crate) fn reopen_target(&self) -> Selection {
        let current = self.session.selection();
        if !matches!(current.object(), Object::Composition) {
            return current.clone();
        }
        self.last_beyond_composition
            .clone()
            .unwrap_or_else(Selection::root)
    }

    /// The window goes to full Settings: the selection stays as it is, no page of full Settings
    /// edits one.
    pub(crate) fn left_for_full(&mut self) {
        self.session.show_full();
    }

    /// The window comes back to Carve from full Settings.
    pub(crate) fn back_in_carve(&mut self) {
        self.session.show_compact();
    }
}

/// The room above a banner under the header, and below it when faces follow (the 12 px rhythm of
/// the mockup).
const BANNER_GAP: f32 = 12.;

/// The least width the name of the page keeps on its title line, at `size` px: the whole of a short
/// name (a generous mean advance of a glyph is counted, no window measures it here), the first
/// characters of a long one and its `…`. Never zero for a name: the line never shows the way up and
/// `▾` side by side with nothing between them. Half the size a glyph: at the narrowest column (480 px) the
/// four words of a Dock's title (`Rename`, `Turn off`, `Remove`, `⋯`) left the `⋯` half out of the window
/// when the name held 0.62 of it.
pub(crate) fn title_floor(title: &str, size: f32) -> f32 {
    const MOST: f32 = 160.;
    (title.chars().count() as f32 * size * 0.5).min(MOST)
}

fn face_key(face: Face) -> &'static str {
    match face {
        Face::Look => "look",
        Face::Options => "options",
    }
}

/// The objects the root lists, in order: the Status bars, the Docks, then the Launcher.
pub fn objects(config: &serde_json::Value) -> Vec<Object> {
    let mut found = Vec::new();
    for kind in [ObjectKind::StatusBar, ObjectKind::Dock] {
        for name in nav::object_instances(config, kind) {
            found.push(Object::instance(kind, name));
        }
    }
    found.push(Object::Launcher);
    found
}

impl Shell {
    /// The Carve root view. Same entity as Settings, nothing that reads the viewport.
    pub(crate) fn render_carve(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = tokens(cx);
        let entity = cx.entity();
        let extended = self.is_extended();
        self.carve.note_selection();
        self.opt_disarm_on_change();
        // `Add a module` of the right-click menu of the desktop: the sheet of the object opens on its
        // page.
        if let Some(object) = self.carve.options.add_pending.take() {
            self.opt_open_add(object, window, cx);
        }
        // The recap sheet was just opened (maybe from a hotkey): the keyboard goes to Carve's root,
        // so Esc closes the sheet.
        if std::mem::take(&mut self.recap.focus_pending) {
            let focus = self.root_focus.clone();
            window.on_next_frame(move |window, _| window.focus(&focus));
        }
        self.settle_tier_preview(window, cx);
        // Pick's outlines follow the selection and the scope (`pick`), the layer of the desktop the
        // objects being placed and the new ones of the draft, and the column its placement.
        self.sync_pick(cx);
        self.sync_layer(cx);
        // The object selected appears on the desktop and is outlined there, Pick on or not.
        self.sync_focus(cx);
        // The full window asks the desktop to outline the object edited, once per appearance of the page.
        if extended {
            self.outline_the_page(cx);
        }
        // An object or a module being placed folds the column to one line: nothing else of it is
        // drawn. The full window does not fold: its line is the foot of the page
        // (`place_foot`), and what covers the page (the popups below) is hidden all the same.
        let placing = self.fold_line();
        let folded = placing.clone().filter(|_| !extended);
        // A banner under the header has 12 px above and below it (the rhythm of the mockup): the
        // faces then need no step of their own under it.
        // A page with no faces (the root, the list of the modules) already has its own step.
        let below = if self.carve.selection().is_page() {
            0.
        } else {
            BANNER_GAP
        };
        let banner = self.render_status_banner_spaced(&t, &entity, BANNER_GAP, below);
        let banner_shown = banner.is_some();
        let tip = if placing.is_none() {
            self.render_tip(&t, cx)
        } else {
            None
        };
        let (header, banner, band, body, footer) = match folded.clone() {
            Some(line) => (self.place_line(&t, line, cx), None, None, None, None),
            None => (
                self.carve_header(&t, window, cx),
                banner,
                self.render_try_on_band(&t, false, cx),
                Some(self.carve_body(&t, banner_shown, window, cx)),
                Some(self.render_footer(&t, cx)),
            ),
        };
        // The toasts sit above the footer (`Compare`, `Discard`, `Save`), never over it: in the flow of
        // the recap sheet while it is open, in the corner of the body otherwise, and in the corner of
        // the column while it is folded to one line.
        let sheet = (self.changes_open && folded.is_none()).then(|| {
            self.toasts
                .update(cx, |toasts, _| toasts.set_place(ToastPlace::InFlow));
            self.render_recap_sheet(&t, cx)
        });
        if sheet.is_none() {
            self.toasts
                .update(cx, |toasts, _| toasts.set_place(ToastPlace::Corner));
        }
        let (body, toasts) = match body {
            Some(body) if sheet.is_none() => (
                Some(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        // Back in the page, `Select on desktop` has done its work.
                        .capture_any_mouse_down(cx.listener(
                            |shell, _: &gpui::MouseDownEvent, _, cx| shell.settle_select(cx),
                        ))
                        .child(body)
                        .child(self.toasts.clone())
                        .into_any_element(),
                ),
                None,
            ),
            body => (body, sheet.is_none().then(|| self.toasts.clone())),
        };
        // "Manage applications" of a Dock, modal over the column; it sizes itself on the window.
        let manage = if self.objects.manage.is_some() && placing.is_none() {
            self.viewport_width
                .set(f32::from(window.viewport_size().width));
            self.viewport_height
                .set(f32::from(window.viewport_size().height));
            self.obj_manage_dialog(&t, cx)
        } else {
            None
        };
        // `Add`, a popup over the whole window; the Place it starts folds the column and hides it.
        let add = if placing.is_none() {
            self.opt_add_popup(&t, window, cx)
        } else {
            None
        };
        // `Only dock-right…` and the sheet of a layer, over the window like `Add`.
        let layers = if placing.is_none() {
            self.look_layer_popup(&t, window, cx)
        } else {
            None
        };
        // The icon modal of the `Icons` decision, over the window like `Add`.
        let icons = if placing.is_none() {
            self.look_icons_modal(window, cx)
        } else {
            None
        };
        // `Change Theme`, over the window like them.
        let theme_modal = if placing.is_none() {
            self.look_theme_modal(window, cx)
        } else {
            None
        };
        // The name and description dialog, then the offer of a fresh copy, over `Change
        // Theme` when they came from there.
        let theme_info = self.render_theme_info_dialog(cx);
        let copy_offer = self.look_theme_copy_offer(cx);
        // The modal of a block of sides or corners (`Set each side`), over the window like them.
        let sides = if placing.is_none() {
            self.look_sides_modal(window, cx)
        } else {
            None
        };
        // The modal of the origin of Popup motion, over the window like them.
        let motion_origin = if placing.is_none() {
            self.popup_motion_origin_modal(cx)
        } else {
            None
        };
        // The icon modal of a module, over the window like the pack's.
        let module_icons = if placing.is_none() {
            self.look_module_icons_modal(window, cx)
        } else {
            None
        };
        // The Go to… palette (Ctrl K, or the field of the root), over the column.
        let goto = if placing.is_none() {
            self.render_goto(&t, window, cx)
        } else {
            None
        };
        // `Add a new bar` / `Add a new dock`: the full window draws it over its column and page.
        let add_object = (!extended && placing.is_none())
            .then(|| self.render_add_object(&t, cx))
            .flatten();
        // The `Reset` sheet, the same way.
        let your_changes = if !extended && placing.is_none() {
            [self.render_reset_sheet(&t, cx)]
                .into_iter()
                .flatten()
                .collect()
        } else {
            Vec::new()
        };
        focus::tab_navigation(div().id("carve-root"))
            .track_focus(&self.root_focus)
            // The action that minimizes the column (`hide`): no key asks for it, the self-tests do.
            // The full window has its own `-`: it is a window among the others.
            .when(!extended, |root| root.key_context(hide::CONTEXT))
            .on_action(cx.listener(hide::on_hide))
            // Esc closes the recap sheet when it is open, otherwise it leaves Carve (the same as the
            // close button); when the window has not the keyboard, the hotkey of `control` brings
            // the same request.
            .on_action(cx.listener(|shell, _: &crate::goto::OpenGoto, window, cx| {
                // The `Add` popup is modal: the palette is not for what is behind it.
                if shell.carve.options.add.is_none() {
                    shell.open_goto(window, cx);
                }
            }))
            .on_action(cx.listener(|shell, _: &Cancel, window, cx| {
                // In the column, an `Esc` that closes nothing leaves Carve. In the full window
                // (`Extended`) it never does: the window is Settings'.
                if !shell.carve_cancel(window, cx) && !shell.is_extended() {
                    shell.leave_carve(cx);
                }
            }))
            .map(|root| pick::wire(root, cx))
            // `Previous` and `Next` (Alt+←, Alt+→, the buttons of the mouse) are the window's one
            // history, in the column as in the full window; the full window's root carries them
            // for the sidebar too (`chrome`).
            .when(!extended, |root| {
                root.on_action(cx.listener(|shell, _: &crate::goto::GoBack, window, cx| {
                    if shell.goto.is_none() {
                        shell.previous(window, cx);
                    }
                }))
                .on_action(
                    cx.listener(|shell, _: &crate::goto::GoForward, window, cx| {
                        if shell.goto.is_none() {
                            shell.next(window, cx);
                        }
                    }),
                )
                .on_mouse_up(
                    MouseButton::Navigate(NavigationDirection::Back),
                    cx.listener(|shell, _, window, cx| {
                        if shell.previous(window, cx) {
                            cx.stop_propagation();
                        }
                    }),
                )
                .on_mouse_up(
                    MouseButton::Navigate(NavigationDirection::Forward),
                    cx.listener(|shell, _, window, cx| {
                        if shell.next(window, cx) {
                            cx.stop_propagation();
                        }
                    }),
                )
            })
            .relative()
            // The column is the whole window; in the full window the editor is the page next to the
            // sidebar.
            .map(|root| {
                if extended {
                    root.flex_1().min_w_0().h_full()
                } else {
                    root.size_full()
                }
            })
            .flex()
            .flex_col()
            .bg(t.colors.bg)
            .text_color(t.colors.text)
            .font_family(t.typography.font.clone())
            .text_size(px(t.typography.base))
            .child(header)
            .children(banner)
            .children(band)
            .children(tip)
            .children(body)
            .children(footer)
            .children(sheet)
            .children(manage)
            .children(add)
            .children(layers)
            .children(icons)
            .children(theme_modal)
            .children(theme_info)
            .children(copy_offer)
            .children(sides)
            .children(motion_origin)
            .children(module_icons)
            .children(goto)
            .children(add_object)
            .children(your_changes)
            .children(toasts)
            .into_any_element()
    }

    /// `Esc` on the page Carve: closes the most recent layer, then goes up one step of the editor.
    /// `false` when there was nothing to close, so the caller decides what a bare `Esc` does.
    pub(crate) fn carve_cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // The window of a row, pinned or previewed, goes first, as in `dismiss_layer`: the
        // page's own `Esc` would go up a step and leave it open.
        if self.goto.is_none() && self.row_window_close(window, cx) {
            return true;
        }
        if self.goto.is_some() {
            self.close_goto(window, cx);
        } else if self.look.sides.is_some() {
            self.look_sides_close(window, cx);
        } else if self.carve.options.motion.origin_open {
            self.popup_motion_origin_close(cx);
        } else if self.look.icons.is_some() {
            self.look_icons_cancel(window, cx);
        } else if self.library.theme_info.is_some() {
            self.theme_info_cancel(cx);
        } else if self.library.copy_offer.is_some() {
            self.library_dismiss_copy(cx);
        } else if self.look.theme_modal.is_some() {
            self.look_theme_modal_cancel(window, cx);
        } else if self.look.module_icons.is_some() {
            self.look_module_icons_cancel(window, cx);
        } else if self.objects.manage.is_some() {
            self.obj_close_manage(window, cx);
        } else if self.changes_open {
            self.close_recap(window, cx);
        } else if self.tour.is_some() && self.carve.options.add.is_none() {
            self.close_tour(window, cx);
        } else {
            return self.carve_escape(cx);
        }
        true
    }

    /// The name of a selection, as the title of the window says it.
    pub(crate) fn carve_selection_title(&self, selection: &Selection) -> String {
        if let Object::Effect { id } = selection.object()
            && let Some(effect) = self.settings.effects_catalog().effect(id)
        {
            return effect.name.clone();
        }
        // The Popups at the level of one kind are the page of that kind, a line of the sidebar:
        // `Flyout`, never `Popups` under a line that says `Flyout`.
        if let (Object::Popups, None, loof_settings_model::carve::Reach::Narrow(key)) =
            (selection.object(), selection.part(), selection.reach())
            && let Some((_, label)) = loof_settings_model::column::POPUP_KINDS
                .iter()
                .find(|(own, _)| own == key)
        {
            return (*label).to_owned();
        }
        // A part that holds settings only reads `Size`, as the crumbs of the funnel say it.
        selection.title(&|id| self.carve_label_of(id))
    }

    /// The registry label of a Theme node or a module (`dock.items`, `modules.cpu`), the funnel's: none
    /// for an id the registry does not name.
    pub(crate) fn carve_label_of(&self, id: &str) -> Option<String> {
        let registry = self.settings.registry();
        // A Bar or a Dock that gloof named reads by its edge (`Top bar`).
        if let Some((kind, name)) = loof_settings_model::objects::instance_of_label_id(id) {
            return Some(loof_settings_model::objects::instance_title_on(
                registry,
                self.settings.config().draft(),
                kind,
                name,
                &self.objects.info,
            ));
        }
        part_label(registry, id).or_else(|| {
            let label = hierarchy::label_of(registry, id);
            (label != id).then_some(label)
        })
    }

    /// Puts Carve on `selection`. The page is Carve's afterwards and **the form does not change**:
    /// the full window shows the editor next to its sidebar, the column stays the column
    /// (it switches only if it was hidden). The entry of the redirects of the old routes, of "Carve
    /// this Dock", of a line of `Go to…` and of the plan of Home.
    pub(crate) fn open_carve(
        &mut self,
        selection: Selection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The place the editor is left from goes in the history before the selection moves.
        self.note_history(cx);
        self.carve.select(selection);
        if self.is_extended() {
            self.show_carve_page();
        }
        if self.on_carve_page() {
            window.focus(&self.root_focus);
        }
        self.look_wallpaper_refresh(cx);
        if !self.is_extended() {
            self.request_mode(Mode::Compact, self.reveal(), true, cx);
        }
        cx.notify();
    }

    /// Full Settings on **Home**, where what is active and its health are, or on the Library when that
    /// is what Carve shows (its panel): what the gear of the header did before the toggle replaced
    /// it, kept for the self-tests that play that trip. Never on a page of the objects or of the
    /// Theme: Carve edits those, Settings does not have them any more.
    pub(crate) fn open_settings(&mut self, cx: &mut Context<Self>) {
        let route = self.settings_route_for_carve();
        self.navigate(route, cx);
        self.request_mode(Mode::Full, Show::Keep, true, cx);
    }

    /// The page full Settings opens on from Carve: the Library (its tab and sheet, which the panel
    /// keeps in the router) while the panel is open, Home otherwise.
    fn settings_route_for_carve(&self) -> Route {
        if self.carve.library {
            let current = self.settings.router().current();
            if matches!(current.element(), Element::Library { .. }) {
                return current.clone();
            }
            return catalog::tab_route(LibraryTab::Themes);
        }
        Route::new(Element::Overview)
    }

    /// `Esc`, before it leaves Carve: it closes one thing, in the order of the spec: the
    /// sheet of the Library panel, then the panel; a gesture in progress, the header's `…` menu,
    /// `Every value`; then it goes up one step of the editor, on either face
    /// (`history::plan_escape`). `true` if it did something, so the window stays: at the root, the
    /// column's last `Esc` hides it (the caller) and the full window's does nothing.
    pub(crate) fn carve_escape(&mut self, cx: &mut Context<Self>) -> bool {
        if self.carve.library {
            self.carve_library_back(cx);
            return true;
        }
        // `Add a module` is over the window: `Esc` goes from the detail to the list, then closes it,
        // wherever the focus is in it.
        if self.carve.options.add.is_some() {
            self.add_escape(cx);
            return true;
        }
        // The menu of an object, opened by the pointer (the keyboard's closes from inside).
        if self.carve.options.menu || self.carve.options.row_menu.is_some() {
            let options = &mut self.carve.options;
            options.menu = false;
            options.row_menu = None;
            options.armed = None;
            options.armed_at = None;
            cx.notify();
            return true;
        }
        if matches!(self.carve.selection().object(), Object::Effect { .. }) {
            if std::mem::take(&mut self.look.level_prompt) || self.carve.go_up(self.is_extended()) {
                cx.notify();
                return true;
            }
            return false;
        }
        if self.look_active() {
            if self.look_cancel_gesture(cx) {
                return true;
            }
            if self.look.layer_popup.is_some() {
                self.look_close_layer_popup(cx);
                return true;
            }
            if std::mem::take(&mut self.look.crumb_menu)
                || std::mem::take(&mut self.look.level_prompt)
            {
                cx.notify();
                return true;
            }
            // `All` is a mode, not a layer; only the exceptions of a decision stand over the root.
            if self.look.every.only.take().is_some() {
                self.look.every.open = None;
                cx.notify();
                return true;
            }
        }
        // `All settings` is left for the page it was opened from.
        if self.all_is_open() {
            self.all_back(cx);
            return true;
        }
        if self.carve.go_up(self.is_extended()) {
            cx.notify();
            return true;
        }
        false
    }

    /// The nib of the head: the root of Carve, from wherever the editor is (the Library panel closes).
    pub(crate) fn carve_go_home(&mut self, cx: &mut Context<Self>) {
        if self.carve.library {
            self.carve_close_library(cx);
        }
        self.carve.select(Selection::root());
        self.look.crumb_menu = false;
        self.look.level_prompt = false;
        self.look.layer_popup = None;
        cx.notify();
    }

    /// The head of the window: the line of the header (`caption`), then the title of the page: the
    /// way up, what is being edited and its neighbours. The name moves the column.
    fn carve_header(&mut self, t: &Tokens, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        // `All settings` has its own head: the way back to its page, and its title.
        if self.all_is_open() {
            let lead = self.all_header_lead(t, cx);
            return self.window_header(t, window, lead, cx);
        }
        let entity = cx.entity();
        let hwnd = self.frame.hwnd();
        let selection = self.carve.selection().clone();
        let title = if self.carve.library {
            "Library".to_owned()
        } else {
            self.carve_selection_title(&selection)
        };
        let object = !self.carve.library && !selection.is_root();
        // `‹` is the same button on an object and on the Library: it goes back to where Carve was.
        // On an object it is one step up in Carve, never to another page, and it is absent at the
        // root (the `Composition` page of the full window is one: an entry of the sidebar).
        let library = self.carve.library;
        let back_to = if selection.is_root() {
            "Theme".to_owned()
        } else {
            self.carve_selection_title(&selection)
        };
        let parent = (object && !library)
            .then(|| self.carve.up_target(self.is_extended()))
            .flatten()
            .map(|parent| self.carve_selection_title(&parent));
        let publish = self.publishes_header();
        let up = (parent.is_some() || library).then(|| {
            let entity = entity.clone();
            let extended = self.is_extended();
            let button = Button::icon_button("carve-up", Icon::Back)
                .small()
                .ghost()
                .tooltip(if library {
                    format!("Back to {back_to}")
                } else {
                    format!("Back to {}", parent.clone().unwrap_or_default())
                })
                .on_click(move |_, cx| {
                    entity.update(cx, |shell, cx| {
                        if library {
                            shell.carve_close_library(cx);
                            return;
                        }
                        shell.carve.go_up(extended);
                        shell.look.crumb_menu = false;
                        shell.look.level_prompt = false;
                        shell.look.layer_popup = None;
                        cx.notify();
                    });
                });
            div()
                .relative()
                .flex_none()
                .when(publish, |slot| {
                    slot.child(crate::caption::probe(frame::Zone::Control))
                })
                .child(button)
        });
        // The way to the Theme page, the root of the editor, in the compact form only: the column of
        // the full window has its entry. `▾` only goes from an object to its neighbours, `‹`
        // one step up: this goes to the root at once (owner's review).
        // It is the first of the way, before `‹`: the navigation band reads from the root (owner's
        // second review of 20 Nov).
        // While the form changes it fades with the column's look (`form_motion`).
        let home_weight = crate::form_motion::presence(false, self.form_fullness());
        let home_room = t.spacing.control_height_sm;
        let home = (home_weight > 0. && (library || !selection.is_root())).then(|| {
            let entity = entity.clone();
            let button = Button::icon_button("carve-home", Icon::NavTheme)
                .small()
                .ghost()
                .tooltip("Go to Theme")
                .on_click(move |_, cx| {
                    entity.update(cx, |shell, cx| shell.carve_go_home(cx));
                });
            let slot = div()
                .relative()
                .flex_none()
                .when(publish, |slot| {
                    slot.child(crate::caption::probe(frame::Zone::Control))
                })
                .child(button)
                .children(self.tour_mark(crate::tour::Mark::ThemeEntry))
                .into_any_element();
            if home_weight < 1. {
                crate::caption::fading(slot, home_weight, home_room)
            } else {
                slot
            }
        });
        // A page (the list of the modules) has no neighbours: `‹` goes up, that is all. A module
        // alone in its object has none either.
        // A module edited for all the Docks is no module of one of them: no neighbours either.
        let in_all = selection.in_all_of();
        let alone = matches!(selection.object(), Object::Module { .. })
            && (in_all.is_some()
                || modules_list::siblings_of(self.settings.config().draft(), selection.object())
                    .is_empty());
        // The menu hangs from `▾` itself, so that it opens under it in both forms.
        let menu = (object && !selection.object().is_page() && !alone && self.look.crumb_menu)
            .then(|| self.carve_neighbours_menu(t, &selection, cx));
        let neighbours = (object && !selection.object().is_page() && !alone).then(|| {
            let entity = entity.clone();
            let hover = cx.listener(|shell: &mut Self, hovered: &bool, _, _| {
                shell.look.neighbours_hovered = *hovered;
            });
            let button = Button::icon_button("carve-neighbours", Icon::ChevronDown)
                .small()
                .ghost()
                .selected(self.look.crumb_menu)
                .tooltip(if matches!(selection.object(), Object::Module { .. }) {
                    "Other modules of this object"
                } else {
                    "Other objects"
                })
                .on_click(move |_, cx| {
                    entity.update(cx, |shell, cx| {
                        shell.look.crumb_menu = !shell.look.crumb_menu;
                        cx.notify();
                    });
                });
            div()
                .id("carve-neighbours-slot")
                .relative()
                .flex_none()
                .on_hover(hover)
                .when(publish, |slot| {
                    slot.child(crate::caption::probe(frame::Zone::Control))
                })
                .child(button)
                .children(menu)
        });
        // What can be done to a Bar, a Dock or a placed module: a toolbar at the right of its title
        // line.
        // `Remove`, `Turn off` and the moves are those of a placed module in its object: the page of
        // a module in all the Docks has none of them.
        let more = (object
            && in_all.is_none()
            && (options::has_actions(selection.object())
                || matches!(selection.object(), Object::Type { .. })))
        .then(|| self.opt_title_actions(t, selection.object(), cx))
        .flatten()
        .map(|more| {
            div()
                .relative()
                .flex_none()
                .when(publish, |slot| {
                    slot.child(crate::caption::probe(frame::Zone::Control))
                })
                .child(more)
        });
        // The eye: on the page of a Dock that hides by itself, what hides is kept in view while
        // the page is open; turned off, it hides as usual. The tooltip says the state it is in.
        let eye = (object && self.page_holds_view()).then(|| {
            let held = self.view_held();
            let entity = entity.clone();
            div().flex_none().child(
                Button::icon_button("page-eye", if held { Icon::Eye } else { Icon::EyeOff })
                    .small()
                    .ghost()
                    .selected(held)
                    .tooltip(if held {
                        "Shown while you edit"
                    } else {
                        "Hidden as usual"
                    })
                    .on_click(move |_, cx| {
                        entity.update(cx, |shell, cx| shell.toggle_view_held(cx));
                    }),
            )
        });
        // The title of the page, under the line of the header: the way up, the name, its
        // neighbours and its `⋯`. In the column it moves the window, like the free room of the line.
        let extended = self.is_extended();
        // The name never gives all of its room away: the full window had the way up and `▾` with
        // nothing between them (owner's review of the redesign). It shrinks to `…` below its width,
        // not below [`title_floor`].
        // The page of a placed module says where it is placed, beside its title:
        // `Applications in main_dock`, or `Applications in all docks` from the page of the Docks.
        // It is what says the scope: the page has no selector.
        let placed_in = match selection.object() {
            Object::Module { kind, .. }
                if !library && selection.part().is_none() && in_all.is_some() =>
            {
                Some(format!("in {}", kind.all_words().to_lowercase()))
            }
            Object::Module { kind, instance, .. } if !library && selection.part().is_none() => {
                Some(format!(
                    "in {}",
                    self.carve_selection_title(&Selection::new(Object::instance(
                        *kind,
                        instance.clone()
                    )))
                ))
            }
            _ => None,
        };
        let grip = div()
            .id("carve-grip")
            .flex_shrink()
            .min_w(px(title_floor(&title, t.typography.title)))
            .tooltip(tooltip_text(match &placed_in {
                Some(place) => format!("{title} {place}"),
                None => title.clone(),
            }))
            .when(!extended, |grip| {
                grip.on_mouse_down(MouseButton::Left, move |_, _, _| frame::start_move(hwnd))
            })
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(t.spacing.xs))
                    .child(
                        div()
                            .min_w_0()
                            .ellipsis()
                            .text_size(px(t.typography.title))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.colors.text_strong)
                            .child(SharedString::from(title)),
                    )
                    .children(placed_in.map(|place| {
                        div()
                            .min_w_0()
                            // The crash of 26 Nov on `in Top bar · Screen 1` was GPUI's, on any
                            // text cut with `…` and measured again wider: fixed there (patch 15 of
                            // the bridge).
                            .ellipsis()
                            .text_size(px(t.typography.label))
                            .text_color(t.colors.text_muted)
                            .child(SharedString::from(place))
                    })),
            );
        // What is left of the title's line moves the window too.
        let room = div()
            .id("carve-grip-room")
            .flex_1()
            .min_w(px(t.spacing.sm))
            .h_full()
            .when(!extended, |room| {
                room.on_mouse_down(MouseButton::Left, move |_, _, _| frame::start_move(hwnd))
            });
        // The way at the very left of the header and the controls at its very right, the same on
        // every page (Popups, an object, an Effect): the pane of a row, when it opens, pushes them
        // with the page.
        let pushed = self.row_window_pane_room();
        // `Rename` of a Bar or a Dock: its name is a field, in place, with its two buttons; the rest
        // of the line waits for it.
        let rename = match selection.object() {
            Object::Instance { kind, name } if !library => self
                .carve
                .options
                .rename
                .clone()
                .filter(|rename| rename.kind == *kind && rename.name == *name),
            _ => None,
        };
        if let Some(rename) = rename {
            let field = self.opt_rename_row(t, &rename, cx);
            let lead = div()
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(px(t.spacing.xxs))
                .children(home)
                .children(up)
                .child(
                    div()
                        .relative()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .when(publish, |slot| {
                            slot.child(crate::caption::probe(frame::Zone::Control))
                        })
                        .child(field),
                )
                .mr(px(pushed))
                .into_any_element();
            return self.window_header(t, window, lead, cx);
        }
        // The header of the window (`caption`) puts it under its line of controls.
        let lead = div()
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .gap(px(t.spacing.xxs))
            .children(home)
            .children(up)
            .child(grip)
            .children(neighbours)
            .children(eye)
            .child(room)
            .children(more)
            .mr(px(pushed))
            .into_any_element();
        self.window_header(t, window, lead, cx)
    }

    /// The objects next to the one edited, under `▾`: changing object needs no trip by the root. For a
    /// placed module they are the other modules of its object, in the order of the zones, standby
    /// included: the page of a module has no strip of them any more.
    fn carve_neighbours_menu(
        &mut self,
        t: &Tokens,
        selection: &Selection,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = t.colors;
        let others: Vec<(String, Selection)> =
            if matches!(selection.object(), Object::Effect { .. }) {
                // The neighbours of an Effect are the other Effects.
                self.settings
                    .effects_catalog()
                    .effects
                    .clone()
                    .into_iter()
                    .map(|effect| (effect.name, Selection::new(Object::effect(effect.id))))
                    .filter(|(_, other)| other != selection)
                    .collect()
            } else {
                let registry = self.settings.registry();
                let draft = self.settings.config().draft();
                let list = match selection.object() {
                    module @ Object::Module { .. } => modules_list::siblings_of(draft, module),
                    _ => {
                        // The entries of the column that are objects; the Theme is the
                        // way home, beside it.
                        let mut list = objects(draft);
                        list.push(Object::Popups);
                        list.push(Object::Modules);
                        list
                    }
                };
                list.into_iter()
                    .filter(|object| object != selection.object())
                    .map(|object| {
                        let label = object.label(&|id| {
                            if let Some((kind, name)) =
                                loof_settings_model::objects::instance_of_label_id(id)
                            {
                                return Some(loof_settings_model::objects::instance_title_on(
                                    registry,
                                    draft,
                                    kind,
                                    name,
                                    &self.objects.info,
                                ));
                            }
                            let label = hierarchy::label_of(registry, id);
                            (label != id).then_some(label)
                        });
                        (label, Selection::new(object).with_face(selection.face()))
                    })
                    .collect()
            };
        let mut panel = div()
            .id("carve-neighbours-menu")
            .occlude()
            .flex()
            .flex_col()
            .min_w(px(160.))
            .p(px(4.))
            .border_1()
            .border_color(c.border)
            .rounded(px(t.radii.md))
            .bg(c.overlay)
            .shadow(vec![t.shadows.overlay.clone()])
            .on_mouse_down_out(cx.listener(|shell, _, _, cx| {
                if !shell.look.neighbours_hovered {
                    shell.look.crumb_menu = false;
                    cx.notify();
                }
            }));
        for (index, (label, target)) in others.into_iter().enumerate() {
            panel = panel.child(
                div()
                    .id(SharedString::from(format!("carve-neighbour-{index}")))
                    .whitespace_nowrap()
                    .px(px(8.))
                    .py(px(5.))
                    .rounded(px(t.radii.sm))
                    .cursor_pointer()
                    .text_size(px(t.typography.small))
                    .text_color(c.text)
                    .hover(move |style| style.bg(c.control_bg_hover))
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        shell.look.crumb_menu = false;
                        shell.look_goto(target.clone(), cx);
                    }))
                    .child(SharedString::from(label)),
            );
        }
        // Under `▾`, its left edge on the button's: laid out where the button is, painted above all.
        gpui::deferred(
            div()
                .absolute()
                .top(gpui::relative(1.))
                .left_0()
                .pt(px(t.spacing.xxs))
                .child(panel),
        )
        .with_priority(4)
        .into_any_element()
    }

    fn carve_body(
        &mut self,
        t: &Tokens,
        banner_shown: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // The window of a row goes with its page; the row a navigation led to gets it.
        self.row_window_sync();
        // The Library takes the column, under its own way back.
        if self.carve.library {
            self.opt_band_hidden();
            return self.carve_library_body(t, window, cx);
        }
        // A Setup being tried on: what edits is hidden until `Keep` or `Go back`.
        if self.locked_by_try_on() {
            self.opt_band_hidden();
            return self.carve_locked_body(t);
        }
        // `All settings`: the screen stands on the page of its place, and leaves when the
        // person goes elsewhere. The old management of the composition is its `Layers` now.
        self.all_settle();
        if matches!(self.carve.selection().object(), Object::Composition) && !self.all_is_open() {
            self.carve.select(Selection::root());
            self.all_open_layers_page(cx);
        }
        if self.all_is_open() {
            self.opt_band_hidden();
            return self.all_body(t, window, cx);
        }
        // The Launcher is one page (owner's review of 26 Nov): its behaviour, then its `Appearance`,
        // with no tabs. The model still gives it two faces; the page is drawn on `Look`, whatever
        // face it was opened on.
        let launcher = matches!(self.carve.selection().object(), Object::Launcher);
        if launcher && self.carve.selection().face() != Face::Look {
            self.carve.selection_mut().set_face(Face::Look);
        }
        self.page_arrival_leave();
        let selection = self.carve.selection().clone();
        // The root, the list of the modules and the composition are pages with no tabs, drawn
        // whatever the face.
        let root = selection.is_page();
        // A Bar, a Dock, a module and their pages of all of a kind are one page: no faces,
        // one scope row for the configuration and the Theme. Their parts are pages of their
        // appearance.
        let object_page = selection.object().has_object_page();
        if object_page
            && self
                .look
                .every
                .open
                .as_ref()
                .is_some_and(|open| open != &selection)
        {
            // `All settings` is opened from a section on purpose: it does not follow the object.
            self.look.every.open = None;
            self.look.every.only = None;
        }
        let every = self.look.every.open.is_some();
        let page_level = object_page && selection.part().is_none() && !every;
        // The way up and the scope stay; only the settings scroll.
        let bar = (!root && !object_page && !launcher)
            .then(|| self.carve_face_bar(t, &selection, cx))
            .flatten();
        let line = if root {
            None
        } else if object_page {
            self.opt_sync_scope(&selection, cx);
            // A part of the appearance, or the table of every key: the way back to the short list
            // of the page stands under the scope.
            let switch = (!page_level)
                .then(|| self.look_fixed_line(t, &selection, cx))
                .flatten();
            Some(
                div()
                    .flex()
                    .flex_none()
                    .flex_col()
                    .gap(px(t.spacing.xs))
                    .children(switch)
                    .into_any_element(),
            )
        } else {
            match selection.face() {
                Face::Look => self.look_fixed_line(t, &selection, cx),
                Face::Options => match selection.object() {
                    Object::Effect { id } => self.opt_effect_line(t, id, cx),
                    _ => None,
                },
            }
        };
        let notes = (!root && !page_level && selection.face() == Face::Look)
            .then(|| self.look_level_notes(t, &selection))
            .flatten();
        // The Look face draws the root; the list of the modules and the composition are the Options
        // face's pages.
        let body = if page_level {
            look::Body::Scroll {
                content: self.opt_object_page(t, &selection, window, cx),
                pinned: None,
            }
        } else if matches!(
            selection.object(),
            Object::Modules | Object::Composition | Object::Effects
        ) || (!root && selection.face() == Face::Options)
        {
            look::Body::Scroll {
                content: self.render_options_face(&selection, window, cx),
                pinned: None,
            }
        } else if matches!(selection.object(), Object::Launcher)
            && selection.part().is_none()
            && !every
        {
            // The Launcher is one page: its behaviour, then its appearance (no tabs).
            let (appearance, pinned) = match self.render_look_face(&selection, window, cx) {
                look::Body::Scroll { content, pinned } => (content, pinned),
                look::Body::Fill(content) => (content, None),
            };
            look::Body::Scroll {
                content: self.opt_launcher_page(t, appearance, window, cx),
                pinned,
            }
        } else {
            self.render_look_face(&selection, window, cx)
        };
        // The modules of an instance are in the `Modules` of its page, which forgets the band
        // itself when it does not draw it; anywhere else there is none.
        if !page_level {
            self.opt_band_hidden();
        }
        let inner = match body {
            look::Body::Scroll { content, pinned } => div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(
                    ScrollArea::new("carve-scroll")
                        .track_scroll(&self.scroll_handle("carve-scroll"))
                        .flex_1()
                        .min_h_0()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(t.spacing.md))
                                .px(px(t.spacing.page_padding))
                                .py(px(t.spacing.md))
                                .children(notes)
                                .child(content),
                        ),
                )
                .children(pinned)
                .into_any_element(),
            // A body that scrolls by itself (a virtualized list) fills the space, under them.
            look::Body::Fill(content) => div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .children(notes.map(|notes| {
                    div()
                        .flex_none()
                        .px(px(t.spacing.page_padding))
                        .pt(px(t.spacing.md))
                        .child(notes)
                }))
                .child(div().flex_1().min_h_0().child(content))
                .into_any_element(),
        };
        let column = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .children(bar)
            .children(line)
            .child(inner);
        // The faces and the level hang from the header's rule, a step below it, in both forms: the
        // same rhythm whatever the width. A banner has its own room, which already is that step.
        let column = column.when(!root && !banner_shown, |column| column.pt(px(t.spacing.md)));
        if !self.is_extended() {
            return column.into_any_element();
        }
        // The root and the Composition are pages of the sidebar like the others: their body starts
        // 20 px under the header's rule (the scroll area's own 8 px and this step), as Home's does.
        let column = column.when(
            root || matches!(selection.object(), Object::Composition),
            |column| column.pt(px(t.spacing.lg)),
        );
        // In the full window the whole sits on the column every page has: the same bound, centered
        // beyond it, the same margins (owner's review). The window of a row, when it is
        // a pane, stands at the right of it, once for the page.
        let pane = self.row_window_page_pane(t, cx);
        let content = crate::layout::centered(column).flex_1().min_h_0();
        match pane {
            // The page gives up its width before the pane does, down to the least it keeps beside
            // it (the pane is there only while the window leaves that much): whatever the page
            // holds, the pane is never pushed past the window's edge (owner's recipe of 10 Dec).
            Some(pane) => div()
                .flex_1()
                .min_h_0()
                .flex()
                .child(content.min_w(px(row_window::PAGE_MIN_WIDTH)))
                .child(pane)
                .into_any_element(),
            None => content.into_any_element(),
        }
    }

    /// The two faces under the header of what keeps two (the Launcher), each with what it reaches.
    /// An object with a single face has none: there is nothing to choose. A Bar, a Dock and a module
    /// have one page.
    fn carve_face_bar(
        &mut self,
        t: &Tokens,
        selection: &Selection,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let c = t.colors;
        let faces = selection.faces();
        if faces.len() < 2 {
            return None;
        }
        let mut bar = div()
            .flex()
            .flex_none()
            .gap(px(t.spacing.xs))
            .px(px(t.spacing.page_padding))
            .pb(px(t.spacing.sm));
        for face in faces.iter().copied() {
            let on = selection.face() == face;
            let reach = match face {
                Face::Look => self.look_reach_label(selection),
                Face::Options => None,
            };
            let tab = div()
                .id(SharedString::from(format!("carve-face-{}", face_key(face))))
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .justify_center()
                .px(px(10.))
                .py(px(FACE_PAD_Y))
                .border_1()
                .rounded(px(t.radii.control))
                .cursor_pointer()
                .tab_index(0)
                .when(on, |tab| {
                    tab.bg(c.control_bg_selected)
                        .border_color(c.control_border_selected)
                })
                .when(!on, |tab| {
                    tab.bg(c.control_bg_rest)
                        .border_color(c.control_border_rest)
                        .hover(move |style| {
                            style
                                .bg(c.control_bg_hover)
                                .border_color(c.control_border_hover)
                        })
                })
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.carve.selection_mut().set_face(face);
                    cx.notify();
                }))
                .on_key_down(
                    cx.listener(move |shell, event: &gpui::KeyDownEvent, _, cx| {
                        if event_is_activation(event) {
                            shell.carve.selection_mut().set_face(face);
                            cx.stop_propagation();
                            cx.notify();
                        }
                    }),
                )
                .child(
                    div()
                        .text_size(px(t.typography.label))
                        .when(on, |label| {
                            label
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(c.text_strong)
                        })
                        .when(!on, |label| label.text_color(c.text))
                        .child(face.label()),
                )
                .children(reach.map(|reach| {
                    div()
                        .ellipsis()
                        .text_size(px(t.typography.caption))
                        .text_color(if on { c.text } else { c.text_muted })
                        .child(SharedString::from(reach))
                }));
            bar = bar.child(focus_ring(tab, t));
        }
        Some(bar.into_any_element())
    }

    /// The Look face of the selection (the Theme: the recipe, parts, states, layers, Effects):
    /// [`look::render`] draws it, and the window places what it returns.
    pub(crate) fn render_look_face(
        &mut self,
        selection: &Selection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> look::Body {
        look::render(self, selection, window, cx)
    }

    /// The Options face of the selection (the configuration: properties, module options, the
    /// Launcher, `Add`): [`options::render`] draws it.
    pub(crate) fn render_options_face(
        &mut self,
        selection: &Selection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        options::render(self, selection, window, cx)
    }
}

/// The padding of a face, above and under its two lines.
const FACE_PAD_Y: f32 = 5.;

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_name_of_an_object_page_always_has_room_on_its_title_line() {
        use loof_settings_model::nav::ObjectKind;
        let size = loof_gpui_kit::tokens::Tokens::fallback().typography.title;
        // The name the title of the page of a Dock reads, without the configuration.
        let title =
            Selection::new(Object::instance(ObjectKind::Dock, "main_dock")).title(&|_| None);
        assert!(!title.is_empty());
        assert!(title_floor(&title, size) > 0.);
        // A short name is whole, a long one keeps its first characters.
        assert!(title_floor("Bottom dock", size) >= 11. * size * 0.5);
        assert_eq!(title_floor(&"x".repeat(80), size), 160.);
        assert_eq!(title_floor("", size), 0.);
    }

    #[test]
    fn the_root_lists_bars_then_docks_then_the_launcher() {
        let config = json!({ "surface": [
            { "type": "dock", "name": "dock-main" },
            { "type": "bar", "name": "bar-top" },
            { "type": "bar", "name": "bar-two" },
        ]});
        assert_eq!(
            objects(&config),
            vec![
                Object::instance(ObjectKind::StatusBar, "bar-top"),
                Object::instance(ObjectKind::StatusBar, "bar-two"),
                Object::instance(ObjectKind::Dock, "dock-main"),
                Object::Launcher,
            ]
        );
    }

    #[test]
    fn an_empty_configuration_still_lists_the_launcher() {
        assert_eq!(objects(&json!({})), vec![Object::Launcher]);
    }

    #[test]
    fn a_trip_through_full_settings_keeps_the_selection() {
        let mut state = State::default();
        state.select(Selection::new(Object::instance(ObjectKind::Dock, "main")));
        let before = state.selection().clone();
        state.left_for_full();
        state.back_in_carve();
        assert_eq!(state.selection(), &before);
    }

    #[test]
    fn going_up_is_a_step_in_carve_and_the_root_has_none() {
        let module = Selection::new(Object::module(
            ObjectKind::Dock,
            "main",
            loof_settings_model::objects::Zone::Center,
            0,
            "battery",
        ));
        let mut state = State::default();
        state.select(module);
        assert!(state.go_up(false));
        assert_eq!(
            state.selection().object(),
            &Object::instance(ObjectKind::Dock, "main"),
            "a module goes up to its object"
        );
        assert!(state.go_up(false));
        assert!(state.selection().is_root());
        assert!(!state.go_up(false), "the root has no step up");
        assert_eq!(state.up_target(true), None);
    }

    #[test]
    fn the_composition_has_a_step_up_in_the_column_and_none_in_the_full_window() {
        let mut state = State::default();
        state.select(Selection::new(Object::Composition));
        assert_eq!(state.up_target(false), Some(Selection::root()));
        assert_eq!(state.up_target(true), None);
        assert!(!state.go_up(true));
        assert!(state.go_up(false));
        assert!(state.selection().is_root());
    }

    #[test]
    fn the_page_of_an_effect_leads_back_to_what_opened_it() {
        let dock = Selection::new(Object::instance(ObjectKind::Dock, "main"));
        let mut state = State::default();
        state.select(Selection::new(Object::effect("gloof-x")));
        state.place.effect_return = Some(dock.clone());
        assert_eq!(state.up_target(true), Some(dock.clone()));
        assert!(state.go_up(true));
        assert_eq!(state.selection(), &dock);
        assert!(state.place.effect_return.is_none());
    }

    #[test]
    fn a_click_on_carve_reopens_the_last_target_that_is_not_the_composition() {
        let dock = Selection::new(Object::instance(ObjectKind::Dock, "main"));
        let mut state = State::default();
        // Nothing was edited and the composition is shown: the root.
        state.select(Selection::new(Object::Composition));
        state.note_selection();
        assert_eq!(state.reopen_target(), Selection::root());
        // On a target that is not the composition, `Carve` is that target.
        state.select(dock.clone());
        state.note_selection();
        assert_eq!(state.reopen_target(), dock);
        // Back on the composition, `Carve` leads to the dock it left.
        state.select(Selection::new(Object::Composition));
        state.note_selection();
        assert_eq!(state.reopen_target(), dock);
        // The face is part of what is reopened.
        let options = dock.clone().with_face(Face::Options);
        state.select(options.clone());
        state.note_selection();
        state.select(Selection::new(Object::Composition));
        state.note_selection();
        assert_eq!(state.reopen_target(), options);
    }

    #[test]
    fn the_launcher_selects_on_look_and_has_options_too() {
        let mut state = State::default();
        state.selection_mut().select_object(Object::Launcher);
        assert_eq!(state.selection().face(), Face::Look);
        assert!(state.selection_mut().set_face(Face::Options));
    }
}
