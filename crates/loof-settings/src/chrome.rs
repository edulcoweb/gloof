//! The painting of the Settings shell: sidebar, header, status banner, page body. Navigation goes
//! through the sidebar, the column of the window (Home, Theme, the Bars, the Docks, Modules, Popups,
//! Launcher, Library, System, Updates, `column`) that holds the left of the window over its
//! full height, and `Search settings` (`goto`). The Theme, the objects, the modules, the popups and
//! the Launcher are the editor's pages, drawn by `carve` next to the sidebar. The header, the foot
//! and the recap sheet are in `header`, `footer` and `carve::recap`.
//! All the state is in [`Shell`] and in the model; this module only shows it with the kit widgets.

use gpui::{
    AnyElement, App, Context, FontWeight, IntoElement, MouseButton, NavigationDirection, Render,
    Window, actions, div, prelude::*, px,
};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::cost::Cost as KitCost;
use loof_gpui_kit::ellipsis::Ellipsis;
use loof_gpui_kit::focus::{self, Cancel, activatable_row};
use loof_gpui_kit::icons::{Icon, icon};
use loof_gpui_kit::sidebar::Sidebar;
use loof_gpui_kit::toast::ToastPlace;
use loof_gpui_kit::tokens::{Tokens, tokens};
use loof_gpui_kit::tooltip::tooltip_text;
use loof_settings_model::carve::{Object, Selection};
use loof_settings_model::column::{Line, Page};
use loof_settings_model::cost::Cost;
use loof_settings_model::nav;
use loof_settings_model::route::{Element, Root};
use loof_settings_model::update::update_dots;

use crate::app::{DevPage, Shell};
use crate::frame::{self, Mode};
use crate::update_dot::update_dot;

/// Where the update dot sits in a sidebar entry, from its right edge: the border and the padding
/// of the kit's item, which put a cost badge at the same place.
const SIDEBAR_DOT_INSET: f32 = 11.;
/// In the collapsed sidebar, the update dot sits on the icon's corner, like a pending cost.
const COMPACT_DOT_INSET: f32 = 4.;
/// The counter of the Themes that wait, at the end of the Updates entry: its least width, folded or not.
const COUNTER_WIDTH: f32 = 16.;
const COMPACT_COUNTER_WIDTH: f32 = 12.;
/// The wordmark at the head of the collapsed sidebar, scaled to its column.
const COMPACT_WORDMARK_HEIGHT: f32 = 22.;

/// The public repository, which `Star on GitHub` opens.
const REPOSITORY: &str = "https://github.com/edulcoweb/gloof";
const STAR_TIP: &str = "If you like gloof, a star helps other people find it. Opens GitHub.";

actions!(loof_settings, [ToggleSidebar]);

/// What the right edge of the column drags: the edge itself moves, no preview follows the pointer.
#[derive(Clone, Copy, Debug)]
struct ColumnDrag;

impl Render for ColumnDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// The counter of the sidebar: night on `info`, a number of Themes that wait for an answer.
fn update_counter(t: &Tokens, count: usize, compact: bool) -> impl IntoElement {
    let side = if compact { 14. } else { COUNTER_WIDTH };
    div()
        .flex_none()
        .min_w(px(side))
        .h(px(side))
        .px(px(if compact { 3. } else { 5. }))
        .rounded_full()
        .bg(t.colors.info)
        .text_color(t.colors.bg)
        .text_size(px(t.typography.caption))
        .font_weight(FontWeight::SEMIBOLD)
        .flex()
        .items_center()
        .justify_center()
        .child(count.to_string())
}

/// Ctrl+B collapses or expands the sidebar, anywhere in the window.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([gpui::KeyBinding::new("ctrl-b", ToggleSidebar, None)]);
}

/// The model's cost, in the kit's mark.
pub fn kit_cost(cost: Cost) -> KitCost {
    match cost {
        Cost::Restart => KitCost::Restart,
        Cost::Live => KitCost::Live,
        Cost::Immediate => KitCost::Instant,
    }
}

/// "1 change", "3 changes".
pub fn changes_text(count: usize) -> String {
    if count == 1 {
        "1 change".to_owned()
    } else {
        format!("{count} changes")
    }
}

/// "1 unsaved change", "3 unsaved changes": what the foot counts.
pub fn unsaved_changes_text(count: usize) -> String {
    if count == 1 {
        "1 unsaved change".to_owned()
    } else {
        format!("{count} unsaved changes")
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A window close that opened the recap is over once the sheet is closed.
        if !self.changes_open {
            self.close_prompt = None;
        }
        // What a Settings of another build is answered at once depends on it (`control`).
        crate::control::set_unsaved(self.settings.has_pending_changes());
        // The place the window is in joins the history (`window_history`), whatever the page.
        self.note_history(cx);
        // The column is Carve and nothing else; the full window shows Carve as a page next to its
        // sidebar. The guards that mean "we are editing" read the page, those that mean "the
        // column" read the mode.
        debug_assert!(
            self.mode != Mode::Compact || self.on_carve_page(),
            "the column shows the page Carve"
        );
        // The demonstration of the windows of the rows replaces the pages, in either form.
        if self.row_window_demo_on() {
            frame::clear_header_hits();
            crate::presentation::sync_backdrop(window, tokens(cx).colors.bg);
            return self.render_row_window_demo(window, cx);
        }
        // The tour, over the page in either form.
        let tour = self.render_tour(window, cx);
        // Carve, the compact mode of this window, reads no viewport: none of the sizing below
        // (header fold, side rail) runs for it.
        if self.mode == Mode::Compact {
            frame::clear_header_hits();
            crate::presentation::sync_backdrop(window, tokens(cx).colors.bg);
            let carve = self.render_carve(window, cx);
            return match tour {
                Some(tour) => div()
                    .relative()
                    .size_full()
                    .child(carve)
                    .child(tour)
                    .into_any_element(),
                None => carve,
            };
        }
        self.viewport_height
            .set(f32::from(window.viewport_size().height));
        self.viewport_width
            .set(f32::from(window.viewport_size().width));
        // The opaque background of the window follows that of the shell (light or dark theme): see
        // `presentation::sync_backdrop`.
        crate::presentation::sync_backdrop(window, tokens(cx).colors.bg);
        // The header publishes the rectangles the system asks about as it is laid out (`caption`).
        frame::clear_header_hits();
        let page = match self.dev {
            Some(DevPage::Diagnostics) => crate::view::diagnostics(self, cx).into_any_element(),
            Some(DevPage::Gates) => self.gates.clone().into_any_element(),
            _ => self.render_shell(window, cx),
        };
        // Mouse Previous / Next: back and forward of the navigation, everywhere in the window. The
        // action goes off on release (like a browser); the Win32 message is then consumed, Windows
        // adds no application command.
        div()
            .size_full()
            .on_mouse_up(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|shell, _, window, cx| {
                    if shell.mouse_navigate(NavigationDirection::Back, window, cx) {
                        cx.stop_propagation();
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|shell, _, window, cx| {
                    if shell.mouse_navigate(NavigationDirection::Forward, window, cx) {
                        cx.stop_propagation();
                    }
                }),
            )
            .child(page)
            .children(tour)
            .into_any_element()
    }
}

impl Shell {
    /// The page Carve of the full window: the sidebar, and the editor in the place of a page of
    /// Settings. The editor brings its own head, body and foot (`render_carve`); the keys of the
    /// window (Ctrl+B, Alt+Left, Alt+Right) are the page's.
    fn render_carve_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = tokens(cx);
        let sidebar = self.render_sidebar(&t, cx);
        let sidebar = self.sidebar_in_motion(sidebar);
        let carve = self.render_carve(window, cx);
        // `Add a new bar` / `Add a new dock` of the column, over the whole window.
        let add_object = self.render_add_object(&t, cx);
        // The `Reset` sheet, modal.
        let your_changes: Vec<AnyElement> = [self.render_reset_sheet(&t, cx)]
            .into_iter()
            .flatten()
            .collect();
        focus::tab_navigation(div().id("settings-root"))
            .on_action(cx.listener(|shell, _: &ToggleSidebar, _, cx| {
                if shell.goto.is_none() {
                    shell.set_sidebar_collapsed(!shell.sidebar_collapsed, cx);
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|shell, _: &crate::goto::GoBack, window, cx| {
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
            .relative()
            .size_full()
            .flex()
            .bg(t.colors.bg)
            .text_color(t.colors.text)
            .font_family(t.typography.font.clone())
            .text_size(px(t.typography.base))
            .child(sidebar)
            .child(carve)
            .children(add_object)
            .children(your_changes)
            .into_any_element()
    }

    fn render_shell(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // The gestures of Home's map do not outlive its page.
        if !self.on_home_page() {
            self.home_left();
        }
        if self.on_carve_page() {
            return self.render_carve_page(window, cx);
        }
        // A page of Settings has replaced the editor: what the editor asked of the desktop goes, and
        // `All settings` with it.
        self.carve_page_left(cx);
        self.all_settle();
        // The window of a row goes with its page, and with the part of System it was opened in.
        let page = format!(
            "page|{:?}|{}",
            self.settings.router().current().element(),
            self.advanced.parts.current().unwrap_or_default()
        );
        self.row_window_sync_page(page);
        let t = tokens(cx);
        let entity = cx.entity();
        // A link into System (`Go to…`) wants the focus once the part it opened is painted.
        self.schedule_advanced_focus(window, cx);
        let header = self.render_header(&t, window, cx);
        let banner = self.render_status_banner(&t, &entity);
        // A Setup being tried on: its band stays on the page where it was tried (the Library).
        let on_library = matches!(
            self.settings.router().current().element(),
            loof_settings_model::route::Element::Library { .. }
        );
        let band = on_library
            .then(|| self.render_try_on_band(&t, true, cx))
            .flatten();
        let tip = self.render_tip(&t, cx);
        let body = self.render_body(&t, cx);
        // The window of a line, when it is a pane, stands at the right of the page.
        let body = match self.row_window_page_pane(&t, cx) {
            Some(pane) => div()
                .size_full()
                .flex()
                .child(div().flex_1().min_w_0().h_full().child(body))
                .child(pane)
                .into_any_element(),
            None => body,
        };
        let footer = self.render_footer(&t, cx);
        // The toasts sit above the foot, never over it: in the flow of the recap sheet while it is
        // open, in the corner of the body otherwise.
        let sheet = self.changes_open.then(|| {
            self.toasts
                .update(cx, |toasts, _| toasts.set_place(ToastPlace::InFlow));
            self.render_recap_sheet(&t, cx)
        });
        if sheet.is_none() {
            self.toasts
                .update(cx, |toasts, _| toasts.set_place(ToastPlace::Corner));
        }
        // "Manage applications" of a Dock (from Carve's column), modal.
        let manage = self.obj_manage_dialog(&t, cx);
        // The "Apply anyway" confirmation of the Updates page, modal.
        let update_confirm = self.update_confirm_dialog(cx);
        // The diagnostic of Repair gloof (Advanced › Repair & recovery), modal.
        let repair = self.repair_dialog(cx);
        // The activity log of System › Troubleshooting, modal.
        let activity = self.activity_sheet(cx);
        // "Run the performance recipe?" (Advanced › Developer), modal.
        let perf = self.perf_confirm_dialog(cx);
        // The Go to… palette (Ctrl K), modal.
        let goto = self.render_goto(&t, window, cx);
        // `Add a new bar` / `Add a new dock` of the column, modal.
        let add_object = self.render_add_object(&t, cx);
        // The `Reset` sheet, modal.
        let your_changes: Vec<AnyElement> = [self.render_reset_sheet(&t, cx)]
            .into_iter()
            .flatten()
            .collect();
        let sidebar = self.render_sidebar(&t, cx);
        let sidebar = self.sidebar_in_motion(sidebar);
        let column = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(header)
            .children(banner)
            .children(band)
            .children(tip)
            .child(
                div()
                    .id("settings-body")
                    .track_focus(&self.body_focus)
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(body)
                    .children(sheet.is_none().then(|| self.toasts.clone())),
            )
            .child(footer);
        focus::tab_navigation(div().id("settings-root"))
            .track_focus(&self.root_focus)
            // Esc closes whatever is open, the most recent first (see `dismiss_layer`).
            // With no layer to close, the key continues to the key listeners of the focused control
            // (cancel a numeric entry, close a kit dialog): an action otherwise stops the
            // propagation.
            .on_action(cx.listener(|shell, _: &Cancel, window, cx| {
                if !shell.dismiss_layer(window, cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|shell, _: &crate::goto::OpenGoto, window, cx| {
                shell.open_goto(window, cx);
            }))
            // `Select on desktop` is in the header of every page: its shortcut too.
            .on_action(cx.listener(|shell, _: &crate::pick::TogglePick, _, cx| {
                if shell.goto.is_none() {
                    shell.toggle_pick(cx);
                }
            }))
            // Ctrl+B: folds or unfolds the sidebar, unless a modal layer has the keyboard.
            .on_action(cx.listener(|shell, _: &ToggleSidebar, _, cx| {
                if shell.goto.is_none() {
                    shell.set_sidebar_collapsed(!shell.sidebar_collapsed, cx);
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|shell, _: &crate::goto::GoBack, window, cx| {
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
            .relative()
            .size_full()
            .flex()
            .bg(t.colors.bg)
            .text_color(t.colors.text)
            .font_family(t.typography.font.clone())
            .text_size(px(t.typography.base))
            .child(sidebar)
            .child(column)
            .children(sheet)
            .children(manage)
            .children(update_confirm)
            .children(repair)
            .children(activity)
            .children(perf)
            .children(goto)
            .children(add_object)
            .children(your_changes)
            .into_any_element()
    }

    /// Esc: closes the most recent layer (palette, dialog, recap sheet, Theme menus, Library sheet,
    /// armed deletion), then, on System, the part that is open. False when there was none. A text
    /// field or a dialog that has the focus keeps its own Esc key: it does not arrive here.
    pub fn dismiss_layer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // The window of a row, pinned or previewed, goes first.
        if self.row_window_close(window, cx) {
            return true;
        }
        // A drag or a Place on Home's map, then the menu of one of its objects.
        if self.home_escape(window, cx) {
            return true;
        }
        if self.updates.confirm.is_some() {
            self.close_update_confirm(window, cx);
            return true;
        }
        if self.goto.is_some() {
            self.close_goto(window, cx);
            return true;
        }
        // "Manage applications" is modal over any page.
        if self.objects.manage.is_some() {
            self.obj_close_manage(window, cx);
            return true;
        }
        // The dialogs of System ask first: the confirmation of the reset comes before the repair's
        // diagnostic, as they are drawn.
        if self.advanced.system.reset_confirm.is_some() {
            self.close_reset_dialog(window, cx);
            return true;
        }
        if self.advanced.system.repair_dialog.is_some() {
            self.close_repair_dialog(window, cx);
            return true;
        }
        if self.advanced.activity.open {
            self.close_activity_log(window, cx);
            return true;
        }
        if self.perf.confirm {
            self.close_perf_confirm(window, cx);
            return true;
        }
        if self.library.try_on_ask.is_some() {
            self.library_answer_try_on(None, cx);
            window.focus(&self.root_focus);
            return true;
        }
        // The dialogs say no.
        if self.library.theme_info.is_some() {
            self.theme_info_cancel(cx);
            window.focus(&self.root_focus);
            return true;
        }
        if self.library.copy_offer.is_some() {
            self.library_dismiss_copy(cx);
            return true;
        }
        if self.library.file_offer.is_some() {
            self.library_decline_file(cx);
            return true;
        }
        if self.changes_open {
            self.close_changes(window, cx);
            return true;
        }
        if self.tour.is_some() {
            self.close_tour(window, cx);
            return true;
        }
        if self.dev.is_none() {
            if let Element::Library { tab, item: Some(_) } =
                self.settings.router().current().element().clone()
            {
                self.library_select(tab, None, cx);
                return true;
            }
            if self.library.armed.is_some() {
                self.library_cancel_delete(cx);
                return true;
            }
            // At the end of the chain, System's open part folds and keeps the focus on its head.
            if !self.on_carve_page()
                && matches!(
                    self.settings.router().current().element(),
                    Element::Advanced
                )
                && self.fold_advanced_part(window, cx)
            {
                return true;
            }
        }
        false
    }

    // -----------------------------------------------------------------------------------------
    // Sidebar
    // -----------------------------------------------------------------------------------------

    /// The sidebar while the form changes (`form_motion`): it keeps its width and only the part that
    /// has come in shows, its right part, so it slides in from the left edge of the window as the
    /// window widens and out as it narrows; the page beside it keeps its place. At rest, the sidebar
    /// as it is (no element with an id is added, so nothing of its state is lost).
    fn sidebar_in_motion(&self, sidebar: AnyElement) -> AnyElement {
        if !self.form_changing() {
            return sidebar;
        }
        div()
            .relative()
            .flex_none()
            .h_full()
            .w(px(self.sidebar_shown_width()))
            .overflow_hidden()
            .child(div().absolute().top_0().right_0().h_full().child(sidebar))
            .into_any_element()
    }

    /// The column, wordmark at the top: Home, Theme, the Bars and the Docks under their
    /// sections, Modules, Popups, Launcher, Library, then System and Updates at the foot
    /// (`column`). The core link is in the header banner. Folded, it keeps only the icons,
    /// labels in a tooltip; the button at its foot folds and unfolds it.
    fn render_sidebar(&mut self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let current = self.settings.router().current().clone();
        let changes = self.settings.pending_changes();
        let lines = self.column_lines();
        let lit = self.column_lit(&lines);
        let compact = self.sidebar_collapsed;
        // The update dot at the end of the Updates entry.
        let dot = update_dots(self.conn.update.as_ref(), &current)
            .row
            .then(|| self.update_dot_look());
        let brand_height = if compact {
            COMPACT_WORDMARK_HEIGHT
        } else {
            crate::header::WORDMARK_HEIGHT
        };
        let mut sidebar = Sidebar::new().compact(compact).h_full().child(
            div()
                .flex()
                .items_center()
                .when(compact, |row| row.justify_center())
                .h(px(46.))
                .when(!compact, |row| row.px(px(8.)).gap(px(t.spacing.md)))
                .child(self.render_brand(t, brand_height, cx))
                .when(!compact, |row| row.children(self.render_provenance(t))),
        );
        sidebar = sidebar.child(div().h(px(12.)));
        // The pages of the desktop at the top, those of gloof itself (`System`, `Updates`) at the
        // bottom, above the foot (owner's review).
        let mut bottom = Vec::new();
        // The objects of the section being drawn, gathered under its guide line.
        let mut objects: Vec<AnyElement> = Vec::new();
        let system = nav::roots()
            .into_iter()
            .find(|root| root.root == Root::System);
        for (index, line) in lines.iter().enumerate() {
            let selected = lit == Some(index);
            let page = match line {
                Line::Object(object) => {
                    objects.push(self.column_object(t, object, selected, compact, cx));
                    continue;
                }
                Line::Section { kind } => {
                    if !objects.is_empty() {
                        let group = std::mem::take(&mut objects);
                        sidebar = sidebar.child(if compact {
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(1.))
                                .children(group)
                                .into_any_element()
                        } else {
                            Self::column_children(group)
                        });
                    }
                    sidebar = sidebar.child(self.column_section(t, *kind, selected, compact, cx));
                    continue;
                }
                // A kind of popup hangs under `Popups`, as a Dock under `Docks`. Folded,
                // the column has room for `Popups` alone.
                Line::Popup { key, label } => {
                    if !compact {
                        objects.push(self.column_child(
                            t,
                            line,
                            format!("column-popup-{key}"),
                            label,
                            false,
                            selected,
                            cx,
                        ));
                    }
                    continue;
                }
                Line::Page { page, .. } => *page,
            };
            if !objects.is_empty() {
                let group = std::mem::take(&mut objects);
                sidebar = sidebar.child(if compact {
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .children(group)
                        .into_any_element()
                } else {
                    Self::column_children(group)
                });
            }
            let mut entry = self.column_page_entry(line, selected, compact, cx);
            if page == Page::System
                && let Some(change) = system.as_ref().and_then(|root| root.pending(&changes))
                // Only an exception wears a badge: what shows at once is the rule.
                && change.cost != Cost::Live
            {
                entry = entry.cost(kit_cost(change.cost));
            }
            let off = (line.off() && !compact).then(|| Self::column_off_tag(t));
            // The kit's item has no trailing slot of its own: the dot floats over its end, where a
            // cost badge would sit.
            let dot = dot.filter(|_| page == Page::Updates);
            // The Themes that wait for an answer, in `info`: the number of what gloof asks, apart
            // from the orchid dot, which says that a new version of gloof itself is there.
            let waiting = if page == Page::Updates {
                self.settings.theme_updates_waiting()
            } else {
                0
            };
            let shift = if waiting == 0 {
                0.
            } else if compact {
                COMPACT_COUNTER_WIDTH
            } else {
                COUNTER_WIDTH + 6.
            };
            let item = div()
                .relative()
                .w_full()
                .child(entry)
                .children(off)
                .children((waiting > 0).then(|| {
                    let spot = div().absolute().flex().items_center();
                    let spot = if compact {
                        spot.top(px(2.)).right(px(2.))
                    } else {
                        spot.top_0().bottom_0().right(px(SIDEBAR_DOT_INSET))
                    };
                    spot.child(update_counter(t, waiting, compact))
                }))
                .children(dot.map(|(glow, reduced)| {
                    let spot = div().absolute().flex().items_center();
                    let spot = if compact {
                        spot.top(px(COMPACT_DOT_INSET))
                            .right(px(COMPACT_DOT_INSET + shift))
                    } else {
                        spot.top_0().bottom_0().right(px(SIDEBAR_DOT_INSET + shift))
                    };
                    spot.child(update_dot(t, glow, reduced))
                }))
                .children(
                    (page == Page::Theme)
                        .then(|| self.tour_mark(crate::tour::Mark::ThemeEntry))
                        .flatten(),
                );
            if line.at_the_foot() {
                bottom.push(item);
            } else if page.nested() && !compact {
                // `Layers` sits under `Theme`, as a Dock under `Docks`.
                sidebar = sidebar.child(Self::column_children(vec![item.into_any_element()]));
            } else {
                sidebar = sidebar.child(item);
            }
        }
        sidebar = sidebar.child(div().flex_1());
        for item in bottom {
            sidebar = sidebar.child(item);
        }
        let width = crate::nav_mode::sidebar_width_in(false, self.viewport_width.get());
        let sidebar = sidebar
            .width(width)
            .child(div().h(px(8.)))
            .foot(self.render_sidebar_foot(t, compact, cx));
        if compact {
            return sidebar.into_any_element();
        }
        // A width dragged is written once the drag is over.
        if !cx.has_active_drag() {
            crate::nav_mode::save_column_width();
        }
        // The right edge of the column drags its width.
        let c = t.colors;
        let edge = div()
            .id("column-edge")
            .group("column-edge")
            .absolute()
            .top_0()
            .bottom_0()
            .right(px(-t.spacing.xxs))
            .w(px(2. * t.spacing.xxs))
            .flex()
            .justify_center()
            .cursor(gpui::CursorStyle::ResizeLeftRight)
            .on_drag(ColumnDrag, |drag, _, _, cx| cx.new(|_| *drag))
            .child(
                div()
                    .w(px(2.))
                    .h_full()
                    .group_hover("column-edge", move |style| style.bg(c.control_border_hover)),
            );
        div()
            .relative()
            .flex_none()
            .h_full()
            .on_drag_move::<ColumnDrag>(cx.listener(
                |_, event: &gpui::DragMoveEvent<ColumnDrag>, _, cx| {
                    let x = f32::from(event.event.position.x) - f32::from(event.bounds.origin.x);
                    crate::nav_mode::drag_column_width(x);
                    cx.notify();
                },
            ))
            .child(sidebar)
            .child(edge)
            .into_any_element()
    }

    /// The editor's page, on the last target that is not the composition (`Root::Carve`) or on the
    /// composition: what the two old entries of the sidebar did before the column. The
    /// self-tests of the form still play these trips; the column opens its own entries
    /// (`column_open`). The form does not change.
    pub(crate) fn sidebar_to_editor(
        &mut self,
        root: Root,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dev = None;
        let selection = if root == Root::Composition {
            Selection::new(Object::Composition)
        } else {
            self.carve.reopen_target()
        };
        self.open_carve(selection, window, cx);
    }

    /// The band at the foot of the sidebar, on the line of the page's foot: the health on the left,
    /// the fold button on the right. Same height and same rule as the foot (`footer_height`).
    ///
    /// The health is a developer's line: a build run from `target\` shows it. Elsewhere a line saying
    /// that all is well would mostly say that it often is not, and the notifications already say when
    /// the core is lost (owner's review). The invitation to star the repository takes its room there.
    fn render_sidebar_foot(&self, t: &Tokens, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let health = if shows_health(self.conn.build.provenance) {
            self.render_health_foot(t, compact)
        } else {
            div()
                .flex()
                .flex_1()
                .min_w_0()
                // Folded, the band has room for the fold button alone.
                .when(!compact, |band| band.child(star_link(t)))
                .into_any_element()
        };
        div()
            .id("sidebar-foot")
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(px(t.spacing.sm))
            .h(px(crate::footer::footer_height(t)))
            .pl(px(if compact { t.spacing.lg } else { t.spacing.xl }))
            .pr(px(t.spacing.sm))
            .border_t_1()
            .border_color(t.colors.border_subtle)
            .child(health)
            .child(self.render_sidebar_fold(compact, cx))
            .into_any_element()
    }

    /// The button at the foot of the sidebar, which folds it into a column of icons or unfolds it.
    fn render_sidebar_fold(&self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity();
        let button = Button::icon_button("sidebar-fold", Icon::PanelLeft)
            .small()
            .ghost()
            .tooltip(if compact {
                "Expand the sidebar"
            } else {
                "Collapse the sidebar"
            })
            .shortcut("Ctrl+B")
            .on_click(move |_, cx| {
                entity.update(cx, |shell, cx| shell.set_sidebar_collapsed(!compact, cx));
            });
        div().flex().flex_none().child(button).into_any_element()
    }

    /// Folds or unfolds the sidebar; the choice is saved at once (Settings preference).
    pub(crate) fn set_sidebar_collapsed(&mut self, collapsed: bool, cx: &mut Context<Self>) {
        if self.sidebar_collapsed == collapsed {
            return;
        }
        self.sidebar_collapsed = collapsed;
        if let Err(error) = crate::nav_mode::store_sidebar_collapsed(collapsed) {
            self.toast(
                loof_gpui_kit::toast::ToastKind::Error,
                format!("The sidebar layout could not be saved: {error}"),
                cx,
            );
        }
        cx.notify();
    }

    // -----------------------------------------------------------------------------------------
    // Page body
    // -----------------------------------------------------------------------------------------

    /// The body of the current page. The `kind` demonstration is a development page. A route that
    /// is no page (an old Objects path, which the legacy resolver lands in Carve) draws nothing.
    fn render_body(&mut self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        if self.dev == Some(DevPage::Kinds) {
            return self.render_kinds(cx).into_any_element();
        }
        // The licenses are read only while their page is open.
        if matches!(
            self.settings.router().current().element(),
            Element::Licenses
        ) {
            return self.render_licenses(cx);
        }
        self.licenses = None;
        if matches!(
            self.settings.router().current().element(),
            Element::Advanced
        ) {
            return self.render_advanced(cx);
        }
        if matches!(
            self.settings.router().current().element(),
            Element::Library { .. }
        ) {
            return self.render_library(cx);
        }
        if matches!(self.settings.router().current().element(), Element::Updates) {
            return self.render_updates(t, cx);
        }
        if matches!(
            self.settings.router().current().element(),
            Element::Overview
        ) {
            return self.render_home(t, cx);
        }
        div().size_full().into_any_element()
    }
}

/// `Star on GitHub`, at the foot of the sidebar: always there and never asking, no notification and
/// nothing to dismiss. Quiet at rest, it opens the repository in the browser.
fn star_link(t: &Tokens) -> AnyElement {
    let hover = t.colors.raised;
    activatable_row(
        div()
            .id("sidebar-star")
            .flex()
            .min_w_0()
            .items_center()
            .gap(px(7.))
            // The room of the ring and of the hover, taken back by the margin so that the star
            // stays on the margin of the band.
            .border_1()
            .border_color(gpui::transparent_black())
            .px(px(5.))
            .py(px(3.))
            .ml(px(-6.))
            .rounded(px(t.radii.sm))
            .text_size(px(t.typography.small))
            .text_color(t.colors.text_muted)
            .hover(move |style| style.bg(hover))
            .tooltip(tooltip_text(STAR_TIP)),
        t,
        |_, cx| cx.open_url(REPOSITORY),
    )
    // An icon does not take the color of its row.
    .child(icon(Icon::Star, px(14.)).text_color(t.colors.text_muted))
    .child(div().min_w_0().ellipsis().child("Star on GitHub"))
    .into_any_element()
}

/// Whether the foot of the sidebar shows the health of the core and the desktop: on a development
/// build only.
fn shows_health(provenance: loof_ipc::settings::Provenance) -> bool {
    provenance == loof_ipc::settings::Provenance::Development
}

#[cfg(test)]
mod review_tests {
    use super::*;
    use loof_ipc::settings::Provenance;

    #[test]
    fn the_health_is_for_a_development_build_only() {
        assert!(shows_health(Provenance::Development));
        for other in [Provenance::Public, Provenance::Daily, Provenance::Unknown] {
            assert!(!shows_health(other));
        }
    }

    #[test]
    fn the_star_opens_the_repository_that_takes_the_issues() {
        assert!(crate::crash_report::ISSUES.starts_with(&format!("{REPOSITORY}/")));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_has_its_own_icon() {
        let mut seen = std::collections::HashSet::new();
        for item in loof_settings_model::nav::items() {
            let icon = crate::navbar::nav_icon(item.id)
                .unwrap_or_else(|| panic!("{} has no icon", item.id));
            assert!(seen.insert(icon.path()), "{} reuses an icon", item.id);
        }
    }

    #[test]
    fn every_page_of_the_column_has_an_icon_of_its_own() {
        // Home, Theme, Layers, Effects, Modules, Popups, Launcher, Library, System, Updates.
        let lines = loof_settings_model::column::column(Vec::new(), false);
        let mut seen = std::collections::HashSet::new();
        for line in &lines {
            let Line::Page { page, .. } = line else {
                continue;
            };
            let icon = crate::navbar::nav_icon(page.id())
                .unwrap_or_else(|| panic!("{} has no icon", page.id()));
            assert!(seen.insert(icon.path()), "{} reuses an icon", page.id());
        }
        assert_eq!(seen.len(), 10);
    }

    #[test]
    fn the_cost_of_the_model_maps_onto_the_marks_of_the_kit() {
        assert_eq!(kit_cost(Cost::Restart), KitCost::Restart);
        assert_eq!(kit_cost(Cost::Live), KitCost::Live);
        assert_eq!(kit_cost(Cost::Immediate), KitCost::Instant);
        assert_eq!(changes_text(1), "1 change");
        assert_eq!(changes_text(3), "3 changes");
        assert_eq!(unsaved_changes_text(1), "1 unsaved change");
        assert_eq!(unsaved_changes_text(3), "3 unsaved changes");
    }
}
